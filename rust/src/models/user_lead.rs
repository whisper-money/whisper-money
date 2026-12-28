use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::model_date;

/// A row of `user_leads`: someone who joined the waiting list before signing up. A new signup whose
/// email matches a lead still receives the lead's promo code at checkout.
#[model]
pub struct UserLead {
    pub id: Uuid,
    pub email: String,
    #[serde(serialize_with = "model_date::serialize")]
    pub email_verified_at: Option<Timestamp>,
    pub position: Option<u32>,
    pub referral_code: Option<String>,
    pub referred_by_id: Option<Uuid>,
    #[default]
    pub locale: String,
    pub cohort: Option<String>,
    pub promo_code_monthly: Option<String>,
    pub promo_code_yearly: Option<String>,
    #[serde(serialize_with = "model_date::serialize_raw")]
    pub invitation_sent_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize_raw")]
    pub re_invitation_sent_at: Option<Timestamp>,
    #[default]
    pub re_invitation_count: u32,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
}

/// `Database\Factories\UserLeadFactory`: a verified English lead. PHP numbers the positions from
/// 500 with a static counter; here a random position in the same range stands in.
#[factory(UserLead)]
pub struct UserLeadFactory;

impl UserLeadFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<UserLead> {
        create!(UserLead {
            email: fake.unique().email(),
            email_verified_at: laravel::now().timestamp(),
            position: fake.unique().number(500_u32..=999_999),
            referral_code: fake.alphanumeric(8).to_uppercase(),
            locale: "en",
        })
    }
}
