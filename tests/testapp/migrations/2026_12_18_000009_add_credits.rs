use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.json("credits").default("[]");
        })
        .await?;
    tx.query(
        "update posts set credits = '[{\"user_id\": 2, \"topic_id\": 1, \"role\": \"editor\"}]' where id = 2",
    )
    .statement()
    .await?;
    Ok(())
}
