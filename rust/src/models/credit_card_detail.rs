use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::{Date, Weekday};
use laravel::time::{Timestamp, ToSpan};

use crate::enums::{AccountType, StatementFrequency};
use crate::models::Account;

/// A row of `credit_card_details`: what the user told us about a card, its credit limit (in the
/// card currency's minor units) and its statement dates, each optional.
///
/// The dates are one closing date and the date that statement is charged: an anchor later cycles
/// are projected from, a month or a week at a time as `statement_frequency` says. They travel
/// together: both set or both null.
#[model]
pub struct CreditCardDetail {
    pub id: Uuid,
    #[serde(skip)]
    pub account_id: Uuid,
    pub statement_closing_date: Option<Date>,
    pub payment_due_date: Option<Date>,
    #[default]
    pub statement_frequency: StatementFrequency,
    pub credit_limit: Option<i64>,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub account: BelongsTo<Account>,
}

impl CreditCardDetail {
    #[must_use]
    pub const fn has_statement_dates(&self) -> bool {
        self.statement_closing_date.is_some() && self.payment_due_date.is_some()
    }

    /// Nothing left worth keeping a row for: the frequency means nothing without the dates.
    #[must_use]
    pub const fn is_blank(&self) -> bool {
        !self.has_statement_dates() && self.credit_limit.is_none()
    }
}

/// `Database\Factories\CreditCardDetailFactory`: a monthly card closing this month.
#[factory(CreditCardDetail)]
pub struct CreditCardDetailFactory;

impl CreditCardDetailFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<CreditCardDetail> {
        let closing = laravel::now().date().first_of_month() + fake.number(0_i64..=27).days();

        create!(CreditCardDetail {
            account: Account::factory().of_type(AccountType::CreditCard),
            statement_closing_date: closing,
            payment_due_date: closing + fake.number(5_i64..=20).days(),
        })
    }

    /// A card whose statement closes every week and is charged a few days later.
    #[must_use]
    pub fn weekly(self) -> Self {
        self.state(|detail, fake| {
            let today = laravel::now().date();
            let monday: Date = today - i64::from(today.weekday().since(Weekday::Monday)).days();
            let closing = monday + fake.number(0_i64..=6).days();

            detail
                .statement_closing_date(closing)
                .payment_due_date(closing + fake.number(1_i64..=7).days())
                .statement_frequency(StatementFrequency::Weekly)
        })
    }
}
