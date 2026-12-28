use laravel::auth::policy;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::enums::{AccountType, PropertyType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, User, decimal_text};

/// A row of `real_estate_details`: the property behind a real estate account, and the loan
/// account that pays for it, if any.
#[model]
pub struct RealEstateDetail {
    pub id: Uuid,
    #[serde(skip)]
    pub account_id: Uuid,
    pub linked_loan_account_id: Option<Uuid>,
    pub property_type: PropertyType,
    pub address: Option<String>,
    /// In the account currency's minor units.
    pub purchase_price: Option<i64>,
    pub purchase_date: Option<Date>,
    #[serde(serialize_with = "decimal_text::serialize_option::<2, _>")]
    pub area_value: Option<Decimal>,
    pub area_unit: Option<String>,
    pub notes: Option<String>,
    /// The yearly change applied to the property's value, in percent.
    #[serde(serialize_with = "decimal_text::serialize_option::<2, _>")]
    pub revaluation_percentage: Option<Decimal>,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub account: BelongsTo<Account>,
    #[belongs_to(foreign_key = "linked_loan_account_id", filter = Account::not_deleted())]
    pub linked_loan_account: BelongsTo<Option<Account>>,
}

/// Only the owner of the account a property belongs to may view, update or delete its details.
pub struct RealEstateDetailPolicy;

// @parity policy:App\Policies\RealEstateDetailPolicy
#[policy]
impl RealEstateDetailPolicy {
    pub async fn view(user: &User, detail: &RealEstateDetail) -> laravel::Result<bool> {
        Self::owns_account(user, detail).await
    }

    pub async fn update(user: &User, detail: &RealEstateDetail) -> laravel::Result<bool> {
        Self::owns_account(user, detail).await
    }

    pub async fn delete(user: &User, detail: &RealEstateDetail) -> laravel::Result<bool> {
        Self::owns_account(user, detail).await
    }
}

impl RealEstateDetailPolicy {
    /// A trashed account reads as no owner: PHP's soft-delete scope hides it, and the null it gets
    /// fails the check (with an error, where this denies).
    async fn owns_account(user: &User, detail: &RealEstateDetail) -> laravel::Result<bool> {
        let owner = Account::query()
            .filter(Account::id.eq(detail.account_id) & Account::not_deleted())
            .value(Account::user_id)
            .await?;

        Ok(owner == Some(user.id))
    }
}

/// `Database\Factories\RealEstateDetailFactory`.
#[factory(RealEstateDetail)]
pub struct RealEstateDetailFactory;

const AREA_UNITS: [&str; 2] = ["sqm", "sqft"];

impl RealEstateDetailFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<RealEstateDetail> {
        let notes = fake.boolean(50).then(|| fake.sentence());
        let revaluation_percentage = fake.boolean(50).then(|| fake.decimal(-5..=10, 2));

        create!(RealEstateDetail {
            account: Account::factory().of_type(AccountType::RealEstate),
            property_type: *fake.pick(&PropertyType::ALL),
            address: fake.street_address(),
            purchase_price: fake.number(10_000_000_i64..=100_000_000),
            purchase_date: fake.past_date(10.years()),
            area_value: fake.decimal(50..=500, 2),
            area_unit: *fake.pick(&AREA_UNITS),
            notes,
            revaluation_percentage,
        })
    }

    /// A property paid for by the `loan` account.
    #[must_use]
    pub fn with_linked_loan(self, loan: &Account) -> Self {
        let loan_id = loan.id;
        self.state(move |detail, _| detail.linked_loan_account_id(loan_id))
    }
}
