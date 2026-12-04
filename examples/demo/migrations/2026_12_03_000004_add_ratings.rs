use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.string("rating").default("0");
        })
        .await?;
    tx.query("update posts set rating = '4' where status = 'published'")
        .statement()
        .await?;
    Ok(())
}
