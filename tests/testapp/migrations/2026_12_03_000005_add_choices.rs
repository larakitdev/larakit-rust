use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.string("category").default("");
            table.json("tags").nullable();
        })
        .await?;
    for i in 1..=60 {
        tx.query(laravel::db::AssertSqlSafe(format!(
            "insert into users (name) values ('Işıl {i:02}')"
        )))
        .statement()
        .await?;
    }
    Ok(())
}
