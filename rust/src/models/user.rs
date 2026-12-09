use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::mail::Address;
use laravel::model::model;
use laravel::notification::ReceivesMail;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::config::accounts::Accounts;
use crate::models::php_date;

/// A row of the PHP app's `users` table.
///
/// It serializes as the PHP model does for the frontend's `auth.user`: the columns
/// `User::$hidden` lists are left out (the ones no Rust code reads yet aren't even loaded), and
/// dates are written the way Laravel writes them.
#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub currency_code: String,
    pub locale: Option<String>,
    pub format_locale: Option<String>,
    pub achievements_count: u16,
    #[serde(skip)]
    pub price_arm: Option<String>,
    pub timezone: Option<String>,
    #[serde(serialize_with = "php_date::serialize")]
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(serialize_with = "php_date::serialize")]
    pub two_factor_confirmed_at: Option<Timestamp>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    #[serde(serialize_with = "php_date::serialize")]
    pub onboarded_at: Option<Timestamp>,
    pub onboarding_answers: Option<serde_json::Value>,
    #[serde(serialize_with = "php_date::serialize")]
    pub last_logged_in_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub last_active_at: Option<Timestamp>,
    pub visit_streak: u16,
    pub longest_visit_streak: u16,
    pub visit_week_streak: u16,
    pub longest_visit_week_streak: u16,
    #[serde(serialize_with = "php_date::serialize")]
    pub transactions_last_visited_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub paywall_seen_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub second_offer_shown_at: Option<Timestamp>,
    pub trial_banner_dismissed_for: Option<String>,
    #[serde(serialize_with = "php_date::serialize")]
    pub retention_coupon_redeemed_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub trial_extended_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub ai_consent_prompt_dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub uncategorized_prompt_snoozed_until: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub dashboard_setup_dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    pub current_space_id: Option<Uuid>,
    pub default_dashboard_id: Option<Uuid>,
}

impl User {
    pub fn is_onboarded(&self) -> bool {
        self.onboarded_at.is_some()
    }

    /// Whether the user is one of the ADMIN_EMAIL accounts, matched case-insensitively.
    pub fn is_admin(&self, accounts: &Accounts) -> bool {
        !self.email.is_empty() && accounts.admin_emails.contains(&self.email.to_lowercase())
    }

    /// Whether the demo account's restrictions apply. Local is exempt, so the account stays usable
    /// in development.
    pub fn is_restricted_demo_account(&self, accounts: &Accounts) -> bool {
        self.email == accounts.demo_email && !laravel::config().app.env.is_local()
    }

    /// Whether the user is one of the accounts whose credentials are public, the demo and the press
    /// one: nothing destructive, and nothing that could hijack the login, is allowed on those.
    pub fn is_restricted_shared_account(&self, accounts: &Accounts) -> bool {
        (self.email == accounts.demo_email || self.email == accounts.press_email)
            && !laravel::config().app.env.is_local()
    }

    /// The region the user's amounts and dates are written in: `User::formatLocale()`.
    pub fn formatting_locale(&self) -> String {
        self.format_locale
            .clone()
            .unwrap_or_else(|| crate::locale::fallback_format_locale(self.locale.as_deref()).to_owned())
    }
}

impl ReceivesMail for User {
    fn mail_address(&self) -> Option<Address> {
        Some(Address::new(&self.email))
    }
}
