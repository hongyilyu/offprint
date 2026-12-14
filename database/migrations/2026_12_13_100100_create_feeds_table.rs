use laravel::db::Transaction;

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
            table.timestamp("failing_since").nullable();
            table.timestamp("last_refresh_at").nullable();
            table.timestamp("refresh_requested_at").nullable();
            table.timestamps();

            table.index(["next_fetch_at"]);
        })
        .await?;

    tx.query(
        "ALTER TABLE feeds ADD CONSTRAINT feeds_failing_since_with_kind
         CHECK ((failure_kind IS NULL) = (failing_since IS NULL))",
    )
    .statement()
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
            table.timestamps();

            table.unique(["feed_id", "source_item_key"]);
            table.index(["feed_id", "id"]);
        })
        .await
}
