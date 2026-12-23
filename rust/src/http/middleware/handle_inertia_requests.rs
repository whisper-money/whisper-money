use std::sync::OnceLock;

use laravel::http::Method;
use laravel::inertia::{self, Props, RootPage, props};
use laravel::prelude::*;
use laravel::view::{Html, ViewData, view};
use serde_json::{Value, json};

use crate::config::accounts::Accounts;
use crate::config::assets::Assets;
use crate::config::services::Services;
use crate::config::subscriptions::Subscriptions;
use crate::http::current_user;
use crate::http::middleware::appearance::{DEFAULT_CHART_COLOR_SCHEME, appearance, chart_color_scheme};
use crate::http::middleware::language::current_language;
use crate::http::middleware::shared_collections::SharedCollections;
use crate::http::middleware::shared_queries;
use crate::locale::{self, TranslationFile, Translations};
use crate::models::{Subscription, Transaction, User, UserSetting, php_date};
use crate::services::achievements::{catalog, challenges};
use crate::services::ai::gate;
use crate::services::user_collection_versions::CollectionVersions;
use crate::services::{notification_feed, subscribed_plan, trial_ending_banner};
use crate::{currencies, features, parity, pricing};

/// The cookie the sidebar's toggle writes (unencrypted, see `src/app.rs`).
pub const SIDEBAR_COOKIE: &str = "sidebar_state";

/// The props shared with every page, read on every request: `App\Http\Middleware\HandleInertiaRequests`.
pub struct HandleInertiaRequests;

/// The session keys a redirect flashes for the next page.
const FLASH_KEYS: &[&str] = &[
    "success",
    "error",
    "saved_automation_rule_id",
    "saved_automation_rule_token",
    crate::http::handlers::onboarding::import_link::FLASH_KEY,
];

impl inertia::Middleware for HandleInertiaRequests {
    fn version(&self) -> Option<String> {
        Some(asset_version())
    }

    /// The root view lives in `rust/resources/views`: the PHP app keeps `resources/views` for Blade.
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        let mut data = ViewData::new();
        for (key, value) in page.view_data() {
            data.insert(key.as_str(), value);
        }
        data.insert("page", page.page());
        data.insert("app_name", &laravel::config().app.name);
        data.insert("language", current_language());
        data.insert("appearance", appearance());
        data.insert("chart_color_scheme", chart_color_scheme());

