use super::*;
use tokio::process::Command;

#[derive(Serialize, Deserialize)]
pub struct Config {
    name: String,
    cover: u8,
    pub loader: String,
    version: String,
    ram: u8,
    cpu: u8,
    settings: HashMap<String, V>,
    pub mods: Vec<catalog::Mod>,
}
fn validate(c: &Config) -> Result<()> {
    if c.name.trim().is_empty()
        || c.name.chars().count() > 36
        || c.cover > 2
        || !(1..=8).contains(&c.ram)
        || !(1..=4).contains(&c.cpu)
        || !matches!(
            c.version.as_str(),
            "1.20.1" | "1.20.4" | "1.21.1" | "1.21.4"
        )
        || !matches!(c.loader.as_str(), "Paper" | "Forge" | "Fabric" | "NeoForge")
        || c.loader == "NeoForge" && c.version == "1.20.1"
        || c.mods.len() > 64
        || c.loader == "Paper" && !c.mods.is_empty()
    {
        return Err(bad("Проверьте название, версию, моды и лимиты ядра"));
    }
    let schema: V = serde_json::from_str(include_str!("../web/settings.json")).unwrap();
    let fields: HashMap<_, _> = schema
        .as_object()
        .unwrap()
        .values()
        .flat_map(|group| group.as_object().unwrap())
        .collect();
    if fields.len() != c.settings.len() {
        return Err(bad("Обновите страницу для загрузки параметров"));
    }
    for (k, v) in &c.settings {
        let spec = fields.get(k).ok_or_else(denied)?;
        let valid = match &spec[1] {
            V::Bool(_) => v.is_boolean(),
            V::Number(_) => v.as_i64().is_some_and(|n| {
                (spec[2].as_i64().unwrap()..=spec[3].as_i64().unwrap()).contains(&n)
            }),
            V::String(_) if spec[2].is_object() => {
                v.as_str().is_some_and(|s| spec[2].get(s).is_some())
            }
            V::String(_) => v.as_str().is_some_and(|s| {
                s.chars().count() <= spec[2].as_u64().unwrap() as usize
                    && !s.contains(['%', '\\', '$', '\0', '\r', '\n'])
                    && match k.as_str() {
                        "WHITELIST" | "OPS" => {
                            s.is_empty()
                                || s.split(',').all(|name| {
                                    (1..=16).contains(&name.len())
                                        && name
                                            .bytes()
                                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                })
                        }
                        "GENERATOR_SETTINGS" => {
                            serde_json::from_str::<V>(s).is_ok_and(|v| v.is_object())
                        }
                        "RESOURCE_PACK" => s.is_empty() || s.starts_with("https://"),
                        "RESOURCE_PACK_SHA1" => {
                            s.is_empty()
                                || s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        }
                        "RESOURCE_PACK_ID" => s.is_empty() || Uuid::parse_str(s).is_ok(),
                        _ => true,
                    }
            }),
            _ => false,
        };
        if !valid {
            return Err(bad(&format!(
                "Проверьте поле «{}»",
                spec[0].as_str().unwrap()
            )));
        }
    }
    Ok(())
}
pub async fn read(a: &App, id: i64) -> Result<(i64, Config)> {
    let (owner, data): (i64, String) =
        sqlx::query_as("SELECT owner,config FROM servers WHERE id=?")
            .bind(id)
            .fetch_one(&a.db)
            .await?;
    Ok((
        owner,
        serde_json::from_str(&data).map_err(|_| bad("Не удалось прочитать конфигурацию"))?,
    ))
}
pub async fn update(a: &App, id: i64, c: &Config) -> Result<()> {
    sqlx::query("UPDATE servers SET config=? WHERE id=?")
        .bind(json!(c).to_string())
        .bind(id)
        .execute(&a.db)
        .await?;
    Ok(())
}
#[derive(Deserialize)]
pub struct Save {
    owner: i64,
    id: Option<i64>,
    config: Config,
}
pub async fn save(State(a): State<Shared>, h: HeaderMap, Json(input): Json<Save>) -> Result {
    let mut c = input.config;
    let me = auth(&a, &h).await?;
    me.access(input.owner)?;
    validate(&c)?;
    let mut previous = vec![];
    let mut snapshot = None;
    if let Some(id) = input.id {
        let (owner, old) = read(&a, id).await?;
        if owner != input.owner {
            return Err(denied());
        }
        snapshot = Some(json!(old));
        if old.loader == c.loader && old.version == c.version {
            previous = old.mods
        }
    }
    let mut seen = std::collections::HashSet::new();
    for m in &mut c.mods {
        if m.title.len() > 180 || m.title.is_empty() {
            return Err(bad("Некорректное имя мода"));
        }
        if let Some(old) = previous
            .iter()
            .find(|x| x.key == m.key && x.source == m.source)
        {
            *m = old.clone()
        } else {
            catalog::install(&a, m, &c.version, &c.loader).await?
        }
        if !seen.insert(m.file.clone()) {
            return Err(bad("Один мод добавлен дважды"));
        }
    }
    let _g = a.lock.lock().await;
    auth(&a, &h).await?.access(input.owner)?;
    let id = if let Some(id) = input.id {
        if Some(json!(read(&a, id).await?.1)) != snapshot {
            return Err(bad("Сборка изменилась. Откройте настройки заново"));
        }
        ensure_off(id).await?;
        update(&a, id, &c).await?;
        id
    } else {
        sqlx::query("INSERT INTO servers(owner,config) VALUES(?,?)")
            .bind(input.owner)
            .bind(json!(c).to_string())
            .execute(&a.db)
            .await?
            .last_insert_rowid()
    };
    Ok(Json(json!({"id":id})))
}

