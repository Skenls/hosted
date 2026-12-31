// One dedicated, hard-sized filesystem per owner, shared by every node.
// The filesystem allocator, not a periodic du sample, arbitrates concurrent writes.
use super::*;
use game::Config;
use tokio::process::Command;
const LIMIT: u64 = 5_000_000_000;
const SAVE: u64 = 128_000_000;
fn unsupported() -> Error {
    unavailable("Для аккаунта не подключён отдельный раздел с жёсткой квотой 5 ГБ")
}
fn full() -> Error {
    bad("Недостаточно места в 5 ГБ аккаунта с учётом резерва для сохранения")
}
fn root(owner: i64) -> Result<String> {
    let base = env::var("HOSTED_STORAGE").map_err(|_| unsupported())?;
    if !base.starts_with('/') || base.contains([',', ':', ' ']) || owner <= 0 {
        return Err(unsupported());
    }
    Ok(format!("{base}/{owner}"))
}
async fn df(path: &str) -> Result<(String, u64, u64, u64, String)> {
    let output = tokio::time::timeout(
        Duration::from_secs(4),
        Command::new("df")
            .args(["-B1", "--output=fstype,size,used,avail,target", "--", path])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| unsupported())?
    .map_err(|_| unsupported())?;
    let raw = String::from_utf8_lossy(&output.stdout);
    let values: Vec<_> = raw
        .lines()
        .last()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let [kind, size, used, free, target] = values.as_slice() else {
        return Err(unsupported());
    };
    if !output.status.success() {
        return Err(unsupported());
    }
    let number = |s: &str| s.parse::<u64>().map_err(|_| unsupported());
    Ok((
        kind.to_string(),
        number(size)?,
        number(used)?,
        number(free)?,
        target.to_string(),
    ))
}
pub async fn physical() -> Result<u64> {
    df("data")
        .await
        .map(|r| r.3)
        .map_err(|_| unavailable("Нет данных о диске узла"))
}
pub async fn usage(owner: i64) -> Result<(u64, u64)> {
    let path = root(owner)?;
    if !quota::allocator("status", owner).await? {
        return Ok((0, LIMIT));
    }
    let (kind, size, used, free, target) = df(&path).await?;
    if !matches!(kind.as_str(), "ext4" | "nfs4")
        || target != path
        || size == 0
        || size > LIMIT
        || used > size
        || free > size - used
    {
        return Err(unsupported());
    }
    Ok((used, free))
}
pub async fn report(a: &App, owner: i64) -> Result<V> {
    let legacy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM servers WHERE owner=? AND storage IS NULL)",
    )
    .bind(owner)
    .fetch_one(&a.db)
    .await?;
    if legacy {
        return Ok(
            json!({"error":"Старые тома требуют экспорта и импорта в раздел 5 ГБ. Рост заблокирован"}),
        );
    }
    Ok(match quota::usage(a, owner).await {
        Ok((used, free)) => {
            json!({"used":used,"limit":LIMIT,"free":free,"warning":free<500_000_000})
        }
        Err(e) => json!({"error":e.1}),
    })
}
pub async fn ready(a: &App, owner: i64) -> Result<()> {
    let v = report(a, owner).await?;
    if let Some(msg) = v["error"].as_str() {
        return Err(bad(msg));
    }
    if v["free"].as_u64().unwrap_or_default() < SAVE {
        return Err(full());
    }
    Ok(())
}
fn path(id: i64, c: &Config) -> Result<String> {
    location(id, c.owner, c.storage.as_deref())
}
fn location(id: i64, owner: i64, token: Option<&str>) -> Result<String> {
    let token = token
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(unsupported)?;
    Ok(format!("{}/{id}-{token}", root(owner)?))
}
pub async fn checked(id: i64, c: &Config) -> Result<String> {
    let p = path(id, c)?;
    if usage(c.owner).await?.1 < SAVE {
        return Err(full());
    }
    for d in ["world", "mods"] {
        if !fs::symlink_metadata(format!("{p}/{d}"))
            .await
            .is_ok_and(|f| f.is_dir())
        {
            return Err(unavailable("Не найден исходный мир на общем разделе"));
        }
    }
    Ok(p)
}
pub async fn mkdir(id: i64, c: &Config) -> Result<()> {
    let dir = path(id, c)?;
    if !quota::allocator("ensure", c.owner).await? {
        return Err(unsupported());
    }
    if usage(c.owner).await?.1 < SAVE {
        return Err(full());
    }
    fs::create_dir(&dir).await?;
    let result = async {
        fs::create_dir(format!("{dir}/world")).await?;
        fs::create_dir(format!("{dir}/mods")).await?;
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = remove(id, c).await;
    }
    result
}
pub async fn create(id: i64, c: &Config) -> Result<()> {
    mkdir(id, c).await?;
    let result = stage(id, c).await;
    if result.is_err() {
        let _ = remove(id, c).await;
    }
    result
}
pub async fn upload(id: i64, c: &Config, file: &str, body: &[u8]) -> Result<()> {
    checked(id, c).await?;
    put(
        id,
        c.owner,
        c.storage.as_deref().ok_or_else(unsupported)?,
        file,
        body,
    )
    .await
}
pub async fn put(id: i64, owner: i64, token: &str, file: &str, body: &[u8]) -> Result<()> {
    let dir = location(id, owner, Some(token))?;
    if usage(owner).await?.1 < body.len() as u64 + SAVE {
        return Err(full());
    }
    let tmp = format!("{dir}/{}", uid());
    if fs::write(&tmp, body).await.is_err()
        || fs::rename(&tmp, format!("{dir}/mods/{file}"))
            .await
            .is_err()
    {
        let _ = fs::remove_file(tmp).await;
        return Err(full());
    }
    Ok(())
}
pub async fn stage(id: i64, c: &Config) -> Result<()> {
    let p = checked(id, c).await?;
    for m in &c.mods {
        let file = format!("{p}/mods/{}", m.file);
        if fs::try_exists(&file).await? {
            continue;
        }
        let src = format!("data/cache/{}", m.file);
        if usage(c.owner).await?.1 < fs::metadata(&src).await?.len() + SAVE {
            return Err(full());
        }
        let tmp = format!("{p}/{}", uid());
        if fs::copy(src, &tmp).await.is_err() {
            let _ = fs::remove_file(tmp).await;
            return Err(full());
        }
        fs::rename(tmp, file).await?;
    }
    Ok(())
}
pub async fn prune(id: i64, c: &Config) -> Result<()> {
    let dir = format!("{}/mods", checked(id, c).await?);
    let mut files = fs::read_dir(&dir).await?;
    while let Some(file) = files.next_entry().await? {
        if !c
            .mods
            .iter()
            .any(|m| m.file == file.file_name().to_string_lossy())
        {
            fs::remove_file(file.path()).await?;
        }
    }
    Ok(())
}
pub async fn remove(id: i64, c: &Config) -> Result<()> {
    if c.storage.is_none() {
        return Ok(());
    }
    usage(c.owner).await?;
    let p = path(id, c)?;
    if fs::try_exists(&p).await? {
        fs::remove_dir_all(p).await?;
    }
    quota::allocator("release", c.owner).await?;
    Ok(())
}