        view("rust::app", data)
            .with_html("inertia", page.body())
            .with_html("inertia_head", page.head())
            .render()
    }

    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user = current_user(request).await?;
        let session = request.session()?;
        let accounts = Accounts::current().await?;
        let subscriptions = Subscriptions::current().await?;
        let services = Services::current().await?;
        let ai_import_mapping_enabled = match &user {
            Some(user) => gate::import_mapping_allows(user).await?,
            None => false,
        };
        let config = laravel::config();
        let language = current_language();

        let flash: serde_json::Map<String, Value> = FLASH_KEYS
            .iter()
            .map(|key| ((*key).to_owned(), session.get::<Value>(key).unwrap_or(Value::Null)))
            .collect();
        let name: String = parity::config("app.name", || config.app.name.clone()).await?;
        let url: String = parity::config("app.url", || config.app.url.clone()).await?;
        let chart_settings = match &user {
            Some(user) => UserSetting::first_where(UserSetting::user_id.eq(user.id)).await?,
            None => None,
        };
        let format_locale = user.as_ref().map_or_else(
            || locale::format_locale_from_header(request.header("accept-language"), Some(&language)),
            User::formatting_locale,
        );
        let wants_demo = request.query::<DemoQuery>().await?.demo.as_deref() == Some("1")
            || user
                .as_ref()
                .is_some_and(|user| user.is_restricted_demo_account(&accounts));
        let sidebar_open = request.cookie(SIDEBAR_COOKIE).is_none_or(|state| state == "true");
        let is_settings_page = request.path() == "/settings" || request.path().starts_with("/settings/");
        let is_subscription_flow = request.path() == "/subscribe" || request.path().starts_with("/subscribe/");
        let translations = Translations::of(&language);
        let collection_versions = match &user {
            Some(user) if renders_page(request) => Some(CollectionVersions::of(user.id).await?),
            _ => None,
        };
        let shows_second_offer = match &user {
            Some(user) if renders_page(request) && user.is_onboarded() && !is_subscription_flow => {
                user.is_eligible_for_second_offer().await?
            }
            _ => false,
        };
        let collections = SharedCollections::of(user.as_ref(), collection_versions.as_ref());

        Ok(props! {
            flash => flash,
            name => name,
            appUrl => url,
            version => app_version(),
            auth => auth(user.as_ref(), &accounts, &subscriptions).await?,
            subscriptionPaymentIssue => {
                let payer = user.clone();
                inertia::lazy(async move || match payer {
                    Some(user) => payment_issue(&user).await,
                    None => Ok(Value::Null),
                })
            },
            demoEnabled => accounts.demo_enabled,
            openBankingEnabled => services.open_banking_enabled,
            demoCredentials => (accounts.demo_enabled && wants_demo)
                .then(|| json!({ "email": accounts.demo_email, "password": accounts.demo_password })),
            subscriptionsEnabled => subscriptions.enabled,
            showSecondOffer => shows_second_offer,
            secondOfferBacklog => {
                let reader = user.clone().filter(|_| shows_second_offer);
                inertia::lazy(async move || match reader {
                    Some(user) => uncategorized_backlog(&user).await,
                    None => Ok(Value::Null),
                })
            },
            trialEndingBanner => {
                // For the app shell only: the subscription screens and onboarding draw none.
                let reader = user.clone().filter(|user| user.is_onboarded() && !is_subscription_flow);
                inertia::lazy(async move || match reader {
                    Some(user) => trial_ending_banner::shown_to(&user).await.map(Value::from),
                    None => Ok(Value::Null),
                })
            },
            aiCategorizationUpsellRate => services.ai_categorization_upsell_rate,
            aiImportMappingEnabled => ai_import_mapping_enabled,
            pricing => pricing(user.as_ref(), &subscriptions),
            chartColorScheme => chart_settings.as_ref().map_or(DEFAULT_CHART_COLOR_SCHEME, |settings| settings.chart_color_scheme.as_str()),
            includeLoansInNetWorthChart => chart_settings.as_ref().is_some_and(|settings| settings.include_loans_in_net_worth_chart),
            includeRealEstateInNetWorthChart => chart_settings.as_ref().is_some_and(|settings| settings.include_real_estate_in_net_worth_chart),
            sidebarOpen => sidebar_open,
            features => features(user.as_ref(), &accounts, is_settings_page).await?,
            notifications => {
                // Null for readers still onboarding, so the frontend has one thing to check.
                let reader = user.clone().filter(User::is_onboarded);
                inertia::lazy(async move || match reader {
                    Some(user) => notification_feed::for_bell(&user).await,
                    None => Ok(Value::Null),
                })
            },
            achievements => user
                .as_ref()
                .filter(|_| !is_subscription_flow)
                .map(|user| json!({ "unlocked": user.achievements_count, "total": catalog::ALL.len() })),
            challenges => {
                let challenger = user.clone().filter(|user| user.onboarded_at.is_some() && !is_subscription_flow);
                inertia::lazy(async move || match challenger {
                    Some(user) => challenges::for_user(&user).await,
                    None => Ok(Value::Null),
                })
            },
            bankConnectionIssues => collections.bank_connection_issues,
            bankingConnections => collections.banking_connections,
            accounts => collections.accounts,
            categories => collections.categories,
            banks => collections.banks,
            automationRules => collections.automation_rules,
            labels => collections.labels,
            showHeaderAddTransaction => show_header_add_transaction(user.as_ref()),
            locale => format_locale,
            translations => translations_prop(&language),
            currencies => json!({
                "profile": currencies::primary_options(&translations),
                "accounts": currencies::account_options(&translations),
                "decimals": currencies::decimals(),
            }),
            formatLocales => locale::FORMAT_LOCALES,
        })
    }
}

/// Whether the request is a page visit, the only one whose lists the client keeps: PHP works the
/// collection fingerprints out when a page is built, after the handler ran, but the shared props
/// are built before it here. A JSON endpoint skips the query, and a write (whose redirect builds
/// no page, or whose page would carry the fingerprint from before the write) sends the lists as
/// plain props instead, always fresh.
fn renders_page(request: &Request) -> bool {
    matches!(*request.method(), Method::GET | Method::HEAD) && !request.expects_json()
}

