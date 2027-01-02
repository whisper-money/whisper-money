use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("forecast_recurring_links", |table| {
            table.charset("utf8mb4");
            table.collation("utf8mb4_unicode_ci");

            table.uuid("id").primary();
            table.foreign_uuid("user_id").constrained().cascade_on_delete();
            table.foreign_uuid("space_id").constrained().cascade_on_delete();
            table.foreign_uuid("account_id").constrained().cascade_on_delete();
            table.string("charge_key").length(64);
            table.text("charge_fingerprint");
            table.text("charge_name");
            // The key the concept would have as a charge of its own: a fingerprint is too long to index.
            table.string("concept_key").length(64);
            table.text("fingerprint");
            table.text("name");
            table.string("status").length(16);
            table.string("source").length(8);
            table.timestamps();

            table
                .unique(["user_id", "space_id", "charge_key", "concept_key"])
                .name("forecast_recurring_links_pair_unique");
        })
        .await
}