async fn docker(args: &[&str]) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(if args[0] == "run" { 600 } else { 60 }),
        Command::new("docker")
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| unavailable("Docker не ответил вовремя"))?
    .map_err(|_| unavailable("Docker CLI не найден"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(unavailable(
            "Ошибка Docker. Проверьте демон, образ, память и свободный порт",
        ))
    }
}
fn name(id: i64) -> String {
    format!("hosted-mc-{id}")
}
async fn status(id: i64) -> Result<String> {
    docker(&[
        "ps",
        "-a",
        "--filter",
        &format!("name=^/{}$", name(id)),
        "--format",
        "{{.State}}",
    ])
    .await
}
pub async fn ensure_off(id: i64) -> Result<()> {
    if !matches!(
        status(id).await?.as_str(),
        "" | "exited" | "dead" | "created"
    ) {
        return Err(bad("Сначала остановите ядро"));
    }
    Ok(())
}
async fn launch(id: i64, c: &Config) -> Result<()> {
    validate(c)?;
    let n = name(id);
    let net = format!("{n}-net");
    if docker(&["network", "ls", "--filter", &format!("name=^{net}$"), "-q"])
        .await?
        .is_empty()
    {
        docker(&["network", "create", &net]).await?;
    }
    let local = format!("data/mods/{id}");
    if fs::try_exists(&local).await? {
        fs::remove_dir_all(&local).await?
    }
    fs::create_dir_all(&local).await?;
    for m in &c.mods {
        fs::copy(
            format!("data/cache/{}", m.file),
            format!("{local}/{}", m.file),
        )
        .await?;
    }
    let root = env::var("HOST_DATA").unwrap_or(
        fs::canonicalize("data")
            .await?
            .to_string_lossy()
            .to_string(),
    );
    let volume = format!("{n}-{}-{}:/data", c.loader, c.version);
    let mount = format!("{root}/mods/{id}:/mods:ro");
    let port = format!(
        "{}:{}:25565",
        env::var("GAME_BIND").unwrap_or("127.0.0.1".into()),
        25564 + id
    );
    let memory = format!("{}m", c.ram as u32 * 1024 + 768);
    let cpu = c.cpu.to_string();
    let mut args = vec![
        "run",
        "-d",
        "--name",
        &n,
        "--network",
        &net,
        "--restart=no",
        "--stop-timeout",
        "40",
        "--pids-limit",
        "512",
        "--memory",
        &memory,
        "--cpus",
        &cpu,
        "--security-opt",
        "no-new-privileges",
        "--log-opt",
        "max-size=8m",
        "--log-opt",
        "max-file=2",
        "-p",
        &port,
        "-v",
        &volume,
        "-v",
        &mount,
    ];
    let mut vars = vec![
        "EULA=TRUE".into(),
        "ENABLE_AUTOSTOP=TRUE".into(),
        "AUTOSTOP_TIMEOUT_EST=600".into(),
        "AUTOSTOP_TIMEOUT_INIT=600".into(),
        "AUTOSTOP_PERIOD=5".into(),
        "REMOVE_OLD_MODS=TRUE".into(),
        "EXISTING_OPS_FILE=SYNCHRONIZE".into(),
        "EXISTING_WHITELIST_FILE=SYNCHRONIZE".into(),
        format!("TYPE={}", c.loader.to_uppercase()),
        format!("VERSION={}", c.version),
        format!("MEMORY={}G", c.ram),
    ];
    for (k, v) in &c.settings {
        let value = if let Some(s) = v.as_str() {
            s.to_owned()
        } else {
            v.to_string()
        };
        vars.push(format!("{k}={value}"))
    }
    for v in &vars {
        args.extend(["-e", v])
    }
    args.push(if c.version.starts_with("1.20.") {
        "itzg/minecraft-server:java17"
    } else {
        "itzg/minecraft-server:java21"
    });
    docker(&args).await?;
    Ok(())
}
#[derive(Deserialize)]
pub struct Operation {
    #[serde(default)]
    eula: bool,
}
pub async fn control(
    State(a): State<Shared>,
    Path((id, action)): Path<(i64, String)>,
    h: HeaderMap,
    Json(op): Json<Operation>,
) -> Result {
    let _g = a.lock.lock().await;
    let me = auth(&a, &h).await?;
    let (owner, c) = read(&a, id).await?;
    me.access(owner)?;
    let n = name(id);
    let state = status(id).await?;
    if action == "stop" {
        docker(&["stop", &n]).await?;
        a.metrics.lock().await.remove(&id);
        return ok();
    }
    ensure_off(id).await?;
    match action.as_str() {
        "start" if op.eula => {
            if !state.is_empty() {
                docker(&["rm", &n]).await?;
            }
            launch(id, &c).await?;
            a.metrics
                .lock()
                .await
                .insert(id, json!({"state":"starting"}));
        }
        "delete" => {
            if !state.is_empty() {
                docker(&["rm", &n]).await?;
            }
            let net = format!("{n}-net");
            if !docker(&["network", "ls", "--filter", &format!("name=^{net}$"), "-q"])
                .await?
                .is_empty()
            {
                docker(&["network", "rm", &net]).await?;
            }
            sqlx::query("DELETE FROM servers WHERE id=?")
                .bind(id)
                .execute(&a.db)
                .await?;
            a.metrics.lock().await.remove(&id);
        }
        _ => return Err(bad("Для запуска примите EULA Minecraft")),
    }
    ok()
}

