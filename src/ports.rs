use super::*;
use sqlx::Connection;

pub async fn init(db: &SqlitePool) -> std::result::Result<(), sqlx::Error> {
    // Detach so no connection with foreign keys disabled can return to the pool.
    let mut conn = db.acquire().await?.detach();
    sqlx::query("PRAGMA foreign_keys=OFF")
        .execute(&mut conn)
        .await?;
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(&mut *tx)
        .await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('servers') WHERE name='port')",
    )
    .fetch_one(&mut *tx)
    .await?
    {
        sqlx::raw_sql("
        CREATE TABLE servers_new(id INTEGER PRIMARY KEY AUTOINCREMENT,owner INTEGER NOT NULL REFERENCES users(id),config TEXT NOT NULL,port INTEGER NOT NULL UNIQUE CHECK(port BETWEEN 1024 AND 65535),storage TEXT);
        INSERT INTO servers_new(id,owner,config,port) SELECT id,owner,config,25564+id FROM servers;
        UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='servers'),0)) WHERE name='servers_new';
        DROP TABLE servers;
        ALTER TABLE servers_new RENAME TO servers;").execute(&mut *tx).await?;
    }
    if sqlx::query("PRAGMA foreign_key_check")
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        return Err(sqlx::Error::Protocol(
            "Несогласованные ссылки. Миграция отменена".into(),
        ));
    }
    tx.commit().await
}
fn range(s: &str) -> Result<std::ops::RangeInclusive<u16>> {
    let invalid = || bad("GAME_PORT_RANGE должен быть диапазоном от 1024 до 65535");
    let (a, b) = s.split_once('-').ok_or_else(invalid)?;
    let lo = a.parse().map_err(|_| invalid())?;
    let hi = b.parse().map_err(|_| invalid())?;
    if lo < 1024 || hi < lo {
        return Err(invalid());
    }
    Ok(lo..=hi)
}
pub fn free(p: u16) -> bool {
    ["127.0.0.1", "0.0.0.0"]
        .iter()
        .all(|ip| std::net::TcpListener::bind((*ip, p)).is_ok())
}
pub async fn allocate(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<u16> {
    let used = sqlx::query_scalar::<_, i64>("SELECT port FROM servers")
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    for p in range(&env::var("GAME_PORT_RANGE").unwrap_or("25565-25999".into()))? {
        if used.contains(&(p as i64))
            || matches!(p, 2375 | 2376 | 6379 | 6381 | 8080 | 8081 | 25575)
        {
            continue;
        }
        if free(p) {
            return Ok(p);
        }
    }
    Err(bad("Нет свободных игровых портов в заданном диапазоне"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn old_db() {
        let path = env::temp_dir().join(format!("{}.db", uid()));
        let db = SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        sqlx::raw_sql("CREATE TABLE servers(id INTEGER PRIMARY KEY AUTOINCREMENT CHECK(id<=39000),owner INTEGER,config TEXT); INSERT INTO servers VALUES(15,1,'world'),(39000,1,'gone');DELETE FROM servers WHERE id=39000;").execute(&db).await.unwrap();
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&db)
            .await
            .unwrap_or_else(|_| panic!("schema"));
        sqlx::query("INSERT INTO users(login,password) VALUES('u','x')")
            .execute(&db)
            .await
            .unwrap();
        init(&db).await.unwrap();
        init(&db).await.unwrap();
        let row: (String, i64, i64) = sqlx::query_as(
            "SELECT config,port,node FROM servers JOIN placement ON server=id WHERE id=15",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(row, ("world".into(), 25579, 0));
        assert_eq!(
            sqlx::query("INSERT INTO servers(owner,config,port) VALUES(1,'x',25565)")
                .execute(&db)
                .await
                .unwrap()
                .last_insert_rowid(),
            39001
        );
        db.close().await;
        fs::remove_file(path).await.unwrap();
    }
}
