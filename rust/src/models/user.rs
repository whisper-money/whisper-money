//! The `users` table: `App\Models\User`.
//!
//! Ported here: the columns, their casts and hidden list, the relations to the models ported so
//! far (`setting`, `currentSpace`, `ownedSpaces`, `personalSpace`, `memberSpaces`, `accounts`,
//! `banks`, `bankingConnections`, `transactions`, `categories`, `automationRules`,
//! `suggestionRuns`, `labels`, `dashboards`, `widgetDefinitions`, `defaultDashboard`,
//! `achievements`, Cashier's `subscriptions`, `aiConsents` (with the consent helpers),
//! `integrationRequests`, `integrationRequestVotes`, `mailLogs`, `freePlanSurveyResponses`,
//! `cancellationSurveyResponses`, `budgets`, `savingsGoals`), the
//! personal-space provisioning on create, and the helpers that only read the user, its settings
//! and its spaces.
//!
//! Left to the tasks that port the models they need (TODO):
//! - relations: `monthlySummaries`, `imports`, Sanctum's `tokens`;
//! - imports (D1b): `fullImportWindowEndsAt`, `imports` (`addsTransactionsByHand` is a query of
//!   A10's `shared_queries`);
//! - mail (E2/E3): `hasReceivedEmail`, `hasReceivedNudgeSince`, `sendEmailVerificationNotification`;
//! - API tokens (D7): `HasPrefixedApiTokens::createToken`.

use laravel::auth::RememberToken;
use laravel::cache;
use laravel::db::{self, Condition, col};
use laravel::event::{Event, listener};
use laravel::hash::PasswordHash;
use laravel::mail::Address;
use laravel::model::{
    BelongsTo, BelongsToMany, Column, Created, Faker, HasMany, HasOne, IntoCreate, Relation, create, factory, model,
    update,
};
use laravel::notification::ReceivesMail;
use laravel::str::Uuid;
use laravel::time::{Dates, SignedDuration, Timestamp, ToSpan, ZonedDateTime, civil, tz};

use crate::config::accounts::Accounts;
use crate::config::full_import::FullImport;
use crate::config::subscriptions::Subscriptions;
use crate::enums::{DripEmailType, PaywallGate};
use crate::models::concerns::SoftDeletes;
use crate::models::subscription::SubscriptionCreate;
use crate::models::{
    Account, Achievement, AiConsent, AutomationRule, Bank, BankingConnection, Budget, CancellationSurveyResponse,
    Category, Dashboard, FailedInvoice, FreePlanSurveyResponse, Import, IntegrationRequest, IntegrationRequestVote,
    Label, SavingsGoal, Space, SpaceMembership, Subscription, SuggestionRun, SuppressedEmailAddress, Transaction,
    UserMailLog, UserSetting, WidgetDefinition, model_date, subscription,
};
use crate::services::subscribed_plan;

/// The language a user who never chose one reads the app in: `User::preferredLocale()`.
pub const DEFAULT_LOCALE: &str = "en";

/// A row of the PHP app's `users` table.
///
/// It serializes as the PHP model does for the frontend's `auth.user`: the columns
/// `User::$hidden` lists are left out, and dates are written the way Laravel writes them.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model]
pub struct User {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    #[default]
    pub currency_code: String,
    pub locale: Option<String>,
    pub format_locale: Option<String>,
    #[default]
    pub achievements_count: u16,
    #[serde(skip)]
    pub price_arm: Option<String>,
    #[serde(skip)]
    pub signup_plan: Option<String>,
    pub timezone: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    /// Fortify writes it encrypted with PHP's `encrypt()` (a serialized string), but the column has
    /// no cast, so it loads as stored: read it with `support::crypt::decrypt_serialized_string`.
    #[serde(skip)]
    pub two_factor_secret: Option<String>,
    /// Like [`two_factor_secret`](Self::two_factor_secret): the encrypted JSON list of the codes.
    #[serde(skip)]
    pub two_factor_recovery_codes: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub two_factor_confirmed_at: Option<Timestamp>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    #[serde(serialize_with = "model_date::serialize")]
    pub onboarded_at: Option<Timestamp>,
    pub onboarding_answers: Option<serde_json::Value>,
    #[serde(serialize_with = "model_date::serialize")]
    pub last_logged_in_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub last_active_at: Option<Timestamp>,
    #[default]
    pub visit_streak: u16,
    #[default]
    pub longest_visit_streak: u16,
    #[default]
    pub visit_week_streak: u16,
    #[default]
    pub longest_visit_week_streak: u16,
    #[serde(serialize_with = "model_date::serialize")]
    pub transactions_last_visited_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub paywall_seen_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub second_offer_shown_at: Option<Timestamp>,
    pub trial_banner_dismissed_for: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub retention_coupon_redeemed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub trial_extended_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ai_consent_prompt_dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub uncategorized_prompt_snoozed_until: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub dashboard_setup_dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ai_connector_notice_dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub stripe_id: Option<String>,
    #[serde(skip)]
    pub pm_type: Option<String>,
    #[serde(skip)]
    pub pm_last_four: Option<String>,
    #[serde(skip)]
    pub trial_ends_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    pub current_space_id: Option<Uuid>,
    pub default_dashboard_id: Option<Uuid>,