/// What the payment banner asks for: confirming a payment the bank holds for 3D Secure, which no
/// retry and no new card would fix, or else a new payment method for a declined one.
async fn payment_issue(user: &User) -> laravel::Result<Value> {
    if let Some(url) = user
        .payment_awaiting_confirmation()
        .await?
        .and_then(|invoice| invoice.confirmation_url(None))
    {
        return Ok(json!({ "status": "requires_action", "action_url": url }));
    }

    Ok(if user.has_past_due_subscription().await? {
        json!({
            "status": "past_due",
            "action_url": laravel::url::to("/settings/billing/portal?flow=payment_method_update"),
        })
    } else {
        Value::Null
    })
}

#[laravel::query]
struct DemoQuery {
    demo: Option<String>,
}

/// The asset version as Inertia's PHP middleware works it out, so that a client the PHP app served
/// keeps its page on Rust: an xxh128 hash of `app.asset_url` when set, otherwise of the Vite (or
/// Mix) manifest, otherwise empty. Laravel for Rust's default hashes the manifest with FNV-1a.
fn asset_version() -> String {
    let config = laravel::config();
    let asset_url = &config.section::<Assets>().url;
    if !asset_url.is_empty() {
        return xxh128(asset_url.as_bytes());
    }

    ["build/manifest.json", "mix-manifest.json"]
        .into_iter()
        .find_map(|manifest| std::fs::read(config.app.public_path(manifest)).ok())
        .map(|contents| xxh128(&contents))
        .unwrap_or_default()
}

/// PHP's `hash('xxh128', …)`: the canonical, big-endian hex digest.
fn xxh128(bytes: &[u8]) -> String {
    format!("{:032x}", twox_hash::XxHash3_128::oneshot(bytes))
}

/// The `version` of the root `package.json`, as `config('app.version')` reads it.
fn app_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();

    VERSION.get_or_init(|| {
        std::fs::read_to_string(laravel::config().app.base_path.join("package.json"))
            .ok()
            .and_then(|contents| serde_json::from_str::<Value>(&contents).ok())
            .and_then(|package| package.get("version")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| "0.0.0".to_owned())
    })
}

/// The user and what their plan and account let them do. With subscriptions off, every user has
/// the plan.
async fn auth(user: Option<&User>, accounts: &Accounts, subscriptions: &Subscriptions) -> laravel::Result<Value> {
    let subscription = match user {
        Some(user) if subscriptions.enabled => user.default_subscription().await?.filter(Subscription::is_valid),
        _ => None,
    };
    let paused = subscription.as_ref().filter(|subscription| subscription.is_paused());
    let bank_aggregator_locked = match (user, &subscription) {
        (Some(user), Some(subscription)) => subscribed_plan::is_latam(user, subscription).await?,
        _ => false,
    };

    Ok(json!({
        "user": user,
        "hasProPlan": user.is_some()
            && (!subscriptions.enabled || subscription.as_ref().is_some_and(Subscription::grants_plan)),
        "pausedSubscription": paused
            .map(|paused| json!({ "resumesAt": paused.pause_resumes_at.map(php_date::iso8601) })),
        "bankAggregatorLocked": bank_aggregator_locked,
        "isDemoAccount": user.is_some_and(|user| user.is_restricted_demo_account(accounts)),
        "isSharedAccount": user.is_some_and(|user| user.is_restricted_shared_account(accounts)),
        "isAdmin": user.is_some_and(|user| user.is_admin(accounts)),
    }))
}

/// What the second offer argues with: how many of the user's movements still have no category,
/// and the three latest of them.
async fn uncategorized_backlog(user: &User) -> laravel::Result<Value> {
    let uncategorized = || user.transactions().filter(Transaction::pending_ai_categorization());
    let recent: Vec<Transaction> = uncategorized()
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::created_at.desc())
        .limit(3)
        .get()
        .await?;

    Ok(json!({
        "count": uncategorized().count().await?,
        "recent": recent
            .iter()
            .map(|transaction| json!({
                "id": transaction.id,
                "description": transaction.description,
                "amount": transaction.amount,
                "currency_code": transaction.currency_code,
            }))
            .collect::<Vec<_>>(),
    }))
}

