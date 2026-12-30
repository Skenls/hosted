use super::*;
use game::{Config, docker};
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Capacity {
    cpu: f64,
    ram: f64,
    load: f64,
    #[serde(default)]
    cores: i64,
    #[serde(default)]
    memory: i64,
    #[serde(default)]
    usage: f64,
    #[serde(default)]
    reserved: i64,
}
impl Capacity {
    pub fn fits(&self, c: &Config) -> bool {
        self.cpu >= c.cpu && self.ram >= c.ram
    }
}
// Keep the wire format in CPU cores and GiB; quarters are exact in binary.
fn available(cpu: i64, mem: i64, reserved_nano: i64, used: f64) -> (f64, f64) {
    let quarters = ((cpu * 1_000_000_000 - reserved_nano).max(0) / 250_000_000).min(16);
    let memory_quarters = ((mem - used.ceil() as i64 - 1280).max(0) / 256).min(32);
    (quarters as f64 / 4., memory_quarters as f64 / 4.)
}
async fn capacity() -> Result<Capacity> {
    let raw = docker(&["info", "--format", "{{.NCPU}} {{.MemTotal}}"]).await?;
    let (cpu, mem) = raw
        .split_once(' ')
        .ok_or_else(|| unavailable("Нет данных о ресурсах"))?;
    let cpu = cpu.parse::<i64>().unwrap_or_default();
    let mem = mem.parse::<i64>().unwrap_or_default() / 1048576;
    let stats = docker(&[
        "stats",
        "--no-stream",
        "--format",
        "{{.Name}} {{.CPUPerc}} {{.MemUsage}}",
    ])
    .await?;
    let (mut busy, mut used, mut allocated) = (0., 0., 0);
    for line in stats.lines() {
        let mut f = line.split_whitespace();
        let name = f.next().unwrap_or("");
        busy += f
            .next()
            .unwrap_or("")
            .trim_end_matches('%')
            .parse::<f64>()
            .unwrap_or_default();
        let current = game::memory_mb(line.splitn(3, ' ').nth(2).unwrap_or(""));
        used += current;
        if name.starts_with("hosted-mc-") {
            let raw = docker(&[
                "inspect",
                "--format",
                "{{.HostConfig.NanoCpus}} {{.HostConfig.Memory}}",
                name,
            ])
            .await?;
            if let Some((cores, bytes)) = raw.split_once(' ') {
                allocated += cores
                    .parse::<i64>()
                    .map_err(|_| unavailable("Нет данных о лимите CPU"))?;
                used +=
                    (bytes.parse::<i64>().unwrap_or_default() as f64 / 1048576. - current).max(0.);
            }
        }
    }
    if cpu < 1 || mem < 1 {
        return Err(unavailable("Не удалось измерить ресурсы"));
    }
    let (free_cpu, free_ram) = available(cpu, mem, allocated, used);
    Ok(Capacity {
        cpu: free_cpu,
        ram: free_ram,
        cores: cpu,
        memory: mem,
        usage: (busy / cpu as f64).clamp(0., 100.),
        reserved: used.ceil() as i64,
        load: ((busy / 100. + allocated as f64 / 1_000_000_000.) / cpu as f64 + used / mem as f64)
            / 3.,
    })
}
pub struct Node {
    pub id: i64,
    url: String,
    key: String,
    pub enabled: bool,
}
impl Node {
    fn from(row: sqlx::sqlite::SqliteRow) -> Self {
        Self {
            id: row.get(0),
            url: row.get(1),
            key: row.get(2),
            enabled: row.get(3),
        }
    }
    pub fn host(&self) -> String {
        reqwest::Url::parse(&self.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
    pub fn request(&self, a: &App, path: &str) -> reqwest::RequestBuilder {
        a.http
            .post(format!("{}/worker/{path}", self.url))
            .bearer_auth(&self.key)
            .timeout(Duration::from_secs(8))
    }
    pub async fn capacity(&self, a: &App) -> Result<Capacity> {
        if self.id == 0 {
            return capacity().await;
        }
        self.request(a, "capacity")
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| down())?
            .json()
            .await
            .map_err(|_| down())
    }
    pub async fn command(&self, a: &App, id: i64, action: &str, c: Option<&Config>) -> Result<V> {
        if self.id == 0 {
            return game::execute(id, action, c).await;
        }
        if let Some(config) = c {
            for m in &config.mods {
                self.request(a, "jar")
                    .timeout(Duration::from_secs(120))
                    .body(fs::read(format!("data/cache/{}", m.file)).await?)
                    .send()
                    .await
                    .and_then(|r| r.error_for_status())
                    .map_err(|_| down())?;
            }
        }
        let req = self.request(a, &format!("{id}/{action}")).json(&c);
        let req = match action {
            "start" | "prepare" => req.timeout(Duration::from_secs(620)),
            "stop" | "delete" | "resume" => req.timeout(Duration::from_secs(120)),
            _ => req,
        };
        let res = req.send().await.map_err(|_| down())?;
        if !res.status().is_success() {
            return Err(unavailable(
                "Узел отклонил команду. Проверьте состояние ядра и доступность узла",
            ));
        }
        res.json().await.map_err(|_| down())
    }
}
fn down() -> Error {
    unavailable("Игровой узел не отвечает. Проверьте адрес, TLS и ключ")
}
pub async fn assigned(a: &App, id: i64) -> Result<Option<Node>> {
    Ok(sqlx::query(
        "SELECT n.id,url,secret,enabled FROM placement JOIN nodes n ON node=n.id WHERE server=?",
    )
    .bind(id)
    .fetch_optional(&a.db)
    .await?
    .map(Node::from))
}
pub async fn nodes(a: &App) -> Result<Vec<Node>> {
    Ok(
        sqlx::query("SELECT id,url,secret,enabled FROM nodes ORDER BY id")
            .fetch_all(&a.db)
            .await?
            .into_iter()
            .map(Node::from)
            .collect(),
    )
}
pub async fn refresh(a: &Shared) -> Result<()> {
    let mut jobs = tokio::task::JoinSet::new();
    for n in nodes(a).await?.into_iter().filter(|n| n.enabled) {
        let a = a.clone();
        jobs.spawn(async move { (n.id, n.capacity(&a).await) });
    }
    let mut map = HashMap::new();
    while let Some(result) = jobs.join_next().await {
        if let Ok((id, Ok(cap))) = result {
            map.insert(id, cap);
        }
    }
    *a.caps.lock().await = map;
    Ok(())
}
pub async fn list(a: &App, admin: bool) -> Result<Vec<V>> {
    let all = nodes(a).await?;
    let caps = a.caps.lock().await;
    Ok(all.iter().filter(|n|admin || n.enabled).map(|n|json!({"id":n.id,"url":if admin{&n.url}else{""},"enabled":n.enabled,"capacity":caps.get(&n.id).map(|cap|if admin {json!(cap)}else{json!({"cpu":cap.cpu,"ram":cap.ram})})})).collect())
}
pub async fn select(a: &Shared, id: Option<i64>, c: &Config, live: bool) -> Result<Node> {
    let fixed = if let Some(id) = id {
        assigned(a, id).await?
    } else {
        None
    };
    if live {
        refresh(a).await?
    }
    let mut all = nodes(a).await?;
    let caps = a.caps.lock().await;
    all.retain(|n| {
        n.enabled
            && fixed.as_ref().is_none_or(|f| f.id == n.id)
            && caps.get(&n.id).is_some_and(|cap| cap.fits(c))
    });
    all.into_iter()
        .min_by(|x, y| caps[&x.id].load.total_cmp(&caps[&y.id].load))
        .ok_or_else(|| bad("На доступных узлах нет места для этой конфигурации"))
}
#[derive(Deserialize)]
pub struct Edit {
    id: Option<i64>,
    url: Option<String>,
    key: Option<String>,
    enabled: bool,
}
pub async fn manage(State(a): State<Shared>, h: HeaderMap, Json(e): Json<Edit>) -> Result {
    let _guard = a.lock.lock().await;
    if !auth(&a, &h).await?.admin {
        return Err(denied());
    }
    if let Some(id) = e.id {
        sqlx::query("UPDATE nodes SET enabled=? WHERE id=?")
            .bind(e.enabled)
            .bind(id)
            .execute(&a.db)
            .await?;
    } else {
        let url = reqwest::Url::parse(e.url.as_deref().unwrap_or(""))
            .map_err(|_| bad("Введите HTTPS-адрес"))?;
        let key = e.key.unwrap_or_default();
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || key.len() < 32
        {
            return Err(bad("Нужны HTTPS-домен без пути и ключ от 32 символов"));
        }
        let n = Node {
            id: -1,
            url: url.as_str().trim_end_matches('/').into(),
            key,
            enabled: true,
        };
        n.capacity(&a).await?;
        sqlx::query("INSERT INTO nodes(url,secret) VALUES(?,?) ON CONFLICT(url) DO UPDATE SET secret=excluded.secret,enabled=1").bind(n.url).bind(n.key).execute(&a.db).await?;
    }
    refresh(&a).await?;
    ok()
}
async fn agent(
    Path((id, action)): Path<(i64, String)>,
    Json(mut c): Json<Option<Config>>,
) -> Result {
    if !(1..=39000).contains(&id) {
        return Err(denied());
    }
    if let Some(c) = &mut c {
        if c.mods.iter().any(|m| {
            m.file.len() != 68
                || !m.file.ends_with(".jar")
                || !m.file.as_bytes()[..64].iter().all(u8::is_ascii_hexdigit)
        }) {
            return Err(denied());
        }
        if game::transfers(&c.version) {
            c.settings.insert("ACCEPTS_TRANSFERS".into(), json!(true));
        }
    }
    Ok(Json(game::execute(id, &action, c.as_ref()).await?))
}
pub fn worker(key: String) -> Router {
    assert!(key.len() >= 32, "WORKER_KEY must be at least 32 characters");
    Router::new()
        .route(
            "/worker/capacity",
            post(|| async { capacity().await.map(Json) }),
        )
        .route(
            "/worker/jar",
            post(|b: Bytes| async move { catalog::store(&b).await.map(Json) }),
        )
        .route("/worker/archive/{id}/{token}", post(migration::archive))
        .route("/worker/{id}/{action}", post(agent))
        .layer(DefaultBodyLimit::max(catalog::LIMIT))
        .layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let valid = req
                    .headers()
                    .get("authorization")
                    .is_some_and(|s| s == format!("Bearer {key}").as_str());
                async move {
                    if valid {
                        next.run(req).await
                    } else {
                        denied().into_response()
                    }
                }
            },
        ))
}

