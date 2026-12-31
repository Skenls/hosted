use super::*;
use sha2::{Digest, Sha256, Sha512};
pub const LIMIT: usize = 64 * 1024 * 1024;
const MR: &str = "https://api.modrinth.com/v2";
const CF: &str = "https://api.curseforge.com/v1";
pub fn has_key() -> bool {
    env::var("CURSEFORGE_API_KEY").is_ok_and(|s| !s.is_empty())
}
fn curse(a: &App, path: &str) -> Result<reqwest::RequestBuilder> {
    if !has_key() {
        return Err(bad("Администратору нужно подключить ключ CurseForge"));
    }
    Ok(a.http
        .get(format!("{CF}/mods{path}"))
        .header("x-api-key", env::var("CURSEFORGE_API_KEY").unwrap()))
}
async fn fetch(r: reqwest::RequestBuilder) -> Result<V> {
    let res = r.send().await?;
    if !res.status().is_success() {
        return Err(bad(&format!(
            "Каталог вернул ошибку {}",
            res.status().as_u16()
        )));
    }
    Ok(res.json().await?)
}
#[derive(Deserialize)]
pub struct Search {
    source: String,
    q: String,
    loader: String,
    version: String,
}
fn loader_id(loader: &str) -> Result<&'static str> {
    match loader {
        "Fabric" => Ok("4"),
        "Forge" => Ok("1"),
        "NeoForge" => Ok("6"),
        _ => Err(bad("Выберите загрузчик модов")),
    }
}
pub async fn search(State(a): State<Shared>, h: HeaderMap, Query(s): Query<Search>) -> Result {
    auth(&a, &h).await?;
    let loader = loader_id(&s.loader)?;
    let mut out = vec![];
    match s.source.as_str() {
        "Modrinth" => {
            let facets = json!([
                ["project_type:mod"],
                ["server_side!=unsupported"],
                [format!("categories:{}", s.loader.to_lowercase())],
                [format!("versions:{}", s.version)]
            ])
            .to_string();
            let data = fetch(a.http.get(format!("{MR}/search")).query(&[
                ("query", s.q),
                ("facets", facets),
                ("limit", "20".into()),
            ]))
            .await?;
            for m in data["hits"].as_array().into_iter().flatten() {
                out.push(json!({"key":m["project_id"],"title":m["title"],"desc":m["description"],"source":s.source}))
            }
        }
        "CurseForge" => {
            let data = fetch(curse(&a, "/search")?.query(&[
                ("gameId", "432"),
                ("classId", "6"),
                ("searchFilter", &s.q),
                ("gameVersion", &s.version),
                ("modLoaderType", loader),
                ("pageSize", "20"),
            ]))
            .await?;
            for m in data["data"].as_array().into_iter().flatten() {
                if m["allowModDistribution"] != false {
                    out.push(json!({"key":m["id"].to_string(),"title":m["name"],"desc":m["summary"],"source":s.source}))
                }
            }
        }
        _ => return Err(denied()),
    }
    Ok(Json(json!(out)))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Mod {
    pub source: String,
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub file: String,
}
pub fn filename(data: &[u8]) -> Result<String> {
    if data.len() > LIMIT || !data.starts_with(b"PK\x03\x04") {
        return Err(bad("Нужен JAR до 64 МБ"));
    }
    Ok(format!("{:x}.jar", Sha256::digest(data)))
}
async fn store(data: &[u8]) -> Result<String> {
    let file = filename(data)?;
    fs::create_dir_all("data/cache").await?;
    let temp = format!("data/cache/{}", uid());
    fs::write(&temp, data).await?;
    fs::rename(&temp, format!("data/cache/{file}")).await?;
    Ok(file)
}
pub async fn install(a: &App, m: &mut Mod, version: &str, loader: &str) -> Result<()> {
    if m.key.is_empty()
        || m.key.len() > 48
        || !m
            .key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(denied());
    }
    let missing = || {
        bad(&format!(
            "Нет доступного JAR для {} ({loader} {version})",
            m.title
        ))
    };
    let (url, hash) = match m.source.as_str() {
        "Modrinth" => {
            let project = fetch(a.http.get(format!("{MR}/project/{}", m.key))).await?;
            if project["project_type"] != "mod" || project["server_side"] == "unsupported" {
                return Err(bad("Этот проект не подходит для сервера"));
            }
            let data = fetch(
                a.http
                    .get(format!("{MR}/project/{}/version", m.key))
                    .query(&[
                        ("loaders", json!([loader.to_lowercase()]).to_string()),
                        ("game_versions", json!([version]).to_string()),
                    ]),
            )
            .await?;
            let file = data
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|v| v["files"].as_array().into_iter().flatten())
                .find(|f| {
                    f["primary"] == true
                        && f["filename"].as_str().is_some_and(|s| s.ends_with(".jar"))
                })
                .ok_or_else(missing)?;
            let url = file["url"].as_str().ok_or_else(missing)?;
            (
                url.to_owned(),
                Some(
                    file["hashes"]["sha512"]
                        .as_str()
                        .ok_or_else(missing)?
                        .to_owned(),
                ),
            )
        }
        "CurseForge" => {
            if !m.key.bytes().all(|b| b.is_ascii_digit()) {
                return Err(denied());
            }
            let project = fetch(curse(a, &format!("/{}", m.key))?).await?;
            let p = &project["data"];
            if p["gameId"] != 432 || p["classId"] != 6 || p["allowModDistribution"] == false {
                return Err(denied());
            }
            let data = fetch(curse(a, &format!("/{}/files", m.key))?.query(&[
                ("gameVersion", version),
                ("modLoaderType", loader_id(loader)?),
            ]))
            .await?;
            let url = data["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| {
                    v["isAvailable"] != false
                        && v["fileName"].as_str().is_some_and(|s| s.ends_with(".jar"))
                })
                .find_map(|f| f["downloadUrl"].as_str())
                .ok_or_else(missing)?;
            (url.to_owned(), None)
        }
        _ => return Err(denied()),
    };
    let mut res = download(a, url, hash.is_some()).await?;
    let mut data = vec![];
    while let Some(chunk) = res.chunk().await? {
        if data.len() + chunk.len() > LIMIT {
            return Err(bad("Мод больше 64 МБ"));
        }
        data.extend_from_slice(&chunk)
    }
    if hash.is_some_and(|s| s != format!("{:x}", Sha512::digest(&data))) {
        return Err(bad("Контрольная сумма мода не совпала"));
    }
    m.file = store(&data).await?;
    Ok(())
}
// Follow CDN redirects only for file requests, never for requests carrying an API key.
async fn download(a: &App, mut url: String, modrinth: bool) -> Result<reqwest::Response> {
    for _ in 0..4 {
        let allowed = if modrinth {
            url.starts_with("https://cdn.modrinth.com/")
        } else {
            [
                "https://edge.forgecdn.net/",
                "https://mediafilez.forgecdn.net/",
                "https://media.forgecdn.net/",
            ]
            .iter()
            .any(|prefix| url.starts_with(prefix))
        };
        if !allowed {
            return Err(denied());
        }
        let res = a
            .http
            .get(&url)
            .timeout(Duration::from_secs(900))
            .send()
            .await?
            .error_for_status()?;
        if res.status().is_success() {
            return Ok(res);
        }
        url = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(denied)?
            .to_owned();
    }
    Err(bad("Слишком много перенаправлений в каталоге"))
}