fn memory_mb(s: &str) -> f64 {
    let raw = s.split('/').next().unwrap_or("").trim();
    let n: f64 = raw
        .trim_end_matches(char::is_alphabetic)
        .parse()
        .unwrap_or_default();
    if raw.ends_with("GiB") {
        n * 1024.
    } else if raw.ends_with("MiB") {
        n
    } else {
        n / 1024.
    }
}
async fn sample(id: i64) -> Result<V> {
    let n = name(id);
    match status(id).await?.as_str() {
        "running" => {
            let stats_args = [
                "stats",
                "--no-stream",
                "--format",
                "{{.CPUPerc}} {{.MemUsage}}",
                &n,
            ];
            let players_args = ["exec", &n, "rcon-cli", "list"];
            let (stats, online) = tokio::join!(docker(&stats_args), docker(&players_args));
            let stats = stats?;
            let (cpu, mem) = stats.split_once(' ').unwrap_or(("", ""));
            let cpu = cpu.trim_end_matches('%').parse::<f64>().ok();
            let players = online
                .ok()
                .and_then(|s| s.split_whitespace().find_map(|s| s.parse::<u32>().ok()));
            Ok(
                json!({"state":if players.is_some(){"on"}else{"starting"},"players":players,"cpu":cpu,"memory":memory_mb(mem)}),
            )
        }
        "exited" => {
            let exit = docker(&["inspect", "--format", "{{.State.ExitCode}}", &n]).await?;
            Ok(json!({"state":if exit=="0"{"off"}else{"error"}}))
        }
        _ => Ok(json!({"state":"off"})),
    }
}
pub async fn poll(a: &App) {
    let Ok(ids) = sqlx::query_scalar::<_, i64>("SELECT id FROM servers")
        .fetch_all(&a.db)
        .await
    else {
        return;
    };
    let mut jobs = tokio::task::JoinSet::new();
    for id in ids {
        jobs.spawn(async move { (id, sample(id).await.unwrap_or(json!({"state":"unknown"}))) });
    }
    while let Some(Ok((id, stats))) = jobs.join_next().await {
        a.metrics.lock().await.insert(id, stats);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> Config {
        let schema: V = serde_json::from_str(include_str!("../web/settings.json")).unwrap();
        let settings = schema
            .as_object()
            .unwrap()
            .values()
            .flat_map(|group| group.as_object().unwrap())
            .map(|(key, spec)| (key.clone(), spec[1].clone()))
            .collect();
        Config {
            name: "Тайга".into(),
            cover: 0,
            version: "1.21.1".into(),
            loader: "Fabric".into(),
            cpu: 2,
            ram: 3,
            mods: vec![],
            settings,
        }
    }
    #[test]
    fn only_known_properties_are_passed_to_docker() {
        let mut c = config();
        assert!(validate(&c).is_ok());
        c.settings.remove("PVP");
        c.settings.insert("TYPE".into(), json!("OTHER"));
        assert!(validate(&c).is_err());
    }
    #[test]
    fn rejects_invalid_world_options() {
        for (key, value) in [
            ("MAX_PLAYERS", json!(0)),
            ("MOTD", json!("%env:TEST%")),
            ("MODE", json!("invalid")),
            ("PVP", json!("false")),
            ("GENERATOR_SETTINGS", json!("[")),
        ] {
            let mut c = config();
            c.settings.insert(key.into(), value);
            assert!(validate(&c).is_err(), "{key}");
        }
    }
    #[test]
    fn supports_units_from_docker_stats() {
        assert_eq!(memory_mb("1.5GiB / 4GiB"), 1536.);
        assert_eq!(memory_mb("83.25MiB / 2GiB"), 83.25);
        assert_eq!(memory_mb("512KiB / 2GiB"), 0.5);
    }
}
