use super::*;
use tokio::process::Command;

#[derive(Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub owner: i64,
    #[serde(default)]
    pub storage: Option<String>,
    name: String,
    cover: u8,
    pub loader: String,
    pub version: String,
    pub ram: f64,
    pub cpu: f64,
    #[serde(default)]
    pub commands: Vec<String>,
    pub settings: HashMap<String, V>,
    pub mods: Vec<catalog::Mod>,
}
fn validate(c: &Config) -> Result<()> {
    if c.name.trim().is_empty()
        || c.name.chars().count() > 36
        || c.cover > 2
        || ![0.25, 0.5, 1., 2., 3., 4., 5., 6., 7., 8.].contains(&c.ram)
        || ![0.25, 0.5, 1., 1.25, 1.5, 2., 3., 4.].contains(&c.cpu)
        || c.version.is_empty()
        || c.version.len() > 24
        || !c.version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || !matches!(
            c.loader.as_str(),
            "Paper" | "Vanilla" | "Forge" | "Fabric" | "NeoForge"
        )
        || c.loader == "NeoForge" && c.version == "1.20.1"
        || c.commands.len() > 7
        || (!c.commands.is_empty() && version(&c.version) < (1, 13, 0))
        || c.commands.iter().any(|cmd| {
            !matches!(
                cmd.as_str(),
                "tp" | "time" | "weather" | "seed" | "spawnpoint" | "locate" | "gamemode"
            )
        })
        || c.mods.len() > 64
        || matches!(c.loader.as_str(), "Paper" | "Vanilla") && !c.mods.is_empty()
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
    let (owner, data, port, storage): (i64, String, i64, Option<String>) =
        sqlx::query_as("SELECT owner,config,port,storage FROM servers WHERE id=?")
            .bind(id)
            .fetch_one(&a.db)
            .await?;
    let mut c: Config =
        serde_json::from_str(&data).map_err(|_| bad("Не удалось прочитать конфигурацию"))?;
    c.port = port as u16;
    c.owner = owner;
    c.storage = storage;
    c.settings
        .entry("ONLINE_MODE".into())
        .or_insert(json!(true));
    Ok((owner, c))
}
pub async fn update(a: &App, id: i64, c: &Config) -> Result<()> {
    quota::operation(a, id, c, "stage").await?;
    sqlx::query("UPDATE servers SET config=? WHERE id=?")
        .bind(json!(c).to_string())
        .bind(id)
        .execute(&a.db)
        .await?;
    quota::operation(a, id, c, "prune").await
}
#[derive(Deserialize)]
pub struct Save {
    owner: i64,
    id: Option<i64>,
    config: Config,
}
pub async fn save(State(a): State<Shared>, h: HeaderMap, Json(input): Json<Save>) -> Result {
    let mut c = input.config;
    c.owner = input.owner;
    c.port = 0;
    c.storage = None;
    let me = auth(&a, &h).await?;
    me.access(input.owner)?;
    validate(&c)?;
    storage::ready(&a, input.owner).await?;
    if !a.versions.lock().await["releases"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == &c.version)
    {
        return Err(bad("Выберите стабильную версию Minecraft"));
    }
    if input.id.is_none() {
        billing::funds(&a, input.owner, billing::tier(&c)).await?;
    }
    let mut previous = vec![];
    let mut snapshot = None;
    if let Some(id) = input.id {
        let (owner, old) = read(&a, id).await?;
        if owner != input.owner {
            return Err(denied());
        }
        snapshot = Some(json!(old));
        c.port = old.port;
        c.storage = old.storage.clone();
        if old.loader != c.loader
            || old.version != c.version
            || [
                "SEED",
                "LEVEL_TYPE",
                "GENERATOR_SETTINGS",
                "GENERATE_STRUCTURES",
                "HARDCORE",
            ]
            .iter()
            .any(|&key| old.settings[key] != c.settings[key])
        {
            return Err(bad(
                "Версию, загрузчик и генерацию мира выбирают при создании ядра",
            ));
        }
        previous = old.mods;
    }
    cluster::select(&a, input.id, &c, false).await?;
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
        ensure_off(&a, id).await?;
        update(&a, id, &c).await?;
        id
    } else {
        let mut tx = a.db.begin_with("BEGIN IMMEDIATE").await?;
        c.port = ports::allocate(&mut tx).await?;
        c.storage = Some(uid());
        let tier = billing::tier(&c);
        billing::charge(&mut tx, input.owner, tier).await?;
        let id = sqlx::query("INSERT INTO servers(port,storage,owner,config) VALUES(?,?,?,?)")
            .bind(c.port as i64)
            .bind(&c.storage)
            .bind(input.owner)
            .bind(json!(c).to_string())
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        sqlx::query("INSERT INTO placement(server,tier) VALUES(?,?)")
            .bind(id)
            .bind(tier)
            .execute(&mut *tx)
            .await?;
        quota::operation(&a, id, &c, "create").await?;
        tx.commit().await?;
        id
    };
    Ok(Json(json!({"id":id})))
}

