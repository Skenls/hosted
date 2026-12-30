use super::*;
const BANK: &str = "https://larpbank.185-240-121-158.sslip.io";
pub fn configured() -> bool {
    env::var("LARP_KEY").is_ok_and(|s| !s.is_empty())
}
pub fn enabled() -> bool {
    match env::var("BILLING").as_deref() {
        Ok("true") => true,
        Ok("false") => false,
        _ => configured(),
    }
}
pub fn rate(c: &game::Config) -> i64 {
    (375. * c.cpu).round() as i64 + (187.5 * c.ram).round() as i64
}
pub fn tier(c: &game::Config) -> i64 {
    if matches!(c.loader.as_str(), "Paper" | "Vanilla") {
        1000
    } else if c.loader == "Fabric"
        && c.mods.len() == 3
        && ["gvQqBUqZ", "uXXizFIs", "P7dR8mSH"].iter().all(|id| {
            c.mods
                .iter()
                .any(|m| m.source == "Modrinth" && m.key == *id)
        })
    {
        700
    } else {
        2500
    }
}
fn insufficient() -> Error {
    bad("Недостаточно средств. Пополните баланс в профиле")
}
pub async fn charge(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    owner: i64,
    cents: i64,
) -> Result<()> {
    if enabled()
        && cents > 0
        && sqlx::query("UPDATE wallets SET cents=cents-? WHERE owner=? AND cents>=?")
            .bind(cents)
            .bind(owner)
            .bind(cents)
            .execute(&mut **tx)
            .await?
            .rows_affected()
            == 0
    {
        return Err(insufficient());
    }
    Ok(())
}
pub async fn funds(a: &App, owner: i64, minimum: i64) -> Result<()> {
    if enabled()
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM wallets WHERE owner=? AND cents>=?)",
        )
        .bind(owner)
        .bind(minimum)
        .fetch_one(&a.db)
        .await?
    {
        return Err(insufficient());
    }
    Ok(())
}
// A remainder belongs to the account, so restarting a world cannot erase fractional usage.
pub async fn meter(a: &App, id: i64, active: bool) -> Result<bool> {
    if !enabled() {
        return Ok(false);
    }
    let mut tx = a.db.begin_with("BEGIN IMMEDIATE").await?;
    let (owner, s, tick, now): (i64, String, Option<i64>, i64) = sqlx::query_as(
        "SELECT owner,config,tick,unixepoch() FROM servers JOIN placement ON server=id WHERE id=?",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let mut empty = false;
    if tick.is_some() || active {
        let c: game::Config = serde_json::from_str(&s).map_err(|_| bad("Ошибка тарифа"))?;
        let elapsed = (now - tick.unwrap_or(now)).clamp(0, 30);
        let (balance, rem): (i64, i64) =
            sqlx::query_as("SELECT cents,remainder FROM wallets WHERE owner=?")
                .bind(owner)
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or_default();
        let units = rem + elapsed * rate(&c);
        let debit = (units / 3600).min(balance);
        empty = balance == debit;
        sqlx::query("UPDATE wallets SET cents=cents-?,remainder=? WHERE owner=?")
            .bind(debit)
            .bind(units % 3600)
            .bind(owner)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE placement SET tick=? WHERE server=?")
            .bind(active.then_some(now))
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(active && empty)
}
#[derive(Deserialize)]
pub struct Deposit {
    cents: i64,
}
pub async fn deposit(State(a): State<Shared>, h: HeaderMap, Json(d): Json<Deposit>) -> Result {
    let me = auth(&a, &h).await?;
    if !enabled() || !configured() {
        return Err(bad("Администратор ещё не подключил LarpBank"));
    }
    if !(1..=999999999).contains(&d.cents) {
        return Err(bad("Проверьте сумму"));
    }
    let mut tx = a.db.begin_with("BEGIN IMMEDIATE").await?;
    let existing: Option<(String, i64)> =
        sqlx::query_as("SELECT ref,cents FROM orders WHERE owner=? AND status='pending'")
            .bind(me.id)
            .fetch_optional(&mut *tx)
            .await?;
    let reference = if let Some((r, _)) = existing {
        r
    } else {
        let r = uid();
        sqlx::query("INSERT INTO orders(ref,owner,cents) VALUES(?,?,?)")
            .bind(&r)
            .bind(me.id)
            .bind(d.cents)
            .execute(&mut *tx)
            .await?;
        r
    };
    tx.commit().await?;
    check(&a, &reference).await?;
    ok()
}
fn invalid() -> Error {
    unavailable("Не удалось подтвердить заказ LarpBank")
}
fn verify(v: &V, r: &str, amount: i64, oid: Option<&str>) -> Result<String> {
    let id = v["id"].as_str().ok_or_else(invalid)?;
    if Uuid::parse_str(id).is_err()
        || oid.is_some_and(|o| o != id)
        || v["merchant_id"] != r
        || v["currency"] != "LARP"
        || v["amount"] != amount
        || v.get("period") != Some(&V::Null)
        || !v["product"].is_null()
    {
        return Err(invalid());
    }
    Ok(id.to_owned())
}
fn link(v: &V) -> Result<String> {
    let token = v["token"].as_str().ok_or_else(invalid)?;
    let url = format!("{BANK}/pay/#{token}");
    if token.len() != 32
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        || v["web_url"] != url
    {
        return Err(invalid());
    }
    Ok(url)
}
async fn apply(db: &SqlitePool, r: &str, oid: &str, v: &V) -> Result<()> {
    let status = v["status"].as_str().ok_or_else(invalid)?;
    if !matches!(status, "pending" | "expired" | "cancelled" | "paid") {
        return Err(invalid());
    }
    let receipt = if status == "paid" {
        Some(
            v["receipt"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(invalid)?,
        )
    } else {
        None
    };
    let mut tx = db.begin().await?;
    let changed=sqlx::query("UPDATE orders SET status=?,oid=?,receipt=? WHERE ref=? AND status='pending' AND (oid IS NULL OR oid=?)").bind(status).bind(oid).bind(receipt).bind(r).bind(oid).execute(&mut *tx).await.map_err(|_|invalid())?.rows_affected();
    if changed == 1 && receipt.is_some() {
        sqlx::query("INSERT INTO wallets(owner,cents) SELECT owner,cents FROM orders WHERE ref=? ON CONFLICT(owner) DO UPDATE SET cents=cents+excluded.cents").bind(r).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn check(a: &App, r: &str) -> Result<()> {
    let mut redis = a.sessions.clone();
    let key = env::var("LARP_KEY").map_err(|_| invalid())?;
    let pause = format!(
        "bank:pause:{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(key.as_bytes())
    );
    if redis.exists::<_, bool>(&pause).await? {
        return Err(invalid());
    }
    let row:Option<(i64,Option<String>)>=sqlx::query_as("UPDATE orders SET checked=unixepoch() WHERE ref=? AND status='pending' AND checked<=unixepoch()-6 RETURNING cents,oid").bind(r).fetch_optional(&a.db).await?;
    let Some((amount, oid)) = row else {
        return Ok(());
    };
    let count: i64 = redis.incr("bank:count", 1).await?;
    if count == 1 {
        let _: bool = redis.expire("bank:count", 60).await?;
    }
    if count > 85 {
        return Err(unavailable("Повторите через минуту"));
    }
    let url = format!("{BANK}/api/business/v1/orders");
    let req = if let Some(id) = &oid {
        a.http.get(format!("{url}/{id}"))
    } else {
        a.http.post(url).header("Idempotency-Key",r).json(&json!({"merchant_id":r,"currency":"LARP","amount":amount,"description":"hosteD","ttl":1800}))
    };
    let res = req
        .bearer_auth(key)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| invalid())?;
    let code = res.status().as_u16();
    if code == 429 || code == 401 {
        let _: () = redis
            .set_ex(&pause, 1, if code == 401 { 31536000 } else { 60 })
            .await?;
    }
    if !res.status().is_success() {
        if (400..500).contains(&code) && !matches!(code, 401 | 429) {
            sqlx::query("UPDATE orders SET status='failed' WHERE ref=? AND status='pending'")
                .bind(r)
                .execute(&a.db)
                .await?;
        }
        return Err(invalid());
    }
    let v: V = res.json().await.map_err(|_| invalid())?;
    let id = verify(&v, r, amount, oid.as_deref())?;
    apply(&a.db, r, &id, &v).await?;
    if v["status"] == "pending" {
        let _: () = redis.set_ex(format!("pay:{r}"), link(&v)?, 1800).await?;
    }
    Ok(())
}
pub async fn pending(a: &App, owner: i64) -> Result<V> {
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT ref,cents FROM orders WHERE owner=? AND status='pending'")
            .bind(owner)
            .fetch_optional(&a.db)
            .await?;
    if let Some((r, cents)) = row {
        let url: Option<String> = a.sessions.clone().get(format!("pay:{r}")).await?;
        return Ok(json!({"cents":cents,"url":url}));
    }
    Ok(V::Null)
}
pub async fn poll(a: Shared) {
    while enabled() && configured() {
        if let Ok(rows)=sqlx::query_scalar::<_,String>("SELECT ref FROM orders WHERE status='pending' AND checked<=unixepoch()-6 ORDER BY checked LIMIT 10").fetch_all(&a.db).await{
 for r in rows{let _=check(&a,&r).await;}
 }
        tokio::time::sleep(Duration::from_secs(8)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn paid_receipt_is_unique_and_the_order_must_match() {
        let db = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&db)
            .await
            .unwrap();
        sqlx::raw_sql("INSERT INTO users(login,password) VALUES('a','-'); INSERT INTO orders(ref,owner,cents) VALUES('one',1,2350),('two',1,4200);").execute(&db).await.unwrap();
        let id = Uuid::new_v4().to_string();
        let mut v = json!({"status":"paid","receipt":923,"currency":"LARP","period":null,"amount":2350,"merchant_id":"one","id":id});
        assert!(verify(&v, "one", 2350, Some(&id)).is_ok());
        assert!(verify(&v, "one", 2351, None).is_err());
        assert!(verify(&v, "two", 2350, None).is_err());
        assert!(verify(&v, "one", 2350, Some("other")).is_err());
        assert!(apply(&db, "one", &id, &v).await.is_ok());
        assert!(apply(&db, "one", &id, &v).await.is_ok());
        assert!(apply(&db, "two", &uid(), &v).await.is_err());
        v["receipt"] = V::Null;
        assert!(apply(&db, "two", &uid(), &v).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT cents FROM wallets")
                .fetch_one(&db)
                .await
                .unwrap(),
            2350
        );
    }
    #[test]
    fn bank_links_cannot_change_origin() {
        let token = uid();
        let mut v = json!({"token":token,"web_url":format!("{BANK}/pay/#{token}")});
        assert!(link(&v).is_ok());
        v["web_url"] = json!("https://example.com");
        assert!(link(&v).is_err());
    }
}
