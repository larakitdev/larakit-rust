use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.boolean("featured").default(false);
            table.big_integer("priority").default(0);
            table.string("visibility").default("everyone");
            table.string("layout").default("narrow");
            table.date("publish_on").nullable();
            table.timestamp("remind_at").nullable();
            table.string("code").default("");
            table.string("internal").default("kept");
        })
        .await
}
