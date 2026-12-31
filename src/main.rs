use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use redis::{AsyncCommands, aio::ConnectionManager};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use sqlx::{Row, SqlitePool, sqlite::SqliteConnectOptions};
use std::{collections::HashMap, env, sync::Arc, time::Duration};
use tokio::{fs, sync::Mutex};
use tower_http::services::ServeDir;
use uuid::Uuid;
mod billing;
mod catalog;
mod cluster;
mod game;
mod migration;
mod ports;
mod quota;
mod storage;
mod transfer;

struct App {
    db: SqlitePool,
    sessions: ConnectionManager,
    http: reqwest::Client,
    lock: Mutex<()>,
    versions: Mutex<V>,
    listeners: transfer::Listeners,
    caps: Mutex<HashMap<i64, cluster::Capacity>>,
    metrics: Mutex<HashMap<i64, V>>,
}
type Shared = Arc<App>;
struct Error(StatusCode, String);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        if e.as_database_error()
            .is_some_and(|x| x.is_unique_violation())
        {
            bad("Это имя уже занято")
        } else if matches!(e, sqlx::Error::RowNotFound) {
            Error(StatusCode::NOT_FOUND, "Запись не найдена".into())
        } else {
            eprintln!("SQLite: {e}");
            unavailable("Ошибка базы данных")
        }
    }
}
impl From<redis::RedisError> for Error {
    fn from(_: redis::RedisError) -> Self {
        unavailable("Хранилище сессий недоступно")
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        eprintln!("IO: {e}");
        unavailable("Не удалось записать файлы сервера")
    }
}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        eprintln!("HTTP: {}", e.without_url());
        unavailable("Источник модов не ответил. Повторите позже")
    }
}
type Result<T = Json<V>> = std::result::Result<T, Error>;
fn bad(s: &str) -> Error {
    Error(StatusCode::BAD_REQUEST, s.into())
}
fn unavailable(s: &str) -> Error {
    Error(StatusCode::SERVICE_UNAVAILABLE, s.into())
}
fn denied() -> Error {
    Error(StatusCode::FORBIDDEN, "Нет доступа".into())
}
fn unauthorized() -> Error {
    Error(StatusCode::UNAUTHORIZED, "Войдите в аккаунт".into())
}
fn ok() -> Result {
    Ok(Json(json!({"ok":true})))
}
fn uid() -> String {
    Uuid::new_v4().simple().to_string()
}
fn token(h: &HeaderMap) -> String {
    let sid = h
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(';')
        .find_map(|s| s.trim().strip_prefix("hosted="))
        .unwrap_or_default();
    format!("hosted:s:{sid}")
}
struct User {
    id: i64,
    admin: bool,
}
impl User {
    fn access(&self, id: i64) -> Result<()> {
        if self.admin || self.id == id {
            Ok(())
        } else {
            Err(denied())
        }
    }
}
async fn auth(a: &App, h: &HeaderMap) -> Result<User> {
    let session: Option<String> = a.sessions.clone().get(token(h)).await?;
    let row = sqlx::query("SELECT id,admin FROM users WHERE id||':'||epoch=? AND blocked=0")
        .bind(session.ok_or_else(unauthorized)?)
        .fetch_optional(&a.db)
        .await?
        .ok_or_else(unauthorized)?;
    Ok(User {
        id: row.get(0),
        admin: row.get(1),
    })
}
#[derive(Deserialize)]
struct Credentials {
    login: String,
    password: String,
}
async fn hash(c: &Credentials) -> Result<String> {
    if !(3..=32).contains(&c.login.len())
        || !c
            .login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || !(10..=128).contains(&c.password.len())
    {
        return Err(bad(
            "Логин от 3 до 32 латинских букв, цифр, точек, дефисов или _. Пароль от 10 до 128 байт",
        ));
    }
    let password = c.password.clone();
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes()).unwrap();
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .unwrap()
            .to_string()
    })
    .await
    .map_err(|_| bad("Не удалось сохранить пароль"))
}
async fn login(
    State(a): State<Shared>,
    Path(mode): Path<String>,
    h: HeaderMap,
    Json(c): Json<Credentials>,
) -> Result<Response> {
    let mut redis = a.sessions.clone();
    if mode == "logout" {
        let _: usize = redis.del(token(&h)).await?;
        return Ok((
            [(
                "set-cookie",
                "hosted=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict",
            )],
            ok()?,
        )
            .into_response());
    }
    if c.login.len() > 32 || c.password.len() > 128 {
        return Err(bad("Слишком длинные данные"));
    }
    static LOGINS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _slot = LOGINS.try_acquire().map_err(|_| {
        Error(
            StatusCode::TOO_MANY_REQUESTS,
            "Повторите вход через несколько секунд".into(),
        )
    })?;
    if mode == "register" {
        let cnt: i64 = redis.incr("hosted:register", 1).await?;
        if cnt == 1 {
            let _: bool = redis.expire("hosted:register", 60).await?;
        }
        if cnt > 30 {
            return Err(bad("Повторите через минуту"));
        }
        let pass = hash(&c).await?;
        if sqlx::query(
            "INSERT INTO users(login,password) SELECT ?,? WHERE EXISTS(SELECT 1 FROM users)",
        )
        .bind(&c.login)
        .bind(pass)
        .execute(&a.db)
        .await?
        .rows_affected()
            == 0
        {
            return Err(denied());
        }
    } else if mode == "setup" {
        if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM users)")
            .fetch_one(&a.db)
            .await?
        {
            return Err(denied());
        }
        let pass = hash(&c).await?;
        if sqlx::query("INSERT INTO users(login,password,admin) SELECT ?,?,1 WHERE NOT EXISTS(SELECT 1 FROM users)").bind(&c.login).bind(pass).execute(&a.db).await?.rows_affected()==0{return Err(denied())}
    } else if mode != "login" {
        return Err(denied());
    }
    let key = format!("hosted:l:{}", c.login.to_ascii_lowercase());
    let tries: u32 = redis.incr(&key, 1).await?;
    if tries == 1 {
        let _: bool = redis.expire(&key, 60).await?;
    }
    if tries > 8 {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "Повторите вход через минуту".into(),
        ));
    }
    let fail = || bad("Проверьте логин и пароль или свяжитесь с администратором");
    let (id, epoch, pass): (i64, i64, String) =
        sqlx::query_as("SELECT id,epoch,password FROM users WHERE login=? AND blocked=0")
            .bind(c.login)
            .fetch_optional(&a.db)
            .await?
            .ok_or_else(fail)?;
    if !tokio::task::spawn_blocking(move || {
        PasswordHash::new(&pass).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(c.password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
    {
        return Err(fail());
    }
    let sid = uid();
    let _: () = redis
        .set_ex(format!("hosted:s:{sid}"), format!("{id}:{epoch}"), 86400)
        .await?;
    let _: usize = redis.del(key).await?;
    let secure = if env::var("SECURE_COOKIE").as_deref() == Ok("true") {
        "; Secure"
    } else {
        ""
    };
    Ok((
        [(
            "set-cookie",
            format!("hosted={sid}; Path=/; HttpOnly; SameSite=Strict; Max-Age=86400{secure}"),
        )],
        ok()?,
    )
        .into_response())
}
#[derive(Deserialize)]
struct EditUser {
    id: Option<i64>,
    login: String,
    password: String,
    admin: bool,
    blocked: bool,
}
async fn users(State(a): State<Shared>, h: HeaderMap, Json(e): Json<EditUser>) -> Result {
    let _g = a.lock.lock().await;
    let me = auth(&a, &h).await?;
    if !me.admin || Some(me.id) == e.id {
        return Err(denied());
    }
    let pass = if e.id.is_some() && e.password.is_empty() {
        None
    } else {
        Some(
            hash(&Credentials {
                login: e.login.clone(),
                password: e.password,
            })
            .await?,
        )
    };
    if let Some(id) = e.id {
        sqlx::query("UPDATE users SET password=coalesce(?,password),admin=?,blocked=?,epoch=epoch+1 WHERE id=?").bind(pass).bind(e.admin).bind(e.blocked).bind(id).execute(&a.db).await?;
    } else {
        sqlx::query("INSERT INTO users(login,password,admin,blocked) VALUES(?,?,?,?)")
            .bind(e.login)
            .bind(pass)
            .bind(e.admin)
            .bind(e.blocked)
            .execute(&a.db)
            .await?;
    }
    ok()
}
#[derive(Deserialize)]
struct Workspace {
    owner: Option<i64>,
}
async fn workspace(State(a): State<Shared>, h: HeaderMap, Query(q): Query<Workspace>) -> Result {
    let me = match auth(&a, &h).await {
        Err(Error(StatusCode::UNAUTHORIZED, _)) => {
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
                .fetch_one(&a.db)
                .await?;
            return Ok(Json(json!({"setup":count==0})));
        }
        x => x?,
    };
    let owner = q.owner.unwrap_or(me.id);
    me.access(owner)?;
    let rows=sqlx::query("SELECT id,login,admin,blocked,layout,(SELECT count(*) FROM servers WHERE owner=users.id),coalesce((SELECT cents FROM wallets WHERE owner=users.id),0) FROM users WHERE id=? OR ? ORDER BY id").bind(me.id).bind(me.admin).fetch_all(&a.db).await?;
    let layout = rows
        .iter()
        .find(|r| r.get::<i64, _>(0) == owner)
        .ok_or_else(denied)?
        .get::<String, _>(4);
    let users:Vec<_>=rows.iter().map(|r|json!({"id":r.get::<i64,_>(0),"login":r.get::<String,_>(1),"admin":r.get::<bool,_>(2),"blocked":r.get::<bool,_>(3),"count":r.get::<i64,_>(5),"balance":r.get::<i64,_>(6)})).collect();
    let servers: Vec<(i64,String,Option<i64>,i64,String,i64)> =
 sqlx::query_as("SELECT s.id,config,node,tier,coalesce(url,''),port FROM servers s JOIN placement ON server=s.id LEFT JOIN nodes n ON node=n.id WHERE owner=? ORDER BY s.id")
            .bind(owner)
            .fetch_all(&a.db)
            .await?;
    let nodes = cluster::list(&a, me.admin).await?;
    let pending = billing::pending(&a, me.id).await?;
    let versions = a.versions.lock().await.clone();
    let fleet = if me.admin {
        cluster::fleet(&a).await?
    } else {
        Vec::new()
    };
    let disk = storage::report(&a, owner).await?;
    let metrics = a.metrics.lock().await;
    let items: Vec<_> = servers
        .into_iter()
        .map(|(id, s, node, tier, url, port)| {
            let mut v: V = serde_json::from_str(&s).unwrap();
            v["id"] = json!(id);
            if v["settings"]["ONLINE_MODE"].is_null() {
                v["settings"]["ONLINE_MODE"] = json!(true);
            }
            v["node"] = json!(node);
            v["tier"] = json!(tier);
            if !url.is_empty() {
                let host = reqwest::Url::parse(&url).unwrap();
                v["direct"] = json!(host.host_str());
            }
            v["port"] = json!(port);
            v["stats"] = metrics.get(&id).cloned().unwrap_or(json!({"state":"off"}));
            v
        })
        .collect();
    Ok(Json(
        json!({"disk":disk,"fleet":fleet,"nodes":nodes,"versions":versions,"billing":billing::enabled(),"bank":billing::configured(),"pending":pending,"me":me.id,"owner":owner,"users":users,"layout":serde_json::from_str::<V>(&layout).unwrap(),"servers":items,"curse":catalog::has_key()}),
    ))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    x: f64,
    y: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    #[serde(skip_serializing_if = "Option::is_none")]
    widgets: Option<Vec<String>>,
    #[serde(default)]
    positions: HashMap<String, Position>,
}
async fn layout(
    State(a): State<Shared>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(v): Json<Layout>,
) -> Result {
    auth(&a, &h).await?.access(id)?;
    let s = json!(v).to_string();
    let mut keys = std::collections::HashSet::new();
    if s.len() > 32000
        || v.widgets.iter().flatten().any(|key| {
            !matches!(
                key.as_str(),
                "cpu" | "ram" | "players" | "clock" | "running"
            ) || !keys.insert(key)
        })
        || v.positions
            .values()
            .any(|p| p.x.abs() > 100000. || p.y.abs() > 100000.)
    {
        return Err(bad("Некорректная раскладка"));
    }
    sqlx::query("UPDATE users SET layout=? WHERE id=?")
        .bind(s)
        .bind(id)
        .execute(&a.db)
        .await?;
    ok()
}

async fn admin_upload(
    State(a): State<Shared>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<Response> {
    if !auth(&a, req.headers()).await?.admin {
        return Err(denied());
    }
    Ok(next.run(req).await)
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all("data").await?;
    if env::var_os("WORKER_KEY").is_some() || env::var("HOSTED_ROLE").as_deref() == Ok("worker") {
        let key = env::var("WORKER_KEY")?;
        let addr = env::var("BIND").unwrap_or("127.0.0.1:8081".into());
        axum::serve(
            tokio::net::TcpListener::bind(addr).await?,
            cluster::worker(key),
        )
        .await?;
        return Ok(());
    }
    let db = SqlitePool::connect_with(
        SqliteConnectOptions::new()
            .filename("data/hosted.db")
            .create_if_missing(true)
            .foreign_keys(true),
    )
    .await?;
    ports::init(&db).await?;
    let sessions =
        redis::Client::open(env::var("REDIS_URL").unwrap_or("redis://127.0.0.1:6381".into()))?
            .get_connection_manager()
            .await?;
    let http = reqwest::Client::builder()
        .user_agent("hosteD/0.1 (Minecraft server manager)")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .build()?;
    let a = Arc::new(App {
        db,
        sessions,
        http,
        lock: Mutex::new(()),
        metrics: Mutex::default(),
        caps: Mutex::default(),
        listeners: Mutex::default(),
        versions: Mutex::new(
            fs::read("data/releases.json")
                .await
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_else(|| {
                    serde_json::from_str(include_str!("../web/releases.json")).unwrap()
                }),
        ),
    });
    tokio::spawn(catalog::refresh(a.clone()));
    tokio::spawn(billing::poll(a.clone()));
    let _ = cluster::refresh(&a).await;
    game::poll(&a).await;
    tokio::spawn(migration::poll(a.clone()));
    let watcher = a.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            tokio::join!(game::poll(&watcher), cluster::refresh(&watcher))
                .1
                .ok();
        }
    });
    let app = Router::new()
        .fallback_service(ServeDir::new("web/dist"))
        .route("/api/workspace", get(workspace))
        .route("/api/auth/{mode}", post(login))
        .route("/api/users", post(users))
        .route("/api/migrate",post(migration::enqueue))
        .route("/api/nodes", post(cluster::manage))
        .route("/api/deposit", post(billing::deposit))
        .route("/api/layout/{id}", post(layout))
        .route("/api/search", get(catalog::search))
        .route(
            "/api/upload/{id}",
            post(catalog::upload).layer(DefaultBodyLimit::max(catalog::LIMIT))
                .layer(axum::middleware::from_fn_with_state(a.clone(),admin_upload)),
        )
        .route("/api/servers", post(game::save))
        .route("/api/servers/{id}/{action}", post(game::control))
        .layer(axum::middleware::from_fn(
            |req: axum::extract::Request, next: axum::middleware::Next| async move {
                if !matches!(req.method().as_str(),"GET"|"HEAD") && !req.headers().get("x-hosted").is_some_and(|h| h == "1")
                {
                    return denied().into_response();
                }
                let asset = req.uri().path().starts_with("/assets/");
                let mut r = next.run(req).await;
                let cache = if asset && r.status().is_success() {
                    "public, max-age=31536000, immutable"
                } else {
                    "no-store"
                };
                let headers=r.headers_mut();
                headers.insert("cache-control", cache.parse().unwrap());
                headers.insert("x-content-type-options","nosniff".parse().unwrap());
                headers.insert("referrer-policy","no-referrer".parse().unwrap());
                headers.insert("content-security-policy","default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'".parse().unwrap());
                r
            },
        ))
        .with_state(a);
    let addr = env::var("BIND").unwrap_or("127.0.0.1:8080".into());
    let socket = tokio::net::TcpListener::bind(&addr).await?;
    println!("hosteD http://{addr}");
    axum::serve(socket, app).await?;
    Ok(())
}
