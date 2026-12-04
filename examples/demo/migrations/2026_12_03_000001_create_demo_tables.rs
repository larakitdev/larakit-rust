use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.foreign_id("user_id");
            table.string("title");
            table.string("status");
            table.text("note");
            table.timestamps();
        })
        .await
}