pub async fn docker(args: &[&str]) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(if matches!(args[0], "run" | "create") {
            600
        } else {
            60
        }),
        Command::new("docker")
            .args(args)
            .env("RCON_PASSWORD", uid())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| unavailable("Сервер не ответил вовремя"))?
    .map_err(|_| unavailable("Служба запуска недоступна"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(unavailable(
            "Сервер не выполнил операцию. Проверьте доступность ресурсов и порта",
        ))
    }
}
pub fn name(id: i64) -> String {
    format!("hosted-mc-{id}")
}
pub async fn status(id: i64) -> Result<String> {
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
pub async fn ensure_off(a: &App, id: i64) -> Result<()> {
    migration::idle(a, id).await?;
    if let Some(node) = cluster::assigned(a, id).await? {
        node.command(a, id, "off", None).await?;
    }
    Ok(())
}
pub async fn local_off(id: i64) -> Result<()> {
    if !matches!(
        status(id).await?.as_str(),
        "" | "exited" | "dead" | "created"
    ) {
        return Err(bad("Сначала остановите ядро"));
    }
    Ok(())
}
async fn launch(id: i64, c: &Config, create_only: bool) -> Result<()> {
    validate(c)?;
    let swap = cluster::launch_memory(c).await?;
    let n = name(id);
    let net = format!("{n}-net");
    if docker(&["network", "ls", "--filter", &format!("name=^{net}$"), "-q"])
        .await?
        .is_empty()
    {
        docker(&["network", "create", &net]).await?;
    }
    let local = storage::checked(id, c).await?;
    if c.port < 1024 {
        return Err(bad("Неверный игровой порт"));
    }
    let root = env::var("HOST_DATA").unwrap_or(
        fs::canonicalize("data")
            .await?
            .to_string_lossy()
            .to_string(),
    );
    let volume = format!("type=bind,src={local}/world,dst=/data,bind-recursive=disabled");
    let mount = format!("type=bind,src={local}/mods,dst=/mods,readonly,bind-recursive=disabled");
    let port = format!(
        "{}:{}:25565",
        env::var("GAME_BIND").unwrap_or("127.0.0.1".into()),
        c.port
    );
    let memory = format!(
        "{}m",
        swap.map(|(resident, _)| resident)
            .unwrap_or((c.ram * 1024.) as i64 + 768)
    );
    let cpu = c.cpu.to_string();
    let mut args = vec![
        if create_only { "create" } else { "run" },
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
        "--read-only",
        "--tmpfs",
        "/tmp:rw,nosuid,nodev,size=128m",
        "--mount",
        &volume,
        "--mount",
        &mount,
    ];
    let swap_limit = swap.map(|(_, total)| format!("{total}m"));
    if let Some(limit) = &swap_limit {
        args.extend(["--memory-swap", limit]);
    }
    if swap_limit.is_none() {
        args.extend(["--memory-swap", &memory]);
    }
    if !create_only {
        args.push("-d");
    }
    let grant_mount = format!("{root}/grants-{id}.jar:/grants.jar:ro");
    let mut vars = vec![
        "RCON_PASSWORD".into(),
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
        format!("MEMORY={}M", (c.ram * 1024.) as u32),
    ];
    if !c.commands.is_empty() {
        fs::copy("target/grants.jar", format!("data/grants-{id}.jar"))
            .await
            .map_err(|_| unavailable("На узле нет модуля разрешённых команд"))?;
        args.extend(["-v", &grant_mount]);
        let mut grants = c.commands.clone();
        if grants.iter().any(|s| s == "tp") {
            grants.push("teleport".into())
        }
        vars.push(format!(
            "JVM_OPTS=-javaagent:/grants.jar={}",
            grants.join(",")
        ));
    }
    for (k, v) in &c.settings {
        if k == "ENFORCE_SECURE_PROFILE" && c.settings["ONLINE_MODE"] == false {
            vars.push("ENFORCE_SECURE_PROFILE=false".into());
            continue;
        }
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
    args.push(match version(&c.version) {
        (1, 0..=16, _) => "itzg/minecraft-server:java8",
        (1, 17, _) => "itzg/minecraft-server:java16",
        (1, 18..=19, _) | (1, 20, 0..=4) => "itzg/minecraft-server:java17",
        (1, _, _) => "itzg/minecraft-server:java21",
        _ => "itzg/minecraft-server:java25",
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
    migration::idle(&a, id).await?;
    let node = cluster::assigned(&a, id).await?;
    match action.as_str() {
        "start" if op.eula => {
            storage::ready(&a, owner).await?;
            quota::operation(&a, id, &c, "check").await?;
            billing::funds(&a, owner, 1).await?;
            let n = cluster::select(&a, Some(id), &c, true).await?;
            if n.id != 0
                && transfers(&c.version)
                && env::var("TRANSFER_BIND").is_ok_and(|v| !v.is_empty())
                && !ports::free(c.port)
            {
                return Err(bad("Игровой порт занят на панели"));
            }
            sqlx::query("UPDATE placement SET node=?, generation=generation+1 WHERE server=?")
                .bind(n.id)
                .bind(id)
                .execute(&a.db)
                .await?;
            n.command(&a, id, "start", Some(&c)).await?;
            billing::meter(&a, id, true).await?;
            a.metrics
                .lock()
                .await
                .insert(id, json!({"state":"starting"}));
        }
        "stop" | "delete" => {
            if let Some(n) = node {
                n.command(&a, id, &action, None).await?;
            }
            sqlx::query("UPDATE placement SET generation=generation+1 WHERE server=?")
                .bind(id)
                .execute(&a.db)
                .await?;
            transfer::close(&a, id).await;
            billing::meter(&a, id, false).await?;
            if action == "delete" {
                quota::operation(&a, id, &c, "remove").await?;
                sqlx::query("DELETE FROM servers WHERE id=?")
                    .bind(id)
                    .execute(&a.db)
                    .await?;
            }
            a.metrics.lock().await.remove(&id);
        }
        _ => return Err(bad("Для запуска примите EULA Minecraft")),
    }
    ok()
}
fn version(s: &str) -> (u32, u32, u32) {
    let mut v = s.split('.').map(|x| x.parse().unwrap_or_default());
    (
        v.next().unwrap_or_default(),
        v.next().unwrap_or_default(),
        v.next().unwrap_or_default(),
    )
}
pub fn transfers(s: &str) -> bool {
    version(s) >= (1, 20, 5)
}
static START_LOCK: Mutex<()> = Mutex::const_new(());
pub async fn execute(id: i64, action: &str, c: Option<&Config>) -> Result<V> {
    let _guard = if matches!(action, "start" | "resume" | "prepare" | "delete" | "stop") {
        Some(START_LOCK.lock().await)
    } else {
        None
    };
    let n = name(id);
    if matches!(action, "start" | "resume" | "prepare") {
        let cfg = c.ok_or_else(denied)?;
        validate(cfg)?;
        storage::checked(id, cfg).await?;
        if !ports::free(cfg.port) {
            return Err(bad("Игровой порт занят на узле"));
        }
        if cfg.port < 1024 {
            return Err(bad("Неверный игровой порт"));
        }
        if !migration::volumes(id).await?.is_empty() {
            return Err(bad("Сначала перенесите старые тома в раздел аккаунта"));
        }
    }
    match action {
        "sample" => return sample(id).await,
        "flush" => {
            docker(&["exec", &n, "rcon-cli", "save-all", "flush"]).await?;
        }
        "off" => local_off(id).await?,
        "stop" => {
            docker(&["stop", &n]).await?;
        }
        "verify" => {
            storage::checked(id, c.ok_or_else(denied)?).await?;
        }
        "prepare" => {
            if !status(id).await?.is_empty() {
                return Err(bad("На узле уже есть это ядро"));
            }
            launch(id, c.ok_or_else(denied)?, true).await?;
        }
        "resume" => {
            let cfg = c.ok_or_else(denied)?;
            validate(cfg)?;
            let path = storage::checked(id, cfg).await?;
            cluster::check_resume(&n, cfg, &path).await?;
            docker(&["start", &n]).await?;
        }
        "start" | "delete" => {
            if action == "delete" && status(id).await? == "running" {
                docker(&["stop", &n]).await?;
            }
            local_off(id).await?;
            if !status(id).await?.is_empty() {
                docker(&["rm", &n]).await?;
            }
            if action == "start" {
                launch(id, c.ok_or_else(denied)?, false).await?;
            } else {
                let net = format!("{n}-net");
                if !docker(&["network", "ls", "--filter", &format!("name=^{net}$"), "-q"])
                    .await?
                    .is_empty()
                {
                    docker(&["network", "rm", &net]).await?;
                }
                for volume in migration::volumes(id).await? {
                    docker(&["volume", "rm", &volume]).await?;
                }
                if !status(id).await?.is_empty()
                    || !migration::volumes(id).await?.is_empty()
                    || !docker(&["network", "ls", "--filter", &format!("name=^{net}$"), "-q"])
                        .await?
                        .is_empty()
                {
                    return Err(unavailable("Не подтверждено удаление ресурсов ядра"));
                }
                let mods = format!("data/mods/{id}");
                if fs::try_exists(&mods).await? {
                    fs::remove_dir_all(mods).await?;
                }
                let grants = format!("data/grants-{id}.jar");
                if fs::try_exists(&grants).await? {
                    fs::remove_file(grants).await?;
                }
            }
        }
        _ => return Err(denied()),
    }
    Ok(json!({"ok":true,"removed":action=="delete","port":c.map(|x|x.port)}))
}
pub fn memory_mb(s: &str) -> f64 {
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
async fn monitor(a: Shared, id: i64, generation: i64) -> Result<()> {
    let _guard = a.lock.lock().await;
    let Some(n) = cluster::assigned(&a, id).await? else {
        return Ok(());
    };
    drop(_guard);
    let mut stats = n
        .command(&a, id, "sample", None)
        .await
        .unwrap_or(json!({"state":"unknown"}));
    let _guard = a.lock.lock().await;
    if sqlx::query_scalar::<_, i64>("SELECT generation FROM placement WHERE server=?")
        .bind(id)
        .fetch_optional(&a.db)
        .await?
        != Some(generation)
    {
        return Ok(());
    }
    let running = matches!(stats["state"].as_str(), Some("on" | "starting"));
    if stats["state"] != "unknown" && billing::meter(&a, id, running).await? {
        n.command(&a, id, "stop", None).await?;
        stats = json!({"state":"off"});
    }
    let (owner, c) = read(&a, id).await?;
    if stats["state"] == "on"
        && c.storage.is_some()
        && storage::report(&a, owner).await?["warning"] == true
    {
        let saved = a
            .metrics
            .lock()
            .await
            .get(&id)
            .is_some_and(|s| s["flushRequested"] == true);
        stats["flushRequested"] = json!(saved || n.command(&a, id, "flush", None).await.is_ok());
    }
    if stats["state"] == "on" && n.id != 0 && transfers(&c.version) {
        stats["transfer"] = json!(transfer::open(&a, id, n.host(), c.port).await);
    } else {
        transfer::close(&a, id).await;
    }
    a.metrics.lock().await.insert(id, stats);
    Ok(())
}
pub async fn poll(a: &Shared) {
    let Ok(ids) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT server,generation FROM placement WHERE node IS NOT NULL AND server NOT IN (SELECT server FROM moves WHERE phase IN ('copy','rollback'))",
    )
    .fetch_all(&a.db)
    .await
    else {
        return;
    };
    let mut jobs = tokio::task::JoinSet::new();
    for (id, generation) in ids {
        jobs.spawn(monitor(a.clone(), id, generation));
    }
    while let Some(res) = jobs.join_next().await {
        if !matches!(res, Ok(Ok(()))) {
            eprintln!("Не удалось обновить состояние ядра")
        }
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
            owner: 1,
            port: 25565,
            storage: None,
            name: "Тайга".into(),
            cover: 0,
            version: "1.21.1".into(),
            loader: "Fabric".into(),
            cpu: 2.,
            ram: 3.,
            commands: vec![],
            mods: vec![],
            settings,
        }
    }
    #[test]
    fn fractional_resources_keep_legacy_configs_and_exact_billing() {
        let old = config();
        let mut data = json!(old);
        assert!(serde_json::from_value::<Config>(data.clone()).is_ok());
        for (cpu, ram) in [
            (0.25, 0.25),
            (0.5, 0.5),
            (1.0, 1.0),
            (1.25, 2.0),
            (1.5, 3.0),
        ] {
            data["cpu"] = json!(cpu);
            data["ram"] = json!(ram);
            let c: Config =
                serde_json::from_value(data.clone()).expect("fractional resource config");
            assert!(validate(&c).is_ok());
            assert_eq!(
                billing::rate(&c),
                (375.0_f64 * cpu).round() as i64 + (187.5_f64 * ram).round() as i64
            );
        }
        data["cpu"] = json!(0.3);
        assert!(
            serde_json::from_value::<Config>(data.clone()).map_or(true, |c| validate(&c).is_err())
        );
        data["cpu"] = json!(0.5);
        data["ram"] = json!(0.1);
        assert!(serde_json::from_value::<Config>(data).map_or(true, |c| validate(&c).is_err()));
    }
    #[test]
    fn creation_prices() {
        let mut c = config();
        assert_eq!(billing::tier(&c), 2500);
        c.loader = "Paper".into();
        assert_eq!(billing::tier(&c), 1000);
        c.loader = "Fabric".into();
        c.mods = ["gvQqBUqZ", "P7dR8mSH", "uXXizFIs"]
            .iter()
            .map(|id| catalog::Mod {
                key: id.to_string(),
                title: id.to_string(),
                source: "Modrinth".into(),
                file: String::new(),
            })
            .collect();
        assert_eq!(billing::tier(&c), 700);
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
