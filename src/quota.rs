// The controller can delegate file operations to the authenticated storage worker.
// The worker and the host allocator never receive a client-supplied path.
use super::*;
use game::Config;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub fn node_id() -> Result<Option<i64>> {
    env::var("HOSTED_STORAGE_NODE")
        .ok()
        .map(|v| {
            v.parse()
                .ok()
                .filter(|n: &i64| *n > 0)
                .ok_or_else(|| unavailable("Некорректный ID узла хранения"))
        })
        .transpose()
}
async fn node(a: &App) -> Result<Option<cluster::Node>> {
    let Some(id) = node_id()? else {
        return Ok(None);
    };
    cluster::nodes(a)
        .await?
        .into_iter()
        .find(|n| n.id == id)
        .map(Some)
        .ok_or_else(|| unavailable("Нет узла хранения"))
}
fn offline() -> Error {
    unavailable("Нет доступа к разделу аккаунта. Запуск запрещён")
}
pub async fn allocator(op: &str, owner: i64) -> Result<bool> {
    let Ok(path) = env::var("HOSTED_QUOTA_SOCKET") else {
        return Ok(true);
    };
    tokio::time::timeout(Duration::from_secs(40), async {
        let mut stream = tokio::net::UnixStream::connect(path)
            .await
            .map_err(|_| offline())?;
        stream
            .write_all(format!("{op} {owner}\n").as_bytes())
            .await
            .map_err(|_| offline())?;
        let mut reply = String::new();
        stream
            .take(32)
            .read_to_string(&mut reply)
            .await
            .map_err(|_| offline())?;
        match reply.trim() {
            "ready" => Ok(true),
            "absent" => Ok(false),
            "full" => Err(bad(
                "На диске узла нет места для раздела 5 ГБ и системного резерва",
            )),
            _ => Err(offline()),
        }
    })
    .await
    .map_err(|_| offline())?
}
async fn send(req: reqwest::RequestBuilder) -> Result<V> {
    let r = req
        .timeout(Duration::from_secs(90))
        .send()
        .await
        .map_err(|_| offline())?;
    let status = r.status();
    let v = r.json::<V>().await.map_err(|_| offline())?;
    if !status.is_success() {
        return Err(bad(v["error"]
            .as_str()
            .unwrap_or("Узел хранения недоступен")));
    }
    Ok(v)
}
pub async fn usage(a: &App, owner: i64) -> Result<(u64, u64)> {
    let Some(n) = node(a).await? else {
        return storage::usage(owner).await;
    };
    let v = send(n.request(a, &format!("quota/{owner}"))).await?;
    Ok((
        v["used"].as_u64().ok_or_else(offline)?,
        v["free"].as_u64().ok_or_else(offline)?,
    ))
}
pub async fn report(Path(owner): Path<i64>) -> Result {
    if owner <= 0 {
        return Err(denied());
    }
    let (used, free) = storage::usage(owner).await?;
    Ok(Json(json!({"used":used,"free":free})))
}
pub async fn operation(a: &App, id: i64, c: &Config, action: &str) -> Result<()> {
    let Some(n) = node(a).await? else {
        return match action {
            "create" => storage::create(id, c).await,
            "stage" => storage::stage(id, c).await,
            "prune" => storage::prune(id, c).await,
            "remove" => storage::remove(id, c).await,
            "check" => storage::checked(id, c).await.map(|_| ()),
            _ => Err(denied()),
        };
    };
    let perform = async |op: &str| send(n.request(a, &format!("{id}/storage-{op}")).json(c)).await;
    let v = perform(action).await?;
    if v["ok"] != true {
        return Err(offline());
    }
    if matches!(action, "create" | "stage") {
        let result = async {
            let missing = v["missing"].as_array().ok_or_else(offline)?;
            for m in &c.mods {
                if missing.contains(&json!(m.file)) {
                    if m.source == "JAR" {
                        return Err(bad("Не найден загруженный мод"));
                    }
                    let bytes = fs::read(format!("data/cache/{}", m.file)).await?;
                    upload(a, id, c, &m.file, &bytes).await?;
                }
            }
            perform("check").await?;
            Ok(())
        }
        .await;
        if result.is_err() && action == "create" {
            let _ = perform("remove").await;
        }
        return result;
    }
    Ok(())
}
pub async fn upload(a: &App, id: i64, c: &Config, file: &str, body: &[u8]) -> Result<()> {
    let Some(n) = node(a).await? else {
        return storage::upload(id, c, file, body).await;
    };
    let token = c.storage.as_ref().ok_or_else(offline)?;
    let v = send(
        n.request(a, &format!("mod/{}/{id}/{token}/{file}", c.owner))
            .body(body.to_vec()),
    )
    .await?;
    if v["ok"] != true {
        return Err(offline());
    }
    Ok(())
}
pub async fn receive(
    Path((owner, id, token, file)): Path<(i64, i64, String, String)>,
    body: Bytes,
) -> Result {
    if id <= 0 || owner <= 0 || catalog::filename(&body)? != file {
        return Err(denied());
    }
    storage::put(id, owner, &token, &file, &body).await?;
    ok()
}
pub async fn handle(id: i64, c: &Config, op: &str) -> Result {
    match op {
        "create" => storage::mkdir(id, c).await?,
        "stage" | "check" => {}
        "prune" => {
            storage::prune(id, c).await?;
            return ok();
        }
        "remove" => {
            game::local_off(id).await?;
            storage::remove(id, c).await?;
            return ok();
        }
        _ => return Err(denied()),
    }
    let dir = storage::checked(id, c).await?;
    let mut missing = Vec::new();
    for m in &c.mods {
        if !fs::try_exists(format!("{dir}/mods/{}", m.file)).await? {
            missing.push(&m.file)
        }
    }
    if op == "check" && !missing.is_empty() {
        return Err(bad("На разделе отсутствуют моды ядра"));
    }
    Ok(Json(json!({"ok":true,"missing":missing})))
}