    #[has_one]
    pub setting: HasOne<Option<UserSetting>>,
    #[belongs_to]
    pub current_space: BelongsTo<Option<Space>>,
    #[has_many(foreign_key = "owner_id")]
    pub owned_spaces: HasMany<Space>,
    /// The one personal space every user owns, created with the user.
    #[has_one(foreign_key = "owner_id", filter = Space::personal.eq(true))]
    pub personal_space: HasOne<Option<Space>>,
    /// The spaces the user was invited into; the ones they own aren't among them.
    #[belongs_to_many]
    pub member_spaces: BelongsToMany<Space, SpaceMembership>,
    #[has_many(filter = Account::not_deleted())]
    pub accounts: HasMany<Account>,
    /// The banks the user added for themselves; the public ones have no owner.
    #[has_many(filter = Bank::not_deleted())]
    pub banks: HasMany<Bank>,
    #[has_many(filter = BankingConnection::not_deleted())]
    pub banking_connections: HasMany<BankingConnection>,
    #[has_many(filter = Transaction::not_deleted())]
    pub transactions: HasMany<Transaction>,
    #[has_many(filter = Category::not_deleted())]
    pub categories: HasMany<Category>,
    #[has_many(filter = AutomationRule::not_deleted())]
    pub automation_rules: HasMany<AutomationRule>,
    #[has_many]
    pub suggestion_runs: HasMany<SuggestionRun>,
    #[has_many(filter = Label::not_deleted())]
    pub labels: HasMany<Label>,
    #[has_many]
    pub dashboards: HasMany<Dashboard>,
    #[has_many]
    pub widget_definitions: HasMany<WidgetDefinition>,
    /// The dashboard the user opens on; none means the system dashboard.
    #[belongs_to(foreign_key = "default_dashboard_id")]
    pub default_dashboard: BelongsTo<Option<Dashboard>>,
    #[has_many]
    pub achievements: HasMany<Achievement>,
    /// Cashier's `subscriptions()`, which PHP orders newest first: order a query of them yourself.
    #[has_many]
    pub subscriptions: HasMany<Subscription>,
    #[has_many]
    pub ai_consents: HasMany<AiConsent>,
    #[has_many]
    pub integration_requests: HasMany<IntegrationRequest>,
    #[has_many]
    pub integration_request_votes: HasMany<IntegrationRequestVote>,
    #[has_many]
    pub mail_logs: HasMany<UserMailLog>,
    #[has_many]
    pub free_plan_survey_responses: HasMany<FreePlanSurveyResponse>,
    #[has_many]
    pub cancellation_survey_responses: HasMany<CancellationSurveyResponse>,
    #[has_many(filter = Budget::not_deleted())]
    pub budgets: HasMany<Budget>,
    #[has_many(filter = SavingsGoal::not_deleted())]
    pub savings_goals: HasMany<SavingsGoal>,
}

impl User {
    /// How long after onboarding the full import from another app stays open.
    pub const FULL_IMPORT_WINDOW_DAYS: i64 = 15;

    /// Users with a bank connected: `whereHas('bankingConnections')`.
    #[must_use]
    pub fn with_bank_connected() -> Condition {
        User::banking_connections.exists_where(BankingConnection::not_deleted())
    }

    /// Leaves out the shared accounts, whose traffic is demo traffic: `excludingSharedAccounts`.
    #[must_use]
    pub fn excluding_shared_accounts(accounts: &Accounts) -> Condition {
        User::email.is_not_in(accounts.shared_account_emails())
    }

    #[must_use]
    pub const fn is_onboarded(&self) -> bool {
        self.onboarded_at.is_some()
    }

    /// Whether two-factor is on: a secret, confirmed. Fortify's `hasEnabledTwoFactorAuthentication()`
    /// with `confirm` on, as the PHP app configures it.
    #[must_use]
    pub const fn has_enabled_two_factor_authentication(&self) -> bool {
        self.two_factor_secret.is_some() && self.two_factor_confirmed_at.is_some()
    }

    #[must_use]
    pub const fn has_seen_paywall(&self) -> bool {
        self.paywall_seen_at.is_some()
    }

    /// Whether the user is one of the ADMIN_EMAIL accounts, matched case-insensitively.
    pub fn is_admin(&self, accounts: &Accounts) -> bool {
        !self.email.is_empty() && accounts.admin_emails.contains(&self.email.to_lowercase())
    }

    pub fn is_demo_account(&self, accounts: &Accounts) -> bool {
        self.email == accounts.demo_email
    }