pub async fn fleet(a: &App) -> Result<Vec<V>> {
    let rows=sqlx::query("SELECT s.id,login,config,node,source,target,phase,error FROM servers s JOIN users u ON u.id=s.owner JOIN placement p ON p.server=s.id LEFT JOIN moves m ON m.server=s.id ORDER BY s.id")
        .fetch_all(&a.db).await?;
    let metrics = a.metrics.lock().await;
    let mut items = vec![];
    for r in rows {
        let id: i64 = r.get(0);
        let c: V =
            serde_json::from_str(r.get(2)).map_err(|_| bad("Не удалось прочитать конфигурацию"))?;
        items.push(json!({"id":id,"owner":r.get::<String,_>(1),"name":c["name"],"cover":c["cover"],"ram":c["ram"],"cpu":c["cpu"],"node":r.get::<Option<i64>,_>(3),
            "source":r.get::<Option<i64>,_>(4),"target":r.get::<Option<i64>,_>(5),"phase":r.get::<Option<String>,_>(6),"error":r.get::<Option<String>,_>(7),
            "stats":metrics.get(&id).cloned().unwrap_or(json!({"state":"off"}))}));
    }
    Ok(items)
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    #[test]
    fn quarter_units_are_not_rounded_up() {
        assert_eq!(available(2, 1936, 0, 39.), (2., 0.5));
        assert_eq!(available(2, 4096, 1_750_000_000, 39.), (0.25, 2.5));
        assert_eq!(available(2, 1936, 1_750_000_001, 401.), (0., 0.));
        assert_eq!(available(2, 4096, 2_000_000_000, 0.), (0., 2.75));
    }
}
