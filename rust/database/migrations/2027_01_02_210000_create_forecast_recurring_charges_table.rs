use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("forecast_recurring_charges", |table| {
            table.charset("utf8mb4");
            table.collation("utf8mb4_unicode_ci");

            table.uuid("id").primary();
            table.foreign_uuid("user_id").constrained().cascade_on_delete();
            table.foreign_uuid("space_id").constrained().cascade_on_delete();
            table.foreign_uuid("account_id").constrained().cascade_on_delete();
            table.string("charge_key").length(64);
            table.text("fingerprint");
            table.string("name");
            table.string("frequency").length(16);
            table.big_integer("amount");
            table.date("next_charge_on");
            // The last payment when the next date was saved: only later ones move it on.
            table.date("last_charged_on");
            table.timestamps();

            table
                .unique(["user_id", "space_id", "charge_key"])
                .name("forecast_recurring_charges_key_unique");
        })
        .await
}
