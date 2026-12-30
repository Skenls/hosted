// Named world volumes contain the persistent game state. Recreate the runtime from the
// panel configuration so bind paths, credentials and port bindings belong to the new host.
use super::*;
use cluster::Node;
use game::{docker, name};
use sha2::{Digest, Sha256};
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

const BLOCK: usize = 4 * 1024 * 1024;
fn owned(id: i64, volume: &str) -> bool {
    volume
        .strip_prefix(&format!("{}-", name(id)))
        .and_then(|v| v.split_once('-'))
        .is_some_and(|(loader, version)| {
            matches!(
                loader,
                "Paper" | "Vanilla" | "Fabric" | "Forge" | "NeoForge"
            ) && !version.is_empty()
                && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        })
}
pub async fn volumes(id: i64) -> Result<Vec<String>> {
    Ok(docker(&[
        "volume",
        "ls",
        "-q",
        "--filter",
        &format!("name=^{}-", name(id)),
    ])
    .await?
    .lines()
    .filter(|v| owned(id, v))
    .map(String::from)
    .collect())
}
async fn digest(path: &str) -> Result<String> {
    let mut file = fs::File::open(path).await?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
async fn tar(path: &str, volume: &str, restore: bool) -> Result<()> {
    let mut cmd = tokio::process::Command::new("docker");
    cmd.kill_on_drop(true).args([
        "run",
        "--rm",
        "--network=none",
        "--read-only",
        "--security-opt=no-new-privileges",
        "--pids-limit=32",
        "--memory=256m",
        "-i",
        "-v",
    ]);
    if restore {
        cmd.arg(format!("{volume}:/world"))
            .stdin(fs::File::open(path).await?.into_std().await);
    } else {
        cmd.arg(format!("{volume}:/world:ro"))
            .stdout(fs::File::create(path).await?.into_std().await);
    }
    cmd.args([
        "debian:bookworm-slim",
        "tar",
        "-C",
        "/world",
        if restore { "-xpf" } else { "-cpf" },
        "-",
    ]);
    if !restore {
        cmd.arg(".");
    }
    if !tokio::time::timeout(Duration::from_secs(1800), cmd.status())
        .await
        .map_err(|_| unavailable("Истекло время переноса"))??
        .success()
    {
        return Err(unavailable("Не удалось перенести файлы мира"));
    }
    Ok(())
}
#[derive(Deserialize, Serialize)]
pub struct Part {
    action: String,
    volume: String,
    offset: u64,
    hash: String,
}
pub async fn archive(
    Path((id, token)): Path<(i64, String)>,
    Query(p): Query<Part>,
    data: Bytes,
) -> Result<Bytes> {
    if !(1..=39000).contains(&id)
        || token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
        || data.len() > BLOCK
    {
        return Err(denied());
    }
    let path = format!("data/move-{id}-{token}.tar");
    let volume = &p.volume;
    match p.action.as_str() {
        "list" => return Ok(volumes(id).await?.join("\n").into()),
        "empty" => {
            if !game::status(id).await?.is_empty() || !volumes(id).await?.is_empty() {
                return Err(bad("На целевом узле уже есть данные этого ядра"));
            }
        }
        "export" if owned(id, volume) => {
            game::local_off(id).await?;
            if !volumes(id).await?.contains(volume) {
                return Err(denied());
            }
            tar(&path, volume, false).await?;
            return Ok(digest(&path).await?.into());
        }
        "read" => {
            let mut file = fs::File::open(path).await?;
            file.seek(SeekFrom::Start(p.offset)).await?;
            let mut buf = Vec::with_capacity(BLOCK);
            file.take(BLOCK as u64).read_to_end(&mut buf).await?;
            return Ok(buf.into());
        }
        "write" => {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(p.offset == 0)
                .open(path)
                .await?;
            if f.metadata().await?.len() != p.offset {
                return Err(bad("Нарушен порядок передачи"));
            }
            f.seek(SeekFrom::Start(p.offset)).await?;
            f.write_all(&data).await?;
            f.flush().await?;
        }
        "import" if owned(id, volume) => {
            if digest(&path).await? != p.hash {
                return Err(bad("Контрольная сумма мира не совпала"));
            }
            if volumes(id).await?.contains(volume) {
                return Err(bad("На узле уже есть такой мир"));
            }
            docker(&[
                "volume",
                "create",
                "--label",
                &format!("hosted.move={token}"),
                volume,
            ])
            .await?;
            tar(&path, volume, true).await?;
        }
        "discard" => {
            let all = volumes(id).await?;
            if !all.is_empty() {
                for v in all {
                    if docker(&[
                        "volume",
                        "inspect",
                        "--format",
                        "{{index .Labels \"hosted.move\"}}",
                        &v,
                    ])
                    .await?
                        != token
                    {
                        return Err(bad("Обнаружена чужая копия мира"));
                    }
                }
                game::execute(id, "delete", None).await?;
            }
        }
        "clear" => {
            if fs::try_exists(&path).await? {
                fs::remove_file(path).await?;
            }
        }
        _ => return Err(denied()),
    }
    Ok(Bytes::new())
}

struct Job {
    id: i64,
    source: Node,
    target: Node,
    token: String,
    active: bool,
}
impl Job {
    async fn part(
        &self,
        a: &App,
        node: &Node,
        action: &str,
        volume: &str,
        offset: u64,
        hash: &str,
        data: Bytes,
    ) -> Result<Bytes> {
        let p = Part {
            action: action.into(),
            volume: volume.into(),
            offset,
            hash: hash.into(),
        };
        if node.id == 0 {
            return archive(Path((self.id, self.token.clone())), Query(p), data).await;
        }
        let mut res = node
            .request(a, &format!("archive/{}/{}", self.id, self.token))
            .query(&p)
            .timeout(Duration::from_secs(1900))
            .body(data)
            .send()
            .await
            .map_err(|_| unavailable("Прервалась связь с узлом"))?;
        if !res.status().is_success() || res.content_length().is_some_and(|n| n > BLOCK as u64) {
            return Err(unavailable(
                "Узел отклонил перенос. Проверьте версию узла, место и наличие копии мира",
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|_| unavailable("Прервалась передача мира"))?
        {
            if bytes.len() + chunk.len() > BLOCK {
                return Err(bad("Слишком большой блок данных"));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes.into())
    }
    async fn op(&self, a: &App, node: &Node, action: &str) -> Result<Bytes> {
        self.part(a, node, action, "", 0, "", Bytes::new()).await
    }
    async fn copy(&self, a: &App, c: &game::Config, list: &str) -> Result<()> {
        for v in list.lines() {
            if !owned(self.id, v) {
                return Err(denied());
            }
            let hash = self
                .part(a, &self.source, "export", v, 0, "", Bytes::new())
                .await?;
            let mut offset = 0;
            loop {
                let b = self
                    .part(a, &self.source, "read", v, offset, "", Bytes::new())
                    .await?;
                let count = b.len();
                if count == 0 {
                    break;
                }
                self.part(a, &self.target, "write", v, offset, "", b)
                    .await?;
                offset += count as u64;
                if count < BLOCK {
                    break;
                }
            }
            self.part(
                a,
                &self.target,
                "import",
                v,
                0,
                std::str::from_utf8(&hash).map_err(|_| denied())?,
                Bytes::new(),
            )
            .await?;
        }
        self.target.command(a, self.id, "prepare", Some(c)).await?;
        if self.active {
            let guard = a.lock.lock().await;
            let enabled: bool = sqlx::query_scalar("SELECT enabled FROM nodes WHERE id=?")
                .bind(self.target.id)
                .fetch_one(&a.db)
                .await?;
            if !enabled || !self.target.capacity(a).await?.fits(c) {
                return Err(bad("На целевом узле больше нет свободных ресурсов"));
            }
            billing::funds(a, game::read(a, self.id).await?.0, 1).await?;
            self.target.command(a, self.id, "resume", None).await?;
            drop(guard);
            for _ in 0..120 {
                let s = self.target.command(a, self.id, "sample", None).await?;
                match s["state"].as_str() {
                    Some("on") => return Ok(()),
                    Some("starting") => tokio::time::sleep(Duration::from_secs(3)).await,
                    _ => break,
                }
            }
            return Err(unavailable("На новом узле ядро не запустилось"));
        }
        Ok(())
    }
}

pub async fn idle(a: &App, id: i64) -> Result<()> {
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM moves WHERE server=? AND phase!='failed')",
    )
    .bind(id)
    .fetch_one(&a.db)
    .await?
    {
        return Err(bad("Идёт перенос ядра"));
    }
    Ok(())
}
#[derive(Deserialize)]
pub struct Move {
    source: i64,
    target: i64,
    id: Option<i64>,
}
pub async fn enqueue(State(a): State<Shared>, h: HeaderMap, Json(m): Json<Move>) -> Result {
    let _guard = a.lock.lock().await;
    if !auth(&a, &h).await?.admin {
        return Err(denied());
    }
    if m.source == m.target {
        return Err(bad("Выберите другой узел"));
    }
    let mut tx = a.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(id) = m.id {
        if sqlx::query("UPDATE moves SET error=NULL WHERE server=? AND source=? AND target=? AND phase IN ('cleanup','rollback') AND error IS NOT NULL")
            .bind(id).bind(m.source).bind(m.target).execute(&mut *tx).await?.rows_affected()>0{
            tx.commit().await?;
            return ok()
        }
    }
    let ids=sqlx::query_scalar::<_,i64>("SELECT server FROM placement WHERE node=? AND (? IS NULL OR server=?) AND EXISTS(SELECT 1 FROM nodes WHERE id=? AND enabled=1)")
        .bind(m.source).bind(m.id).bind(m.id).bind(m.target).fetch_all(&mut *tx).await?;
    if ids.is_empty() {
        return Err(bad("Проверьте выбранные узлы и ядра"));
    }
    for id in ids {
        if sqlx::query("INSERT INTO moves(server,source,target,token) VALUES(?,?,?,?) ON CONFLICT(server) DO UPDATE SET source=excluded.source,target=excluded.target,token=excluded.token,phase='queued',error=NULL WHERE phase='failed'")
            .bind(id).bind(m.source).bind(m.target).bind(uid()).execute(&mut *tx).await?.rows_affected()==0{
            return Err(bad("Ядро уже в очереди переноса"))
        }
    }
    tx.commit().await?;
    ok()
}
impl Job {
    async fn rollback(&self, a: &App) -> Result<()> {
        self.op(a, &self.target, "discard").await?;
        if self.active {
            let s = self.source.command(a, self.id, "sample", None).await?;
            if !matches!(s["state"].as_str(), Some("on" | "starting")) {
                self.source.command(a, self.id, "resume", None).await?;
            }
            billing::meter(a, self.id, true).await?;
        }
        Ok(())
    }
    async fn run(&mut self, a: &App, phase: &str) -> Result<()> {
        let id = self.id;
        if phase == "copy" || phase == "rollback" {
            // A process restart before the placement commit always returns ownership to the source.
            for n in [&self.source, &self.target] {
                let _ = self.op(a, n, "clear").await;
            }
            self.rollback(a).await?;
            sqlx::query("UPDATE moves SET phase='failed',error='Перенос прерван. Ядро осталось на исходном узле' WHERE server=?")
                .bind(id).execute(&a.db).await?;
            return Ok(());
        }
        if phase == "queued" {
            let (owner, c) = game::read(a, id).await?;
            let list = self.op(a, &self.source, "list").await?;
            let list = std::str::from_utf8(&list).map_err(|_| denied())?;
            if !list
                .lines()
                .any(|v| v == format!("{}-{}-{}", name(id), c.loader, c.version))
            {
                return Err(bad("На исходном узле не найден мир"));
            }
            self.op(a, &self.target, "empty").await?;
            let guard = a.lock.lock().await;
            let s = self.source.command(a, id, "sample", None).await?;
            self.active = matches!(s["state"].as_str(), Some("on" | "starting"));
            if !self.target.enabled || self.active && !self.target.capacity(a).await?.fits(&c) {
                return Err(bad(
                    "На целевом узле недостаточно ресурсов или запуск отключён",
                ));
            }
            if self.active {
                billing::funds(a, owner, 1).await?;
            }
            let mut tx = a.db.begin().await?;
            sqlx::query("UPDATE moves SET active=?,phase='copy' WHERE server=?")
                .bind(self.active)
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE placement SET generation=generation+1 WHERE server=?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            transfer::close(a, id).await;
            drop(guard);
            if self.active {
                self.source.command(a, id, "stop", None).await?;
            }
            billing::meter(a, id, false).await?;
            if self.active && self.source.command(a, id, "sample", None).await?["state"] != "off" {
                return Err(unavailable(
                    "Ядро не завершило работу штатно. Проверьте сохранение мира",
                ));
            }
            a.metrics.lock().await.insert(id, json!({"state":"off"}));
            self.copy(a, &c, list).await?;
            let _guard = a.lock.lock().await;
            let mut tx = a.db.begin().await?;
            sqlx::query("UPDATE placement SET node=?,generation=generation+1,tick=CASE WHEN ? THEN unixepoch() END WHERE server=?")
                .bind(self.target.id).bind(self.active && billing::enabled()).bind(id).execute(&mut *tx).await?;
            sqlx::query("UPDATE moves SET phase='cleanup' WHERE server=?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            if self.active {
                a.metrics.lock().await.insert(id, json!({"state":"on"}));
            }
        }
        for n in [&self.source, &self.target] {
            self.op(a, n, "clear").await?;
        }
        self.source.command(a, id, "delete", None).await?;
        sqlx::query("DELETE FROM moves WHERE server=?")
            .bind(id)
            .execute(&a.db)
            .await?;
        Ok(())
    }
}
async fn step(a: &App) -> Result<bool> {
    let Some((id,source,target,token,active,phase))=sqlx::query_as::<_,(i64,i64,i64,String,bool,String)>(
        "SELECT server,source,target,token,active,phase FROM moves WHERE error IS NULL ORDER BY phase='queued',server LIMIT 1")
        .fetch_optional(&a.db).await? else{return Ok(false)};
    let mut nodes = cluster::nodes(a)
        .await?
        .into_iter()
        .map(|n| (n.id, n))
        .collect::<HashMap<_, _>>();
    let mut job = Job {
        id,
        source: nodes.remove(&source).ok_or_else(denied)?,
        target: nodes.remove(&target).ok_or_else(denied)?,
        token,
        active,
    };
    if let Err(e) = job.run(a, &phase).await {
        let current: String = sqlx::query_scalar("SELECT phase FROM moves WHERE server=?")
            .bind(id)
            .fetch_one(&a.db)
            .await?;
        let mut next = current.as_str();
        let mut error = e.1;
        if current == "queued" {
            next = "failed"
        }
        if current == "copy" {
            for n in [&job.source, &job.target] {
                let _ = job.op(a, n, "clear").await;
            }
            if job.rollback(a).await.is_ok() {
                next = "failed"
            } else {
                next = "rollback";
                error =
                    "Не удалось вернуть ядро на исходный узел. Проверьте связь и повторите".into();
            }
        }
        sqlx::query("UPDATE moves SET phase=?,error=? WHERE server=?")
            .bind(next)
            .bind(error)
            .bind(id)
            .execute(&a.db)
            .await?;
    }
    Ok(true)
}
pub async fn poll(a: Shared) {
    loop {
        match step(&a).await {
            Ok(true) => continue,
            Err(e) => eprintln!("Перенос: {}", e.1),
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(2)).await
    }
}