    /// The press account: a second shared login, handed to journalists. Unlike the demo, it may
    /// use the MCP.
    pub fn is_press_account(&self, accounts: &Accounts) -> bool {
        self.email == accounts.press_email
    }

    /// Whether the demo account's restrictions apply. Local is exempt, so the account stays usable
    /// in development.
    pub fn is_restricted_demo_account(&self, accounts: &Accounts) -> bool {
        self.is_demo_account(accounts) && !laravel::config().app.env.is_local()
    }

    /// Whether the user is one of the accounts whose credentials are public, the demo and the press
    /// one: nothing destructive, and nothing that could hijack the login, is allowed on those.
    pub fn is_restricted_shared_account(&self, accounts: &Accounts) -> bool {
        (self.is_demo_account(accounts) || self.is_press_account(accounts)) && !laravel::config().app.env.is_local()
    }

    /// Whether the user may start a full import from another app: with the master switch on,
    /// while onboarding or for the first [`Self::FULL_IMPORT_WINDOW_DAYS`] days after it, and never
    /// on an account whose credentials are public. `canUseFullImport()`.
    pub async fn can_use_full_import(&self, accounts: &Accounts) -> laravel::Result<bool> {
        if self.is_restricted_shared_account(accounts) || !FullImport::enabled().await? {
            return Ok(false);
        }

        let window_opens = laravel::now().timestamp() - (Self::FULL_IMPORT_WINDOW_DAYS * 24).hours();

        Ok(self.onboarded_at.is_none_or(|onboarded_at| onboarded_at > window_opens))
    }

    /// The day the onboarding window closes, or `None` when there is no date to show: before
    /// onboarding ends, once the window has closed, or with the master switch off.
    /// `fullImportWindowEndsAt()`.
    pub async fn full_import_window_ends_at(&self) -> laravel::Result<Option<Timestamp>> {
        if !FullImport::enabled().await? {
            return Ok(None);
        }

        Ok(self
            .onboarded_at
            .map(|onboarded_at| onboarded_at + (Self::FULL_IMPORT_WINDOW_DAYS * 24).hours())
            .filter(|ends_at| *ends_at > laravel::now().timestamp()))
    }

    /// Whether Settings lists the import page: the import is open, or an import's rows are still
    /// in the user's data to undo. `canSeeFullImportSettings()`.
    pub async fn can_see_full_import_settings(&self, accounts: &Accounts) -> laravel::Result<bool> {
        if self.is_restricted_shared_account(accounts) {
            return Ok(false);
        }

        Ok(self.can_use_full_import(accounts).await?
            || Import::query()
                .filter(Import::user_id.eq(self.id) & Import::in_user_data())
                .exists()
                .await?)
    }

    /// The language the user reads the app in: `User::preferredLocale()`.
    pub fn preferred_locale(&self) -> &str {
        self.locale.as_deref().unwrap_or(DEFAULT_LOCALE)
    }

    /// The region the user's amounts and dates are written in: `User::formatLocale()`.
    pub fn formatting_locale(&self) -> String {
        self.format_locale
            .clone()
            .unwrap_or_else(|| crate::locale::fallback_format_locale(self.locale.as_deref()).to_owned())
    }

    /// The stored timezone when it names a real zone, or `None` when there is none or it doesn't.
    /// Use it where "unknown" must behave differently from the fallback; elsewhere read
    /// [`local_timezone`](Self::local_timezone).
    pub fn valid_timezone(&self) -> Option<tz::TimeZone> {
        crate::support::timezone::parse(self.timezone.as_deref()?)
    }

    /// The timezone the user's calendar runs in: their own, or the app's (UTC, `config/app.php`)
    /// when it is unknown or invalid.
    // @parity config:app.timezone
    pub fn local_timezone(&self) -> tz::TimeZone {
        self.valid_timezone().unwrap_or(tz::TimeZone::UTC)
    }

    /// A day as the user's calendar has it, written out in the app's language, for a sentence that names
    /// it: `localDate()`.
    pub fn local_date(&self, at: Timestamp) -> String {
        self.local_date_in(at, &crate::http::middleware::current_language())
    }

    /// [`Self::local_date`] in another language, such as the one an email is written in.
    pub fn local_date_in(&self, at: Timestamp, language: &str) -> String {
        crate::support::dates::long_date(at.to_zoned_datetime(self.local_timezone()).date(), language)
    }

    /// The current instant on the user's wall clock.
    pub fn local_now(&self) -> ZonedDateTime {
        laravel::now().with_time_zone(self.local_timezone())
    }

    /// The date it is for the user right now. The server runs in UTC, so `today()` is tomorrow for
    /// an American user every evening: anything that decides which day, week or month is current
    /// for a user must read this instead.
    pub fn local_today(&self) -> civil::Date {
        self.local_now().date()
    }

    /// The timezone of an owner's calendar: theirs, or the app's (UTC) for an owner that no longer
    /// exists, as PHP's `$model->user?->localTimezone() ?? config('app.timezone')` reads it.
    pub fn calendar_timezone_of(owner: Option<&Self>) -> tz::TimeZone {
        owner
            .filter(|owner| !owner.is_deleted())
            .map_or(tz::TimeZone::UTC, Self::local_timezone)
    }

