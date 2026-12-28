use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::enums::AccountType;
use crate::models::{Account, model_date, decimal_text};

/// A row of `loan_details`: the terms a loan account is amortized from.
#[model]
pub struct LoanDetail {
    pub id: Uuid,
    #[serde(skip)]
    pub account_id: Uuid,
    #[serde(serialize_with = "decimal_text::serialize::<3, _>")]
    pub annual_interest_rate: Decimal,
    pub loan_term_months: i32,
    #[serde(serialize_with = "model_date::serialize_day")]
    pub start_date: Date,
    /// In the loan currency's minor units.
    pub original_amount: i64,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub account: BelongsTo<Account>,
}

/// `Database\Factories\LoanDetailFactory`.
#[factory(LoanDetail)]
pub struct LoanDetailFactory;

const LOAN_TERMS: [i32; 5] = [120, 180, 240, 300, 360];

impl LoanDetailFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<LoanDetail> {
        create!(LoanDetail {
            account: Account::factory().of_type(AccountType::Loan),
            annual_interest_rate: fake.decimal(1..=8, 3),
            loan_term_months: *fake.pick(&LOAN_TERMS),
            start_date: fake.past_date(10.years()),
            original_amount: fake.number(5_000_000_i64..=50_000_000),
        })
    }
}