#[derive(Deserialize)]
pub struct Upload {
    title: String,
}
pub async fn upload(
    State(a): State<Shared>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Query(q): Query<Upload>,
    body: Bytes,
) -> Result {
    let _g = a.lock.lock().await;
    if !auth(&a, &h).await?.admin {
        return Err(denied());
    }
    let (owner, mut config) = game::read(&a, id).await?;
    storage::ready(&a, owner).await?;
    game::ensure_off(&a, id).await?;
    if matches!(config.loader.as_str(), "Paper" | "Vanilla")
        || !q.title.ends_with(".jar")
        || q.title.len() > 180
        || config.mods.len() >= 64
    {
        return Err(bad("Проверьте тип ядра, имя и количество модов"));
    }
    let file = filename(&body)?;
    if config.mods.iter().any(|m| m.file == file) {
        return Err(bad("Этот файл уже добавлен"));
    }
    quota::upload(&a, id, &config, &file, &body).await?;
    config.mods.push(Mod {
        source: "JAR".into(),
        key: uid(),
        title: q.title,
        file,
    });
    game::update(&a, id, &config).await?;
    ok()
}

async fn versions(a: &App, id: &str) -> Result<std::collections::HashSet<String>> {
    let data = fetch(
        a.http
            .get(format!("{MR}/project/{id}/version"))
            .query(&[("loaders", r#"["fabric"]"#)]),
    )
    .await?;
    Ok(data
        .as_array()
        .ok_or_else(denied)?
        .iter()
        .filter(|v| {
            v["loaders"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x == "fabric"))
                && v["files"].as_array().is_some_and(|files| {
                    files.iter().any(|f| {
                        f["primary"] == true
                            && f["filename"].as_str().is_some_and(|s| s.ends_with(".jar"))
                    })
                })
        })
        .flat_map(|v| v["game_versions"].as_array().into_iter().flatten())
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect())
}
pub async fn refresh(a: Shared) {
    loop {
        let (manifest, api, lithium, ferrite) = tokio::join!(
            fetch(
                a.http
                    .get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
            ),
            versions(&a, "P7dR8mSH"),
            versions(&a, "gvQqBUqZ"),
            versions(&a, "uXXizFIs")
        );
        let mut wait = 300;
        if let (Ok(m), Ok(x), Ok(y), Ok(z)) = (manifest, api, lithium, ferrite) {
            let releases: Vec<_> = m["versions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| v["type"] == "release")
                .filter_map(|v| v["id"].as_str())
                .collect();
            if !releases.is_empty() {
                let recommended: Vec<_> = releases
                    .iter()
                    .copied()
                    .filter(|v| x.contains(*v) && y.contains(*v) && z.contains(*v))
                    .collect();
                let value = json!({"releases":releases,"recommended":recommended});
                *a.versions.lock().await = value.clone();
                let _ = fs::write("data/releases.json", value.to_string()).await;
                wait = 21600;
            }
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}
