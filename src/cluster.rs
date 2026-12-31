use super::*;
use game::{Config, docker};
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Capacity {
    cpu: f64,
    ram: f64,
    load: f64,
    measured: u64,
    disk: u64,
    #[serde(default)]
    cores: i64,
    #[serde(default)]
    memory: i64,
    #[serde(default)]
    usage: f64,
    #[serde(default)]
    reserved: i64,
    #[serde(default)]
    swap_enabled: bool,
    #[serde(default)]
    swap_total: i64,
    #[serde(default)]
    swap_free: i64,
    #[serde(default)]
    physical_budget: i64,
    #[serde(default)]
    swap_budget: i64,
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Capacity {
    fn check(&self, c: &Config) -> Result<()> {
        if self.measured.abs_diff(now()) > 20 {
            return Err(unavailable("Устарели данные узла"));
        }
        if self.disk < 1_073_741_824 {
            return Err(bad("Недостаточно места на диске узла"));
        }
        if self.cpu < c.cpu {
            return Err(bad("Недостаточно свободных CPU на узле"));
        }
        if self.ram < c.ram {
            return Err(bad("Недостаточно RAM или разрешённого swap на узле"));
        }
        Ok(())
    }
    pub fn fits(&self, c: &Config) -> bool {
        self.check(c).is_ok()
    }
}
// Keep the wire format in CPU cores and GiB; quarters are exact in binary.
fn available(cpu: i64, mem: i64, reserved_nano: i64, used: f64) -> (f64, f64) {
    let quarters = ((cpu * 1_000_000_000 - reserved_nano).max(0) / 250_000_000).min(16);
    let memory_quarters = ((mem - used.ceil() as i64 - 1280).max(0) / 256).min(32);
    (quarters as f64 / 4., memory_quarters as f64 / 4.)
}
pub fn swap_enabled() -> bool {
    env::var("HOSTED_USE_SWAP").as_deref() == Ok("true")
}
fn swap_budget(
    mem: i64,
    available: i64,
    used: f64,
    gap: f64,
    swap_free: i64,
    reserved_swap: i64,
) -> (i64, i64) {
    // MemAvailable excludes real host pressure; reserve the unused part of each running game's RAM limit too.
    let physical = (mem - used.ceil() as i64 - 512)
        .min(available - gap.ceil() as i64 - 512)
        .max(0);
    // Conservatively reserve the entire game swap limit as well as already-used swap, leaving 256 MiB for the OS.
    let swap = swap_free
        .saturating_sub(reserved_swap)
        .saturating_sub(256)
        .max(0);
    (physical, swap)
}
fn swap_java_capacity(physical: i64, swap: i64) -> f64 {
    if physical < 512 {
        0.
    } else {
        (((physical + swap - 768).max(0) / 256).min(32)) as f64 / 4.
    }
}
fn swap_limits(heap: i64, physical: i64, swap: i64) -> Option<(i64, i64)> {
    let total = heap + 768;
    let resident = total.min(physical);
    (resident >= 512 && total - resident <= swap).then_some((resident, total))
}
fn meminfo_mib(info: &str, key: &str) -> Result<i64> {
    info.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name == key)
                .then(|| value.split_whitespace().next()?.parse::<i64>().ok())
                .flatten()
        })
        .filter(|v| *v >= 0)
        .map(|v| v / 1024)
        .ok_or_else(|| unavailable("Нет данных о памяти или swap хоста"))
}
fn limit_mib(bytes: i64) -> i64 {
    (bytes / 1048576) + i64::from(bytes % 1048576 > 0)
}
fn extra_swap(memory: i64, combined: i64) -> i64 {
    match combined {
        -1 => i64::MAX,
        0 => limit_mib(memory),
        _ => limit_mib(combined.saturating_sub(memory).max(0)),
    }
}
pub async fn launch_memory(c: &Config) -> Result<Option<(i64, i64)>> {
    let cap = capacity().await?;
    cap.check(c)?;
    if !swap_enabled() {
        return Ok(None);
    }
    swap_limits((c.ram * 1024.) as i64, cap.physical_budget, cap.swap_budget)
        .map(Some)
        .ok_or_else(|| bad("Недостаточно физической памяти или swap на узле"))
}
pub async fn check_resume(name: &str, c: &Config, world: &str) -> Result<()> {
    let binding=docker(&["inspect","--format",r#"{{(index (index .HostConfig.PortBindings "25565/tcp") 0).HostPort}} {{range .Mounts}}{{if eq .Destination "/data"}}{{.Source}}{{end}}{{end}}"#,name]).await?;
    if binding != format!("{} {world}/world", c.port) {
        return Err(bad("Порт или каталог мира не соответствует конфигурации"));
    }
    let cap = capacity().await?;
    cap.check(c)?;

    let r = docker(&[
        "inspect",
        "--format",
        "{{.HostConfig.NanoCpus}} {{.HostConfig.Memory}} {{.HostConfig.MemorySwap}}",
        name,
    ])
    .await?;
    let values: Vec<i64> = r
        .split_whitespace()
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| unavailable("Нет данных о резерве ядра"))?;
    let [cpu, memory, combined] = values.as_slice() else {
        return Err(unavailable("Нет данных о резерве ядра"));
    };
    if *memory <= 0
        || *combined < *memory
        || *combined != ((c.ram * 1024.) as i64 + 768) * 1048576
        || *cpu != (c.cpu * 1_000_000_000.) as i64
        || *cpu as f64 / 1_000_000_000. > cap.cpu
        || limit_mib(*memory) > cap.physical_budget
        || extra_swap(*memory, *combined) > cap.swap_budget
    {
        return Err(bad("Недостаточно CPU, RAM или swap для возобновления ядра"));
    }
    Ok(())
}
// Include services outside the container engine in the host CPU sample.
async fn cpu_ticks() -> Result<(u64, u64)> {
    let bad_sample = || unavailable("Не удалось измерить загрузку CPU хоста");
    let raw = fs::read_to_string("/proc/stat")
        .await
        .map_err(|_| bad_sample())?;
    let fields = raw
        .lines()
        .next()
        .ok_or_else(bad_sample)?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| bad_sample())?;
    if fields.len() != 8 {
        return Err(bad_sample());
    }
    Ok((fields.iter().sum(), fields[3] + fields[4]))
}
async fn capacity() -> Result<Capacity> {
    let measured = now();
    let raw = docker(&["info", "--format", "{{.NCPU}} {{.MemTotal}}"]).await?;
    let (cpu, mem) = raw
        .split_once(' ')
        .ok_or_else(|| unavailable("Нет данных о ресурсах"))?;
    let cpu = cpu.parse::<i64>().unwrap_or_default();
    let mem = mem.parse::<i64>().unwrap_or_default() / 1048576;
    let before = if cfg!(target_os = "linux") {
        Some(cpu_ticks().await?)
    } else {
        None
    };
    let stats = docker(&[
        "stats",
        "--no-stream",
        "--format",
        "{{.Name}} {{.CPUPerc}} {{.MemUsage}}",
    ])
    .await?;
    let names = docker(&[
        "ps",
        "--filter",
        "name=^/hosted-mc-",
        "--format",
        "{{.Names}}",
    ])
    .await?;
    if names.lines().any(|name| {
        !stats
            .lines()
            .any(|line| line.split_whitespace().next() == Some(name))
    }) {
        return Err(unavailable("Не получены метрики запущенных ядер"));
    }
    let use_swap = swap_enabled();
    let (mut busy, mut used, mut allocated) = (0., 0., 0);
    let (mut gap, mut reserved_swap) = (0., 0_i64);
    for line in stats.lines() {
        let mut f = line.split_whitespace();
        let name = f.next().unwrap_or("");
        let invalid = || unavailable("Некорректные данные загрузки узла");
        let percent = f
            .next()
            .and_then(|v| v.strip_suffix('%'))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.)
            .ok_or_else(invalid)?;
        busy += percent;
        let usage = f.next().ok_or_else(invalid)?;
        let current = game::memory_mb(usage);
        if !current.is_finite()
            || current < 0.
            || !usage
                .trim_end_matches(char::is_alphabetic)
                .parse::<f64>()
                .is_ok_and(|v| v >= 0. && v.is_finite())
        {
            return Err(invalid());
        }
        if !name.starts_with("hosted-mc-") {
            allocated += (percent * 10_000_000.).ceil() as i64;
        }
        used += current;
        if name.starts_with("hosted-mc-") {
            let format = if use_swap {
                "{{.HostConfig.NanoCpus}} {{.HostConfig.Memory}} {{.HostConfig.MemorySwap}}"
            } else {
                "{{.HostConfig.NanoCpus}} {{.HostConfig.Memory}}"
            };
            let raw = docker(&["inspect", "--format", format, name]).await?;
            let values: Vec<i64> = raw
                .split_whitespace()
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()
                .map_err(|_| unavailable("Нет данных о лимитах CPU и памяти"))?;
            if values.len() < 2 || values[0] <= 0 || values[1] <= 0 || use_swap && values.len() != 3
            {
                return Err(unavailable("Нет данных о лимитах CPU и памяти"));
            }
            allocated += values[0];
            let extra = (values[1] as f64 / 1048576. - current).max(0.);
            used += extra;
            gap += extra;
            if use_swap {
                reserved_swap = reserved_swap.saturating_add(extra_swap(values[1], values[2]));
            }
        }
    }
    if cpu < 1 || mem < 1 {
        return Err(unavailable("Не удалось измерить ресурсы"));
    }
    if let Some((total, idle)) = before {
        let (end, rest) = cpu_ticks().await?;
        if end <= total || rest < idle || rest - idle > end - total {
            return Err(unavailable("Неполная выборка CPU"));
        }
        let host_busy = cpu as f64 * 100. * (1. - (rest - idle) as f64 / (end - total) as f64);
        allocated += ((host_busy - busy).max(0.) * 10_000_000.).ceil() as i64;
        busy = busy.max(host_busy);
    }
    let (free_cpu, _) = available(cpu, mem, allocated + 100_000_000, used);
    let free_ram;
    let (mut swap_total, mut swap_free, mut swap_budget_mib) = (0, 0, 0);
    let physical_budget;
    let available_mem = if cfg!(target_os = "linux") {
        meminfo_mib(&fs::read_to_string("/proc/meminfo").await?, "MemAvailable")?
    } else {
        mem
    };
    if use_swap {
        if docker(&["info", "--format", "{{.SwapLimit}}"]).await? != "true" {
            return Err(unavailable("Docker не поддерживает ограничения swap"));
        }
        let info = fs::read_to_string("/proc/meminfo").await?;
        swap_total = meminfo_mib(&info, "SwapTotal")?;
        swap_free = meminfo_mib(&info, "SwapFree")?;
        (physical_budget, swap_budget_mib) = swap_budget(
            mem,
            meminfo_mib(&info, "MemAvailable")?,
            used,
            gap,
            swap_free,
            reserved_swap,
        );
        free_ram = swap_java_capacity(physical_budget, swap_budget_mib);
    } else {
        physical_budget = swap_budget(mem, available_mem, used, gap, 0, 0).0;
        free_ram = swap_java_capacity(physical_budget, 0);
    }
    let disk = storage::physical()
        .await?
        .saturating_sub((names.lines().count() as u64 + 1) * 16 * 1024 * 1024);
    if now().abs_diff(measured) > 20 {
        return Err(unavailable("Устарели данные узла"));
    }
    Ok(Capacity {
        measured,
        disk,
        cpu: free_cpu,
        ram: free_ram,
        cores: cpu,
        memory: mem,
        usage: (busy / cpu as f64).clamp(0., 100.),
        reserved: used.ceil() as i64,
        swap_enabled: use_swap,
        swap_total,
        swap_free,
        physical_budget,
        swap_budget: swap_budget_mib,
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
        if matches!(action, "start" | "resume" | "prepare" | "verify") {
            if let Some(storage) = quota::node_id()? {
                if storage != self.id {
                    return Err(bad("Ядро закреплено за узлом хранения"));
                }
            } else {
                let cfg = c.ok_or_else(denied)?;
                let dir = storage::checked(id, cfg).await?;
                let proof = uid();
                let marker = format!("{dir}/.probe-{proof}");
                fs::write(&marker, b"").await?;
                let response = self
                    .request(a, &format!("{id}/probe-{proof}"))
                    .json(&cfg)
                    .send()
                    .await;
                fs::remove_file(marker).await?;
                if !response.is_ok_and(|r| r.status().is_success()) {
                    return Err(unavailable(
                        "Узел не подтвердил доступ к общему разделу аккаунта",
                    ));
                }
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
            let v = res.json::<V>().await.unwrap_or_default();
            return Err(unavailable(
                v["error"].as_str().unwrap_or("Узел отклонил команду"),
            ));
        }
        let reply: V = res.json().await.map_err(|_| down())?;
        if action == "delete" && reply["removed"] != true {
            return Err(unavailable("Узел не подтвердил очистку ядра"));
        }
        if matches!(action, "start" | "resume" | "prepare" | "verify")
            && reply["port"] != c.ok_or_else(denied)?.port
        {
            return Err(unavailable("Узел не подтвердил игровой порт"));
        }
        Ok(reply)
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
    let storage = quota::node_id()?;
    for n in nodes(a)
        .await?
        .into_iter()
        .filter(|n| n.enabled && storage.is_none_or(|id| id == n.id))
    {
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
    Ok(all.iter().filter(|n|admin || n.enabled).map(|n|json!({"id":n.id,"url":if admin{&n.url}else{""},"enabled":n.enabled,"capacity":caps.get(&n.id).map(|cap|if admin {json!(cap)}else{json!({"cpu":cap.cpu,"ram":cap.ram,"swap_enabled":cap.swap_enabled,"physical_budget":cap.physical_budget})})})).collect())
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
    if let Some(ref n) = fixed {
        if !n.enabled {
            return Err(bad("На назначенном узле запрещён запуск"));
        }
        caps.get(&n.id).ok_or_else(down)?.check(c)?;
    }
    all.retain(|n| {
        n.enabled
            && fixed.as_ref().is_none_or(|f| f.id == n.id)
            && caps.get(&n.id).is_some_and(|cap| cap.fits(c))
    });
    all.into_iter()
        .min_by(|x, y| caps[&x.id].load.total_cmp(&caps[&y.id].load))
        .ok_or_else(|| {
            bad("Нет узлов со свежими метриками и достаточными CPU, RAM и местом на диске")
        })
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
    if id <= 0 {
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
    if let Some(op) = action.strip_prefix("storage-") {
        return quota::handle(id, c.as_ref().ok_or_else(denied)?, op).await;
    }
    if let Some(proof) = action.strip_prefix("probe-") {
        let dir = storage::checked(id, c.as_ref().ok_or_else(denied)?).await?;
        if proof.len() != 32
            || !proof.bytes().all(|b| b.is_ascii_hexdigit())
            || !fs::try_exists(format!("{dir}/.probe-{proof}")).await?
        {
            return Err(denied());
        }
        return ok();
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
        .route("/worker/quota/{owner}", post(quota::report))
        .route(
            "/worker/mod/{owner}/{id}/{token}/{file}",
            post(quota::receive),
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
    let rows=sqlx::query("SELECT s.id,login,config,node,source,target,phase,error,port FROM servers s JOIN users u ON u.id=s.owner JOIN placement p ON p.server=s.id LEFT JOIN moves m ON m.server=s.id ORDER BY s.id")
        .fetch_all(&a.db).await?;
    let metrics = a.metrics.lock().await;
    let mut items = vec![];
    for r in rows {
        let id: i64 = r.get(0);
        let c: V =
            serde_json::from_str(r.get(2)).map_err(|_| bad("Не удалось прочитать конфигурацию"))?;
        items.push(json!({"id":id,"port":r.get::<i64,_>(8),"owner":r.get::<String,_>(1),"name":c["name"],"cover":c["cover"],"ram":c["ram"],"cpu":c["cpu"],"node":r.get::<Option<i64>,_>(3),
            "source":r.get::<Option<i64>,_>(4),"target":r.get::<Option<i64>,_>(5),"phase":r.get::<Option<String>,_>(6),"error":r.get::<Option<String>,_>(7),
            "stats":metrics.get(&id).cloned().unwrap_or(json!({"state":"off"}))}));
    }
    Ok(items)
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    #[test]
    fn swap_budget_preserves_physical_and_disk_reserves() {
        let (physical, swap) = swap_budget(1936, 1437, 14., 0., 4076, 0);
        assert_eq!((physical, swap), (925, 3820));
        assert_eq!(swap_java_capacity(physical, swap), 3.75);
        assert_eq!(swap_limits(3072, physical, swap), Some((925, 3840)));
        assert_eq!(swap_limits(4096, physical, swap), None);
        assert_eq!(swap_limits(512, 511, 4096), None);
        let (physical, swap) = swap_budget(1936, 1437, 1014., 1000., 4076, 3000);
        assert_eq!((physical, swap), (0, 820));
        assert_eq!(swap_java_capacity(physical, swap), 0.);
    }
    #[test]
    fn admission_requires_fresh_complete_capacity() {
        let c:Config=serde_json::from_value(json!({"name":"test","cover":0,"loader":"Paper","version":"1.21.1","cpu":1.25,"ram":0.5,"settings":{},"mods":[]})).unwrap();
        let mut cap = Capacity {
            measured: now(),
            disk: 1 << 30,
            cpu: 1.25,
            ram: 0.5,
            ..Default::default()
        };
        assert!(cap.fits(&c));
        for fail in [
            Capacity {
                cpu: 1.,
                ..cap.clone()
            },
            Capacity {
                ram: 0.25,
                ..cap.clone()
            },
            Capacity {
                disk: (1 << 30) - 1,
                ..cap.clone()
            },
        ] {
            assert!(!fail.fits(&c));
        }
        cap.measured -= 21;
        assert!(!cap.fits(&c));
        assert!(serde_json::from_value::<Capacity>(json!({"cpu":2,"ram":4,"load":0})).is_err());
    }
    #[test]
    fn quarter_units_are_not_rounded_up() {
        assert_eq!(available(2, 1936, 0, 39.), (2., 0.5));
        assert_eq!(available(2, 4096, 1_750_000_000, 39.), (0.25, 2.5));
        assert_eq!(available(2, 1936, 1_750_000_001, 401.), (0., 0.));
        assert_eq!(available(2, 4096, 2_000_000_000, 0.), (0., 2.75));
    }
}
