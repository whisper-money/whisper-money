use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::json;

use crate::enums::ImportConfigType;
use crate::models::{Account, model_date};

/// A row of `account_import_configs`: the column mapping an account's last import used, one per
/// account and kind of import.
#[model]
pub struct AccountImportConfig {
    pub id: Uuid,
    pub account_id: Uuid,
    pub r#type: ImportConfigType,
    pub config: serde_json::Value,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub account: BelongsTo<Account>,
}

/// `Database\Factories\AccountImportConfigFactory`.
#[factory(AccountImportConfig)]
pub struct AccountImportConfigFactory;

impl AccountImportConfigFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<AccountImportConfig> {
        let config = json!({
            "columnMapping": {
                "transaction_date": "Date",
                "description": "Description",
                "amount": "Amount",
                "balance": null,
                "creditor_name": null,
                "debtor_name": null,
            },
            "dateFormat": "YYYY-MM-DD",
        });

        create!(AccountImportConfig {
            account: Account::factory(),
            r#type: ImportConfigType::Transaction,
            config,
        })
    }
}
