use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // #63 added these by editing the feeds migration, which never runs again on a database that has
    // run it. A database first built in the hours that edit stood already has them.
    if tx.schema().has_column("feeds", "icon_key").await? {
        return Ok(());
    }

    tx.schema()
        .alter("feeds", |table| {
            table.uuid("icon_key").default(db::raw!("gen_random_uuid()")).unique();
            table.text("declared_icon").nullable();
            table.timestamp("icon_due_at").use_current();
        })
        .await?;

    tx.schema()
        .create("feed_icons", |table| {
            table.foreign_id("feed_id").primary().constrained().cascade_on_delete();
            table.binary("png");
        })
        .await
}
