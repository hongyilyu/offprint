use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("folders", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.text("name");
            table.timestamps();

            table.unique(["user_id", "name"]);
        })
        .await?;

    tx.schema()
        .create("subscriptions", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.foreign_id("feed_id").constrained().cascade_on_delete();
            table.foreign_id("folder_id").nullable().constrained().null_on_delete();
            table.text("title").nullable();
            table.timestamps();

            table.unique(["user_id", "feed_id"]);
            table.index(["feed_id"]);
        })
        .await?;

    tx.schema()
        .create("entry_states", |table| {
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.foreign_id("entry_id").constrained().cascade_on_delete();
            table.boolean("is_read").default(false);
            table.boolean("is_starred").default(false);
            table.timestamp("starred_at").nullable();
            table.timestamp("updated_at");

            table.primary(["user_id", "entry_id"]);
        })
        .await
}
