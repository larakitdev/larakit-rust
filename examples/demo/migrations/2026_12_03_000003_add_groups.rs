use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.string("group").default("news");
        })
        .await?;
    tx.query("insert into users (name) values ('Linus')").statement().await?;
    tx.query("update posts set user_id = (select id from users where name = 'Linus') where title = 'Post 30'")
        .statement()
        .await?;
    set_group(tx).await
}

async fn set_group(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // "group" is a reserved word, and databases quote names differently.
    let name = match tx.driver() {
        laravel::db::Driver::MySql => "`group`",
        _ => "\"group\"",
    };
    let sql = format!("update posts set {name} = 'release' where title = 'Post 30'");
    tx.query(laravel::db::sqlx::AssertSqlSafe(sql)).statement().await?;
    Ok(())
}
