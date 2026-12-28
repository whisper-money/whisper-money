use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::DripEmailType;
use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};

/// A row of `user_mail_logs`: an email sent to a user, so a drip email goes out once (per
/// `email_identifier`) and the nudges share a cooldown.
#[model]
pub struct UserMailLog {
    pub id: Uuid,
    pub user_id: Uuid,
    pub email_type: DripEmailType,
    pub email_identifier: String,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub sent_at: Timestamp,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\UserMailLogFactory`: a random drip email sent now. The PHP factory's
/// per-type states (`welcome()`, `promoCode()`…) are [`UserMailLogFactory::of_type`] here.
#[factory(UserMailLog)]
pub struct UserMailLogFactory;

impl UserMailLogFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<UserMailLog> {
        let email_type = *fake.pick(&DripEmailType::ALL);

        create!(UserMailLog {
            user: User::factory(),
            email_type,
            email_identifier: identifier(email_type),
            sent_at: laravel::now().timestamp(),
        })
    }

    #[must_use]
    pub fn of_type(self, email_type: DripEmailType) -> Self {
        self.state(move |log, _| log.email_type(email_type).email_identifier(identifier(email_type)))
    }
}

/// The type's backing value, which the factory uses as its identifier.
fn identifier(email_type: DripEmailType) -> &'static str {
    email_type.as_str()
}
