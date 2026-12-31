// Persistent data stays on the account filesystem while runtime ownership changes.
use super::*;
use cluster::Node;
use game::{docker, name};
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
#[derive(Deserialize, Serialize)]
pub struct Part {
    action: String,
}
pub async fn archive(
    Path((id, token)): Path<(i64, String)>,
    Query(p): Query<Part>,
) -> Result<Bytes> {
    if id <= 0 || token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(denied());
    }
    let path = format!("data/move-{id}-{token}.tar");

    match p.action.as_str() {
        "list" => return Ok(volumes(id).await?.join("\n").into()),
        "empty" => {
            if !game::status(id).await?.is_empty() || !volumes(id).await?.is_empty() {
                return Err(bad("На целевом узле уже есть данные этого ядра"));
            }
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
    async fn op(&self, a: &App, node: &Node, action: &str) -> Result<()> {
        let p = Part {
            action: action.into(),
        };
        if node.id == 0 {
            archive(Path((self.id, self.token.clone())), Query(p)).await?;
        } else {
            node.request(a, &format!("archive/{}/{}", self.id, self.token))
                .query(&p)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|_| {
                    unavailable("Узел отклонил перенос. Проверьте версию узла и наличие копии мира")
                })?;
        }
        Ok(())
    }
    async fn copy(&self, a: &App, c: &game::Config) -> Result<()> {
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
            self.target.command(a, self.id, "resume", Some(c)).await?;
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
    if quota::node_id()?.is_some() {
        return Err(bad(
            "Для переноса на другой узел подключите общее хранилище",
        ));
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
        let (_, c) = game::read(a, self.id).await?;
        if c.storage.is_some() {
            self.target.command(a, self.id, "delete", None).await?;
        } else {
            self.op(a, &self.target, "discard").await?;
        }
        if self.active {
            let s = self.source.command(a, self.id, "sample", None).await?;
            if !matches!(s["state"].as_str(), Some("on" | "starting")) {
                self.source
                    .command(a, self.id, "resume", Some(&game::read(a, self.id).await?.1))
                    .await?;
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
            storage::ready(a, owner).await?;
            quota::operation(a, id, &c, "check").await?;
            self.target.command(a, id, "verify", Some(&c)).await?;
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
            self.copy(a, &c).await?;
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
