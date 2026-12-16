use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("feeds", |table| {
            table.id();
            table.text("url").unique();
            table.text("title");
            table.text("site_url").nullable();
            table.text("etag").nullable();
            table.text("last_modified").nullable();
            table.timestamp("next_fetch_at").use_current();
            table.timestamp("last_fetched_at").nullable();
            table.integer("failure_count").default(0);
            table.text("last_error").nullable();
            table.jsonb("failure_kind").nullable();
            table.uuid("icon_key").default(db::raw!("gen_random_uuid()")).unique();
            table.text("declared_icon").nullable();
            table.timestamp("icon_due_at").use_current();
        })
        .await?;

    tx.schema()
        .create("entries", |table| {
            table.id();
            table.foreign_id("feed_id").constrained().cascade_on_delete();
            table.text("source_item_key");
            table.text("url").nullable();
            table.text("title");
            table.text("author").nullable();
            table.text("content_html");
            table.timestamp("published_at").nullable();
            table.timestamp("first_seen_at");
            table.jsonb("enclosures").default("[]");

            table.unique(["feed_id", "source_item_key"]);
            table.index(["feed_id", "id"]);
        })
        .await?;

    tx.schema()
        .create("feed_icons", |table| {
            table.foreign_id("feed_id").primary().constrained().cascade_on_delete();
            table.binary("png");
        })
        .await
}
