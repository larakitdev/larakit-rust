use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("topics", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("post_topic", |table| {
            table.foreign_id("post_id");
            table.foreign_id("topic_id");
            table.unique(["post_id", "topic_id"]);
        })
        .await?;
    for name in ["Databases", "Design", "Releases"] {
        tx.query(laravel::db::sqlx::AssertSqlSafe(format!(
            "insert into topics (name) values ('{name}')"
        )))
        .statement()
        .await?;
    }
    Ok(())
}