    /// The date it is for an owner, or the app's today (UTC) for one that no longer exists.
    pub fn today_of(owner: Option<&Self>) -> civil::Date {
        laravel::now().with_time_zone(Self::calendar_timezone_of(owner)).date()
    }

    /// A preference of the user's `user_settings` row, or `true` when they have none: every
    /// email is opt-out. Load [`User::setting`] first; reading it unloaded panics, it never
    /// silently falls back to the default.
    fn wants(&self, preference: impl FnOnce(&UserSetting) -> bool) -> bool {
        self.setting.as_ref().is_none_or(preference)
    }

    pub fn wants_bank_transactions_synced_email(&self) -> bool {
        self.wants(|setting| setting.notify_on_bank_transactions_synced)
    }

    pub fn wants_inactive_no_bank_email(&self) -> bool {
        self.wants(|setting| setting.notify_on_inactive_no_bank)
    }

    /// The monthly report and the reminder before it share one switch.
    pub fn wants_monthly_summary_email(&self) -> bool {
        self.wants(|setting| setting.notify_monthly_summary)
    }

    /// Where a new monthly savings goal's month-end reminder starts.
    pub fn wants_savings_goal_reminders_by_default(&self) -> bool {
        self.wants(|setting| setting.savings_goal_notify_on_month_end_reminder)
    }

    pub fn wants_forecast_alert_email(&self) -> bool {
        self.wants(|setting| setting.forecast_notify_email)
    }

    pub fn wants_achievements_email(&self) -> bool {
        self.wants(|setting| setting.notify_achievements)
    }

    /// Product news and offers. It only ever silences those: account, bank and billing mail ignore it.
    pub fn wants_marketing_emails(&self) -> bool {
        self.wants(|setting| setting.notify_marketing)
    }

    /// Whether an email of this type ever went out to the user, whatever it was about.
    ///
    /// # Errors
    ///
    /// Fails when the mail logs can't be read.
    pub async fn has_received_email(&self, email_type: DripEmailType) -> laravel::Result<bool> {
        self.mail_logs()
            .filter(UserMailLog::email_type.eq(email_type))
            .exists()
            .await
    }

    /// Whether mail may reach the user: not deleted, and the mailbox never bounced or complained.
    /// That outranks the `notify_*` settings.
    pub async fn can_receive_emails(&self) -> laravel::Result<bool> {
        if self.is_deleted() {
            return Ok(false);
        }

        Ok(!SuppressedEmailAddress::is_suppressed(&self.email).await?)
    }

    /// Whether the plan is on right now: always with subscriptions off, otherwise a valid `default`
    /// subscription (the newest, as Cashier picks it) outside its paused window.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn has_pro_plan(&self) -> laravel::Result<bool> {
        if !Subscriptions::current().await?.enabled {
            return Ok(true);
        }

        let subscription = self.default_subscription().await?;

