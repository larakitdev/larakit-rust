use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("insert into users (name) values ('Ada')").statement().await?;
    // SQLite compares times as text, so they must look like the ones Laravel writes.
    let format = match tx.driver() {
        laravel::db::Driver::Sqlite => "%Y-%m-%dT%H:%M:%S.%6f+00:00",
        _ => "%Y-%m-%d %H:%M:%S",
    };
    let now = laravel::now().strftime(format).to_string();
    for i in 1..=30 {
        let status = if i % 2 == 1 { "draft" } else { "published" };
        let sql = format!(
            "insert into posts (user_id, title, status, note, created_at, updated_at) \
             values (1, 'Post {i:02}', '{status}', '', '{now}', '{now}')"
        );
        tx.query(laravel::db::sqlx::AssertSqlSafe(sql)).statement().await?;
    }
    Ok(())
}
