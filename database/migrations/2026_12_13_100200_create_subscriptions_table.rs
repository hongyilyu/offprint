use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("folders", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.text("name");
            table.timestamps();

            table.unique(["user_id", "name"]);
            table.unique(["id", "user_id"]);
        })
        .await?;

    tx.schema()
        .create("subscriptions", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.foreign_id("feed_id").constrained().cascade_on_delete();
            table.foreign_id("folder_id").nullable();
            table.text("title").nullable();
            table.timestamps();

            table.unique(["user_id", "feed_id"]);
            table.index(["feed_id"]);
        })
        .await?;

    // The folder must belong to the subscriber, and deleting it unfiles the subscription. The schema
    // builder's null_on_delete would null user_id too, so the column list (PostgreSQL 15+) is raw SQL.
    tx.query(
        "ALTER TABLE subscriptions ADD CONSTRAINT subscriptions_folder_id_user_id_foreign
         FOREIGN KEY (folder_id, user_id) REFERENCES folders (id, user_id) ON DELETE SET NULL (folder_id)",
    )
    .statement()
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
            table.index(["entry_id"]);
        })
        .await
}