        Ok(subscription.is_some_and(|subscription| subscription.grants_plan()))
    }

    /// Whether the reader paused the plan and is inside the pause: the `default` subscription,
    /// valid and paused (`hasPausedSubscription`). Never with subscriptions off.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn has_paused_subscription(&self) -> laravel::Result<bool> {
        if !Subscriptions::current().await?.enabled {
            return Ok(false);
        }

        let subscription = self.default_subscription().await?;

        Ok(subscription.is_some_and(|subscription| subscription.is_valid() && subscription.is_paused()))
    }

    /// No plan and no pause either (`isOnFreePlan`): what the offers and the free plan's mail go
    /// by, never `!has_pro_plan()`, which a paused subscriber also answers.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn is_on_free_plan(&self) -> laravel::Result<bool> {
        Ok(!self.has_pro_plan().await? && !self.has_paused_subscription().await?)
    }

    /// Whether the plan unlocks a feature: every gated one comes with the paid plan, but for the
    /// bank aggregator, which the latam price leaves out.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn can_use_feature(&self, feature: crate::enums::PlanFeature) -> laravel::Result<bool> {
        if !feature.requires_pro_plan() {
            return Ok(true);
        }

        if !self.has_pro_plan().await? {
            return Ok(false);
        }

        Ok(feature != crate::enums::PlanFeature::BankAggregator || !self.pays_latam_price().await?)
    }

    /// Whether the `default` subscription pays the regional latam price: `paysLatamPrice()`. Read off
    /// the price paid, never the tier offered. A tier Stripe can't tell counts as not latam, so a
    /// failed lookup never takes banks away from a standard payer.
    ///
    /// # Errors
    ///
    /// Fails when the subscription or the cache can't be read.
    pub async fn pays_latam_price(&self) -> laravel::Result<bool> {
        if !Subscriptions::current().await?.enabled {
            return Ok(false);
        }

        match self.default_subscription().await? {
            Some(subscription) if subscription.is_valid() => subscribed_plan::is_latam(self, &subscription).await,
            _ => Ok(false),
        }
    }

    /// Whether the user paid and stopped: `hasCanceledSubscription()`. Never with subscriptions off.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn has_canceled_subscription(&self) -> laravel::Result<bool> {
        if !Subscriptions::current().await?.enabled {
            return Ok(false);
        }

        Ok(self
            .default_subscription()
            .await?
            .is_some_and(|subscription| subscription.has_lapsed()))
    }

    /// Whether the paywall may offer the way down to the free plan, which disconnects the banks and
    /// revokes the AI consent: `canEscapeToFreePlan()`. Held back for the first hours after
    /// onboarding, and never inside a pause, which promised to keep the banks.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn can_escape_to_free_plan(&self) -> laravel::Result<bool> {
        let Some(onboarded_at) = self.onboarded_at else {
            return Ok(false);
        };
        let delay = SignedDuration::from_hours(Subscriptions::current().await?.free_plan_escape_delay_hours);

        Ok((onboarded_at + delay).is_past() && !self.has_paused_subscription().await?)
    }

    /// Which kind of paywall user this is, as recorded with a free-plan survey answer:
    /// `paywallGate()`. Anyone who paid and stopped is a former subscriber, whatever they still hold.
    ///
    /// # Errors
    ///
    /// Fails when the subscriptions, connections or consents can't be read.
    pub async fn paywall_gate(&self) -> laravel::Result<PaywallGate> {
        if self.has_canceled_subscription().await? {
            return Ok(PaywallGate::FormerSubscriber);
        }

        Ok(if self.has_paid_features_to_give_up().await? {
            PaywallGate::Hard
        } else {
            PaywallGate::Soft
        })
    }

    /// Whether the user is offered Standard once more, now that their first transactions are in:
    /// `isEligibleForSecondOffer()`. The paywall reached them before they had imported anything, they
    /// never paid, and it is offered once.
    ///
    /// Read on every page, so the cheap checks run first, and a user who already had transactions
    /// at the paywall is remembered as ruled out.
    ///
    /// # Errors
    ///
    /// Fails when a setting, the cache, the subscription or the transactions can't be read.
    pub async fn is_eligible_for_second_offer(&self) -> laravel::Result<bool> {
        let subscriptions = Subscriptions::current().await?;
        if !(subscriptions.second_offer && subscriptions.enabled) || self.second_offer_shown_at.is_some() {
            return Ok(false);
        }
        let Some(paywall_seen_at) = self.paywall_seen_at else {
            return Ok(false);
        };

        let subscription = self.default_subscription().await?;
        if subscription.is_some_and(|subscription| {
            subscription.grants_plan() || subscription.has_lapsed() || subscription.is_seeded()
        }) || self.is_shared_with_the_public().await?
        {
            return Ok(false);
        }

        let ruled_out = format!("second-offer:ruled-out:{}", self.id);
        if cache::has(&ruled_out).await? {
            return Ok(false);
        }

        let first_transaction_at = self
            .transactions()
            .filter(Transaction::without_estimates())
            .order_by(Transaction::created_at)
            .first()
            .await?
            .and_then(|transaction| transaction.created_at);

        match first_transaction_at {
            Some(first) if first <= paywall_seen_at => {
                cache::put(&ruled_out, true, SignedDuration::from_hours(30 * 24)).await?;

                Ok(false)
            }
            first => Ok(first.is_some()),
        }
    }

    /// Records that the second offer was put in front of the user, once: `markSecondOfferShown()`.
    ///
    /// # Errors
    ///
    /// Fails when the user can't be written.
    pub async fn mark_second_offer_shown(&mut self) -> laravel::Result<()> {
        if self.second_offer_shown_at.is_none() {
            update!(self {
                second_offer_shown_at: Some(laravel::now().timestamp())
            })
            .await?;
        }

        Ok(())
    }

    /// Cashier's `subscription('default')`: the newest `default` subscription.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn default_subscription(&self) -> laravel::Result<Option<Subscription>> {
        self.subscriptions()
            .filter(Subscription::r#type.eq("default"))
            .order_by(Subscription::created_at.desc())
            .first()
            .await
    }

    /// The subscription Stripe can still collect on, whatever its payment state:
    /// `collectableSubscription()`. A cancelled one issues no further invoices, so it doesn't count.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn collectable_subscription(&self) -> laravel::Result<Option<Subscription>> {
        Ok(self.default_subscription().await?.filter(Subscription::is_collectable))
    }

    /// The collectable subscription whose last charge failed, which deleting the account cancels on
    /// the spot: `unpaidSubscription()`. Always none with subscriptions off.
    ///
    /// # Errors
    ///
    /// Fails when a setting or the subscription can't be read.
    pub async fn unpaid_subscription(&self) -> laravel::Result<Option<Subscription>> {
        if !Subscriptions::current().await?.enabled {
            return Ok(None);
        }

        Ok(self
            .collectable_subscription()
            .await?
            .filter(|subscription| subscription::UNPAID_STATUSES.contains(&subscription.stripe_status.as_str())))
    }

    /// The failed invoice of the unpaid subscription that waits on the bank's confirmation (3D
    /// Secure), read off the rows the webhooks keep: `paymentAwaitingConfirmation()`.
    ///
    /// # Errors
    ///
    /// Fails when a setting, the subscription or the invoices can't be read.
    pub async fn payment_awaiting_confirmation(&self) -> laravel::Result<Option<FailedInvoice>> {
        let Some(subscription) = self.unpaid_subscription().await? else {
            return Ok(None);
        };

        FailedInvoice::query()
            .filter(
                FailedInvoice::open()
                    & FailedInvoice::awaiting_confirmation()
                    & FailedInvoice::stripe_subscription_id.eq(&subscription.stripe_id),
            )
            .order_by(FailedInvoice::action_required_at.desc())
            .first()
            .await
    }

    /// `hasPastDueSubscription()`: Stripe is still retrying the last charge of a plan the user keeps.
    ///
    /// # Errors
    ///
    /// Fails when a setting or the subscription can't be read.
    pub async fn has_past_due_subscription(&self) -> laravel::Result<bool> {
        Ok(Subscriptions::current().await?.enabled
            && self
                .default_subscription()
                .await?
                .is_some_and(|subscription| subscription.is_past_due() && !subscription.has_ended()))
    }

    /// Whether the user has a bank connected: `bankingConnections()->exists()`.
    ///
    /// # Errors
    ///
    /// Fails when the connections can't be read.
    pub async fn has_bank_connected(&self) -> laravel::Result<bool> {
        BankingConnection::query()
            .filter(BankingConnection::user_id.eq(self.id) & BankingConnection::not_deleted())
            .exists()
            .await
    }

    /// Whether the user is still being billed, on a trial or a collectable subscription:
    /// `hasActiveSubscriptionOrTrial()`.
    ///
    /// # Errors
    ///
    /// Fails when a setting or the subscription can't be read.
    pub async fn has_active_subscription_or_trial(&self) -> laravel::Result<bool> {
        if !Subscriptions::current().await?.enabled {
            return Ok(false);
        }

        if self.on_generic_trial() {
            return Ok(true);
        }

        Ok(self.collectable_subscription().await?.is_some())
    }

    /// Whether deleting the account has to wait until the user cancels a trial or a paid-up plan
    /// themselves: `mustCancelSubscriptionBeforeDeleting()`. An unpaid one is cancelled with it.
    ///
    /// # Errors
    ///
    /// Fails when a setting or the subscription can't be read.
    pub async fn must_cancel_subscription_before_deleting(&self) -> laravel::Result<bool> {
        Ok(self.unpaid_subscription().await?.is_none() && self.has_active_subscription_or_trial().await?)
    }

    /// Cashier's `onGenericTrial()`: a trial on the user, without a subscription.
    #[must_use]
    pub fn on_generic_trial(&self) -> bool {
        self.trial_ends_at.is_some_and(|ends| ends.is_future())
    }

    /// Whether the `default` subscription was seeded (demo, press, e2e) rather than made in Stripe:
    /// `hasSeededSubscription()`.
    ///
    /// # Errors
    ///
    /// Fails when the subscription can't be read.
    pub async fn has_seeded_subscription(&self) -> laravel::Result<bool> {
        Ok(self
            .default_subscription()
            .await?
            .is_some_and(|subscription| subscription.is_seeded()))
    }

    /// Whether the account must never be handed to Stripe: `cannotUseStripe()`. A seeded
    /// subscription's id is made up, and the shared accounts are told by their email too, for the
    /// time before their first seed.
    ///
    /// # Errors
    ///
    /// Fails when a setting or the subscription can't be read.
    pub async fn cannot_use_stripe(&self) -> laravel::Result<bool> {
        Ok(self.is_shared_with_the_public().await? || self.has_seeded_subscription().await?)
    }

    /// Whether this is the demo or the press account, whose credentials others know.
    ///
    /// # Errors
    ///
    /// Fails when a setting can't be read.
    pub async fn is_shared_with_the_public(&self) -> laravel::Result<bool> {
        let accounts = Accounts::current().await?;

        Ok(self.is_demo_account(&accounts) || self.is_press_account(&accounts))
    }

    /// Deletes the account, keeping the row: `markAsDeleted()`. The email gets a timestamp prefix
    /// so the address can sign up again, and the dashboards and widgets the user built go with it.
    ///
    /// # Errors
    ///
    /// Fails when the database can't be read or written.
    pub async fn mark_as_deleted(&mut self) -> laravel::Result<()> {
        if self.is_deleted() {
            return Ok(());
        }

        let email = self.deleted_email().await?;
        let id = self.id;
        db::transaction(async |_| {
            update!(self { email: email }).quietly().await?;
            WidgetDefinition::query()
                .filter(WidgetDefinition::user_id.eq(id))
                .delete()
                .await?;
            Dashboard::query().filter(Dashboard::user_id.eq(id)).delete().await?;
            update!(self {
                deleted_at: laravel::now().timestamp()
            })
            .await
        })
        .await
    }

    /// `20260422105124_jane@example.com`, or with the user's ID too when a deleted account already
    /// took that one in the same second.
    async fn deleted_email(&self) -> laravel::Result<String> {
        let timestamp = laravel::now().strftime("%Y%m%d%H%M%S").to_string();
        let candidate = format!("{timestamp}_{}", self.email);
        if !User::query().filter(User::email.eq(&candidate)).exists().await? {
            return Ok(candidate);
        }

        Ok(format!("{timestamp}_{}_{}", self.id, self.email))
    }

    /// Whether the user holds anything the paid plan gates: a bank connection, or an AI consent
    /// given alongside a subscription (a consent recorded by a checkout that was then abandoned
    /// ran nothing).
    ///
    /// # Errors
    ///
    /// Fails when the connections, consents or subscriptions can't be read.
    pub async fn has_paid_features_to_give_up(&self) -> laravel::Result<bool> {
        if self.banking_connections().exists().await? {
            return Ok(true);
        }

        Ok(self.has_active_ai_consent().await? && self.subscriptions().exists().await?)
    }

    /// Whether the user consents to the current version of the AI consent copy:
    /// `hasActiveAiConsent()`, for the finance scope (the only one there is).
    ///
    /// # Errors
    ///
    /// Fails when the consents can't be read.
    pub async fn has_active_ai_consent(&self) -> laravel::Result<bool> {
        self.ai_consents()
            .filter(AiConsent::active(AiConsent::SCOPE_FINANCE).await?)
            .exists()
            .await
    }

    /// Records the user's consent to the current copy, once: `recordAiConsent()`, which
    /// `firstOrCreate`s on scope, version and an unset `revoked_at`.
    ///
    /// # Errors
    ///
    /// Fails when the consents can't be read or written.
    pub async fn record_ai_consent(&self) -> laravel::Result<AiConsent> {
        AiConsent::first_or_create(
            AiConsent::user_id.eq(self.id) & AiConsent::active(AiConsent::SCOPE_FINANCE).await?,
            create!(AiConsent {
                accepted_at: laravel::now().timestamp(),
                ..
            }),
        )
        .await
    }

    /// Revokes every active consent: `revokeAiConsent()`.
    ///
    /// # Errors
    ///
    /// Fails when the consents can't be written.
    pub async fn revoke_ai_consent(&self) -> laravel::Result<()> {
        let active = AiConsent::user_id.eq(self.id) & AiConsent::active(AiConsent::SCOPE_FINANCE).await?;
        update!(AiConsent::query().filter(active) {
            revoked_at: Some(laravel::now().timestamp()),
        })
        .await?;

        Ok(())
    }

    /// Puts the AI consent prompt away for good, keeping the first time it was:
    /// `dismissAiConsentPrompt()`.
    ///
    /// # Errors
    ///
    /// Fails when the user can't be written.
    pub async fn dismiss_ai_consent_prompt(&mut self) -> laravel::Result<()> {
        if self.ai_consent_prompt_dismissed_at.is_none() {
            update!(self {
                ai_consent_prompt_dismissed_at: Some(laravel::now().timestamp())
            })
            .await?;
        }

        Ok(())
    }

    /// Whether the paywall holds off for now: it asks only once there is data to pay for, and the
    /// user has no transactions yet. Onboarding estimates don't count.
    ///
    /// # Errors
    ///
    /// Fails when the transactions can't be read.
    pub async fn has_nothing_to_pay_for_yet(&self) -> laravel::Result<bool> {
        let subscriptions = Subscriptions::current().await?;
        if !(subscriptions.second_offer && subscriptions.enabled) {
            return Ok(false);
        }

        Ok(!self
            .transactions()
            .filter(Transaction::without_estimates())
            .exists()
            .await?)
    }

    /// Every space the user can open, the ones they own and the ones they were invited into, with
    /// the personal space first.
    pub async fn accessible_spaces(&self) -> laravel::Result<Vec<Space>> {
        let memberships = db::table("space_user")
            .select(["space_id"])
            .filter(col("user_id").eq(self.id));

        Space::query()
            .filter(Space::owner_id.eq(self.id) | Space::id.is_in(memberships))
            .order_by(Space::personal.desc())
            .order_by(Space::name)
            .get()
            .await
    }

    /// Makes sure the user owns a personal space and points at it, creating it when missing.
    pub async fn provision_personal_space(&mut self) -> laravel::Result<Space> {
        let space = Space::first_or_create(
            Space::owner_id.eq(self.id) & Space::personal.eq(true),
            create!(Space { name: "Personal", .. }),
        )
        .await?;

        if self.current_space_id.is_none() {
            update!(self {
                current_space_id: space.id
            })
            .quietly()
            .await?;
        }

        Ok(space)
    }

    /// The space the user is working in. When the pointer is missing, or names a space the user
    /// can no longer open (a revoked membership, a lapsed Business plan), it falls back to the
    /// personal space and repairs the pointer.
    ///
    /// The PHP model memoizes the result for the request; this queries every time.
    pub async fn active_space(&mut self) -> laravel::Result<Space> {
        let current = match self.current_space_id {
            Some(id) => Space::find(id).await?,
            None => None,
        };

        if let Some(space) = current
            && space.has_member(self).await?
        {
            return Ok(space);
        }

        let space = self.provision_personal_space().await?;

        if self.current_space_id != Some(space.id) {
            update!(self {
                current_space_id: space.id
            })
            .quietly()
            .await?;
        }

        Ok(space)
    }
}