/// The plans the pricing screens quote, and the regional price while it is offered: a user's tier
/// was fixed at signup, and an anonymous visitor is placed by the browser's timezone.
fn pricing(user: Option<&User>, subscriptions: &Subscriptions) -> Value {
    let mut pricing = json!({
        "plans": pricing::plans(pricing::DEFAULT_TIER),
        "defaultPlan": subscriptions.default_plan,
        "bestValuePlan": "yearly",
        "promo": {
            "enabled": subscriptions.promo_enabled,
            "code": "FOUNDER",
            "description": "80% off your first period",
            "badge": "Founder Promotion",
        },
        "currency": subscriptions.currency.to_uppercase(),
        "secondOfferDiscount": pricing::second_offer_discount(subscriptions),
    });

    if subscriptions.latam_pricing {
        pricing["latam"] = json!({
            "plans": pricing::latam_plans(),
            "timezones": user.is_none().then(pricing::latam_timezones),
        });
        pricing["offeredTier"] =
            json!(user.map(|user| pricing::offered_tier(subscriptions, user.price_arm.as_deref())));
    }

    pricing
}

/// The feature flags: the user's Pennant flags, as stored or resolved (and stored) on this first
/// read. A guest reads every flag as off without a lookup. `fullImportSettings` costs a query
/// once the import window is closed, so only Settings pages pay for it, and every page behind the
/// Forecast flag, whose user menu lists the Settings pages.
async fn features(user: Option<&User>, accounts: &Accounts, is_settings_page: bool) -> laravel::Result<Value> {
    let Some(user) = user else {
        return Ok(json!({
            "cashflow": true,
            "fullImport": false,
            "fullImportSettings": false,
            "forecast": false,
            "recurringInTransactions": false,
        }));
    };

    let forecast = user.features().active(features::forecast).await?;
    let recurring_in_transactions = user
        .features()
        .active(features::recurring_charges_in_transactions)
        .await?;
    let full_import_settings = (is_settings_page || forecast) && user.can_see_full_import_settings(accounts).await?;

    Ok(json!({
        "cashflow": true,
        "fullImport": user.can_use_full_import(accounts).await?,
        "fullImportSettings": full_import_settings,
        "forecast": forecast,
        "recurringInTransactions": recurring_in_transactions,
    }))
}

/// Resolved once and kept by the client for an hour, keyed by the user: the client keeps once
/// props across a login, and a guest's `false` must not hide the button from the user after it.
/// Shown to an onboarded user who types their transactions in, and has somewhere to type them.
fn show_header_add_transaction(user: Option<&User>) -> inertia::Prop {
    let key = format!(
        "showHeaderAddTransaction:{}",
        user.map_or_else(|| "guest".to_owned(), |user| user.id.to_string())
    );
    let onboarded_user = user.filter(|user| user.onboarded_at.is_some()).map(|user| user.id);

    inertia::once(async move || -> laravel::Result<bool> {
        let Some(user_id) = onboarded_user else {
            return Ok(false);
        };

        Ok(shared_queries::adds_transactions_by_hand(user_id).await?
            && shared_queries::has_ledger_account(user_id).await?)
    })
    .once_as(key)
    .until(laravel::time::SignedDuration::from_hours(1))
}

/// `App::setLocale($language)` in a controller, for a page whose language its URL pins: the page
/// is written in it, and so is the `translations` prop, which PHP resolves after the controller ran
/// (the rest of the shared props were read before, in the visitor's own language).
///
/// # Errors
///
/// Fails outside Inertia's middleware.
pub fn pin_language(language: &str) -> laravel::Result<()> {
    super::language::set_current_language(language);
    inertia::share("translations", translations_prop(language))
}

/// Every translation of the language, as a once prop: the client keeps it between visits, and
/// the key moves with the language and the file's last change, so new copy is sent down again.
fn translations_prop(language: &str) -> inertia::Prop {
    let file = TranslationFile::of(language);
    let key = format!("translations:{}:{}", file.language, file.modified_at);

    inertia::once(async move || Value::Object((*file.lines()).clone())).once_as(key)
}
