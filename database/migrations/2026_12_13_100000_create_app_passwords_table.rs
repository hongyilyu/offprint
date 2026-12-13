use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("app_passwords", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("label");
            table.string("secret_hash").length(64).unique();
            table.timestamp("last_used_at").nullable();
            table.timestamps();

            table.unique(["user_id", "label"]);
        })
        .await?;

    tx.schema()
        .create("api_tokens", |table| {
            table.id();
            table.foreign_id("app_password_id").constrained().cascade_on_delete();
            table.string("token_hash").length(64).unique();
            table.timestamp("last_used_at").nullable();
            table.timestamp("created_at").use_current();
        })
        .await
}