impl SoftDeletes for User {
    const DELETED_AT: Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl ReceivesMail for User {
    /// The address mail goes to, trimmed: `routeNotificationForMail`. `None` for a deleted user,
    /// or an address PHP's `FILTER_VALIDATE_EMAIL` refuses.
    ///
    /// The PHP method also returns `null` for a suppressed address. That needs a query this sync
    /// method can't run, so the default mailer drops such an address when it sends
    /// (`mail::transport::Guarded`), as PHP's `DropSuppressedRecipients` does too.
    fn mail_address(&self) -> Option<Address> {
        if self.is_deleted() {
            return None;
        }

        let email = self.email.trim();

        if !crate::support::email::is_valid(email) {
            tracing::warn!(user_id = %self.id, "Skipping mail notification: invalid recipient email");

            return None;
        }

        Some(Address::new(email))
    }
}

/// Every new user gets a personal space and points at it, whoever created the user. It runs
/// inside the create, so a user is never left without one; the model the create returned still
/// has no `current_space_id` until it is refreshed.
// @parity listener:closure:eloquent.created: App\Models\User@app/Models/User.php
// @parity observer:App\Models\User::created
#[listener(at_dispatch)]
pub async fn provision_personal_space(event: Event<Created<User>>) -> laravel::Result<()> {
    event.model.clone().provision_personal_space().await?;

    Ok(())
}

/// `Database\Factories\UserFactory`: a verified user with two-factor columns filled, as the PHP
/// factory leaves them (plain random strings, not encrypted secrets).
#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            currency_code: "USD",
            email_verified_at: laravel::now().timestamp(),
            password: "password",
            remember_token: RememberToken::from(fake.alphanumeric(10)),
            two_factor_secret: fake.alphanumeric(10),
            two_factor_recovery_codes: fake.alphanumeric(10),
            two_factor_confirmed_at: laravel::now().timestamp(),
        })
    }

    #[must_use]
    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }

    #[must_use]
    pub fn without_two_factor(self) -> Self {
        self.state(|user, _| {
            user.two_factor_secret(None::<String>)
                .two_factor_recovery_codes(None::<String>)
                .two_factor_confirmed_at(None::<Timestamp>)
        })
    }

    /// A user through onboarding, with the region `SetLocale` would have pinned on their first
    /// request, so tests don't pay for that one-time write.
    #[must_use]
    pub fn onboarded(self) -> Self {
        self.state(|user, _| {
            user.onboarded_at(laravel::now().timestamp())
                .locale("en")
                .format_locale("en-US")
        })
    }

    #[must_use]
    pub fn not_onboarded(self) -> Self {
        self.state(|user, _| user.onboarded_at(None::<Timestamp>))
    }

    #[must_use]
    pub fn paywall_seen(self) -> Self {
        self.state(|user, _| user.paywall_seen_at(laravel::now().timestamp()))
    }

    /// A user with a `default` subscription in `status` (`active` in PHP's argument-less form).
    #[must_use]
    pub fn subscribed(self, status: &str) -> Self {
        let status = status.to_owned();
        self.with_subscription(move |subscription| subscription.stripe_status(&status))
    }

    /// A user who paid, canceled, and whose subscription has already ended.
    #[must_use]
    pub fn former_subscriber(self) -> Self {
        self.with_subscription(|subscription| {
            subscription
                .stripe_status(subscription::stripe_status::CANCELED)
                .ends_at(laravel::now().minus(1.days()).timestamp())
        })
    }

    fn with_subscription(
        self,
        attributes: impl Fn(SubscriptionCreate) -> SubscriptionCreate + Send + Sync + 'static,
    ) -> Self {
        let attributes = std::sync::Arc::new(attributes);
        self.after_creating(move |user| {
            let attributes = attributes.clone();
            async move {
                let stripe_id = format!("sub_factory_{}", laravel::str::random(10));
                let subscription = Subscription::create()
                    .user(&user)
                    .r#type("default")
                    .stripe_id(stripe_id)
                    .stripe_price("price_factory");
                attributes(subscription).await?;

                Ok(())
            }
        })
    }
}
