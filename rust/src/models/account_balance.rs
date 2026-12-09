use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::models::{Account, php_date};

/// A row of `account_balances`: an account's balance at the end of a day, in minor units.
#[model]
pub struct AccountBalance {
    pub id: Uuid,
    pub account_id: Uuid,
    pub balance_date: Date,
    pub balance: i64,
    pub invested_amount: Option<i64>,
    /// Written by the backwards balance walk, which may overwrite it on a later run.
    #[default]
    pub derived: bool,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub import_id: Option<Uuid>,

    #[belongs_to]
    pub account: BelongsTo<Account>,
}

/// `Database\Factories\AccountBalanceFactory`.
#[factory(AccountBalance)]
pub struct AccountBalanceFactory;

impl AccountBalanceFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<AccountBalance> {
        create!(AccountBalance {
            account: Account::factory(),
            balance_date: fake.past_date(laravel::time::ToSpan::years(50)),
            balance: fake.number(100_000_i64..=10_000_000),
        })
    }

    #[must_use]
    pub fn derived(self) -> Self {
        self.state(|balance, _| balance.derived(true))
    }

    /// A balance with an invested amount: `invested_amount`, or, when `None`, a new balance and
    /// between half of it and all of it invested.
    #[must_use]
    pub fn with_invested_amount(self, invested_amount: Option<i64>) -> Self {
        self.state(move |balance, fake| match invested_amount {
            Some(invested_amount) => balance.invested_amount(invested_amount),
            None => {
                let amount = fake.number(100_000_i64..=10_000_000);
                balance
                    .balance(amount)
                    .invested_amount(fake.number(amount / 2..=amount))
            }
        })
    }
}
