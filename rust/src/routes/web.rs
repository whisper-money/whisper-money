use laravel::cookie::EncryptCookies;
use laravel::http::middleware::{PreventRequestForgery, Timeout, ValidateSignature};
use laravel::http::{Method, MiddlewareGroup};
use laravel::prelude::*;
use laravel::session::StartSession;

use crate::http::handlers::auth::{
    confirmed_two_factor_authentication, email_verification, new_password, password_confirmation, password_reset_link,
    recovery_codes, registration, session, two_factor_authentication, two_factor_challenge, two_factor_qr_code,
    two_factor_secret_key,
};
use crate::http::handlers::{
    account_balances, accounts, achievements, admin, ai, budgets, cashflow, category_monthly_breakdown,
    converted_amounts, dashboard, documentation, email_unsubscribe, exchange_rate, forecast, full_imports,
    import_configs, import_data, integration_requests, marketing, monthly_summaries, newsletter_opens, notifications,
    oauth, onboarding, open_banking, pages, planning, saved_filters, savings_goals, settings, sitemap, stripe_payment,
    stripe_webhook, subscribe, transaction_sync, transactions, trial_banner_dismissal, uncategorized_prompt, widgets,
};
use crate::http::middleware::{
    HandleInertiaRequests, Throttle, accept_legacy_remember_cookie, authenticate, bind_personal_access_token,
    block_demo, block_shared, block_shared_account_hijacks, deny_framing, ensure_email_is_verified,
    ensure_forecast_is_active, ensure_onboarding_complete, ensure_open_banking_configured, ensure_user_is_admin,
    ensure_user_is_subscribed, handle_appearance, hide_deleted_accounts, hide_deleted_automation_rules,
    hide_deleted_banking_connections, hide_deleted_budgets, hide_deleted_categories, hide_deleted_labels,
    hide_deleted_savings_goals, hide_deleted_transactions, redirect_if_authenticated, require_password, run_to_the_end,
    set_locale, set_sentry_user, sync_banks_on_app_open, throttle_import_column_suggestions, throttle_login,
    throttle_onboarding_import_link, throttle_password_confirmation, throttle_transaction_export, throttle_two_factor,
    throttle_widget_errors, throttle_widget_state, track_last_active_at,
};

/// The middleware every page of the app itself sits behind, `['auth', 'verified', 'onboarded',
/// 'subscribed']`: signed in, with a verified address, past the onboarding and the paywall.
pub fn app() -> MiddlewareGroup {
    MiddlewareGroup::new()
        .with(authenticate)
        .with(ensure_email_is_verified)
        .with(ensure_onboarding_complete)
        .with(ensure_user_is_subscribed)
}

pub fn routes(route: &mut Router) {
    route.get("/", pages::home);
    route.get("/.well-known/openai-apps-challenge", pages::openai_apps_challenge);
    route.get("/design-system", pages::design_system);
    route.get("/offline", pages::offline);
    route.get("/privacy", pages::privacy);
    route.get("/terms", pages::terms);
    route.get("/robots.txt", pages::robots);
    route.get("/documentation.md", documentation::index_markdown);
    route.get("/documentation", documentation::index);
    route.get("/documentation/{*slug}", documentation::page);
    route.get("/sitemap.xml", sitemap::index);
    route.get("/llms.txt", marketing::llms);
    route.get("/index.md", marketing::landing_markdown);
    route.get("/index.es.md", marketing::landing_markdown_es);
    route.get("/compare/{*slug}", marketing::compare);
    route.get("/comparativa/{*slug}", marketing::comparativa);
    route.get("/integrations", marketing::integrations);
    route.get("/integrations.md", marketing::integrations_markdown);
    route.get("/integraciones", marketing::integraciones);
    route.get("/integraciones.md", marketing::integraciones_markdown);
    // Outside the gates below, so a guest gets the `405` or the `404` too: see `other_method`.
    route.on(
        &[Method::POST, Method::PATCH],
        "/forecast/recurring-charges/{key}",
        forecast::recurring_charges::other_method,
    );
    // The other methods on the fixed paths beside `{key}`: since 0.4 the router matches by
    // method, so without these a `GET …/kinds` would reach the `{key}` route instead of getting a
    // `405`.
    route.on(
        &[Method::GET, Method::POST, Method::PATCH, Method::DELETE],
        "/forecast/recurring-charges/kinds",
        forecast::recurring_charges::method_not_allowed,
    );
    route.on(
        &[Method::GET, Method::PUT, Method::PATCH, Method::DELETE],
        "/forecast/recurring-charges/views",
        forecast::recurring_charges::method_not_allowed,
    );
    route.on(
        &[Method::GET, Method::PUT, Method::PATCH, Method::DELETE],
        "/forecast/recurring-charges/links",
        forecast::recurring_charges::method_not_allowed,
    );
    route.on(
        &[Method::GET, Method::PUT, Method::PATCH, Method::DELETE],
        "/forecast/recurring-charges/rejections",
        forecast::recurring_charges::method_not_allowed,
    );
    route.on(
        &[Method::GET, Method::PUT, Method::PATCH, Method::DELETE],
        "/forecast/recurring-charges/preview",
        forecast::recurring_charges::method_not_allowed,
    );

    route.middleware(redirect_if_authenticated).group(|route| {
        route.get("/login", session::create);
        route.post("/login", session::store).middleware(throttle_login);
        route.get("/register", registration::create);
        route.post("/register", registration::store);
        route.get("/forgot-password", password_reset_link::create);
        route.post("/forgot-password", password_reset_link::store);
        route.get("/reset-password/{token}", new_password::create);
        route.post("/reset-password", new_password::store);
        route.get("/two-factor-challenge", two_factor_challenge::create);
        route
            .post("/two-factor-challenge", two_factor_challenge::store)
            .middleware(throttle_two_factor);
    });

    route.middleware(authenticate).group(|route| {
        route.post("/logout", session::destroy);

        route.get("/email/verify", email_verification::notice);
        route
            .get("/email/verify/{id}/{hash}", email_verification::verify)
            .middleware(ValidateSignature)
            .middleware(Throttle::per_minute(6));
        route
            .post("/email/verification-notification", email_verification::store)
            .middleware(Throttle::per_minute(6));

        route.get("/user/confirm-password", password_confirmation::create);
        route.post("/user/confirm-password", password_confirmation::store);
        route.get("/user/confirmed-password-status", password_confirmation::show);

        route.any("/settings", settings::appearance::index);
        route.any("/settings/budgets", budgets::from_settings);
        route.get("/settings/appearance", settings::appearance::edit);
        route.get("/settings/account", settings::profile::account);
        route.get("/settings/profile", settings::profile::edit);
        route
            .patch("/settings/profile", settings::profile::update)
            .middleware(throttle_password_confirmation)
            .middleware(block_shared);
        route
            .delete("/settings/profile", settings::profile::destroy)
            .middleware(run_to_the_end)
            .middleware(block_shared);
        route.get("/settings/delete-account", settings::profile::delete_account);
        route.patch("/settings/timezone", settings::timezone::update);
        route.get("/settings/password", settings::password::edit);
        route
            .put("/settings/password", settings::password::update)
            .middleware(Throttle::per_minute(6))
            .middleware(block_shared);
        route.get("/settings/notifications", settings::notifications::index);
        route.patch("/settings/notifications", settings::notifications::update);
        route
            .patch(
                "/settings/notifications/budgets/{budget}",
                settings::notifications::update_budget,
            )
            .middleware(hide_deleted_budgets);
        route
            .patch(
                "/settings/notifications/savings-goals/{savings_goal}",
                settings::notifications::update_savings_goal,
            )
            .middleware(hide_deleted_savings_goals);
        route.patch("/settings/chart-color-scheme", settings::chart_color_scheme::update);
        route.patch(
            "/settings/net-worth-chart-loan-preference",
            settings::net_worth_chart_loan_preference::update,
        );
        route.patch(
            "/settings/net-worth-chart-real-estate-preference",
            settings::net_worth_chart_real_estate_preference::update,
        );

        route.get("/settings/billing", settings::billing::show);
        route
            .get("/settings/billing/portal", settings::billing::portal::show)
            .middleware(run_to_the_end);
        route
            .post(
                "/settings/billing/cancel-unpaid",
                settings::billing::unpaid_subscription::destroy,
            )
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_shared);
        route
            .post("/settings/billing/resume", settings::billing::resumption::store)
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_demo)
            .middleware(block_shared);
        route
            .post("/settings/billing/pause/resume", settings::billing::pause::destroy)
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_demo)
            .middleware(block_shared);
        route
            .delete(
                "/settings/billing/monthly-switch",
                settings::billing::monthly_switch::destroy,
            )
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_demo)
            .middleware(block_shared);
        route
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(10))
            .middleware(block_demo)
            .middleware(block_shared)
            .prefix("/settings/billing/cancellation")
            .group(|route| {
                use settings::billing::cancellation;

                route.post("/", cancellation::store);
                route.post("/{answer}/retention-coupon", cancellation::retention_coupon::store);
                route.post("/{answer}/switch-to-yearly", cancellation::yearly_plan::store);
                route.post("/{answer}/switch-to-monthly", cancellation::monthly_plan::store);
                route.post("/{answer}/pause", cancellation::pause::store);
                route.post("/{answer}/extend-trial", cancellation::trial_extension::store);
                route.post("/{answer}/cancel", cancellation::confirmation::store);
            });
        route
            .post(
                "/settings/billing/swap-to-standard",
                settings::billing::standard_plan::store,
            )
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_demo)
            .middleware(block_shared);

        route.get(
            "/settings/billing/extend-trial",
            settings::billing::trial_extension::show,
        );
        route
            .post(
                "/settings/billing/extend-trial",
                settings::billing::trial_extension::store,
            )
            .middleware(run_to_the_end)
            .middleware(Throttle::per_minute(6))
            .middleware(block_demo)
            .middleware(block_shared);

        route.get("/settings/accounts", settings::accounts::index);
        route.post("/settings/accounts", settings::accounts::store);
        route.middleware(hide_deleted_accounts).group(|route| {
            route.patch("/settings/accounts/{account}", settings::accounts::update);
            route.delete("/settings/accounts/{account}", settings::accounts::destroy);
        });
        route.get("/settings/banks", settings::banks::index);
        route.post("/settings/banks", settings::banks::store);
        // Not behind onboarding, like the rest of Settings: the handler decides who sees it.
        route.get("/settings/import", settings::full_import::index);
        route.get("/settings/import/new", settings::full_import::create);
        route
            .delete("/settings/import/{import}", settings::full_import::destroy)
            .middleware(block_shared);

        route.get("/settings/connections", open_banking::connections::index);
        route.middleware(hide_deleted_banking_connections).group(|route| {
            route.post(
                "/settings/connections/{connection}/sync",
                open_banking::connections::sync,
            );
            route.patch(
                "/settings/connections/{connection}/credentials",
                open_banking::connections::update_credentials,
            );
            route.delete("/settings/connections/{connection}", open_banking::connections::destroy);
        });

        route.middleware(require_password).group(|route| {
            route.post("/user/two-factor-authentication", two_factor_authentication::store);
            route.delete("/user/two-factor-authentication", two_factor_authentication::destroy);
            route.post(
                "/user/confirmed-two-factor-authentication",
                confirmed_two_factor_authentication::store,
            );
            route.get("/user/two-factor-qr-code", two_factor_qr_code::show);
            route.get("/user/two-factor-secret-key", two_factor_secret_key::show);
            route.get("/user/two-factor-recovery-codes", recovery_codes::index);
            route.post("/user/two-factor-recovery-codes", recovery_codes::store);
            route.get("/settings/two-factor", settings::two_factor::show);
        });

        // Only `block_demo` on the AI Connector: the press account is meant to hand out MCP tokens,
        // and the demo account is refused by the tools themselves anyway.
        route
            .get("/settings/mcp", settings::mcp_tokens::index)
            .middleware(deny_framing);
        route
            .post("/settings/mcp/tokens", settings::mcp_tokens::store)
            .middleware(throttle_password_confirmation)
            .middleware(block_demo);
        route
            .post(
                "/settings/mcp/tokens/{personal_access_token}/rotate",
                settings::mcp_tokens::rotate,
            )
            .middleware(throttle_password_confirmation)
            .middleware(bind_personal_access_token)
            .middleware(block_demo);
        route
            .delete(
                "/settings/mcp/tokens/{personal_access_token}",
                settings::mcp_tokens::destroy,
            )
            .middleware(bind_personal_access_token)
            .middleware(block_demo);
        route
            .delete("/settings/mcp/apps/{client}", settings::mcp_tokens::destroy_app)
            .middleware(block_demo);

        // `block_shared`: the API refuses both shared accounts, so neither may hold an API token.
        route
            .get("/settings/api", settings::api_tokens::index)
            .middleware(deny_framing);
        route
            .post("/settings/api/tokens", settings::api_tokens::store)
            .middleware(throttle_password_confirmation)
            .middleware(block_shared);
        route
            .post(
                "/settings/api/tokens/{personal_access_token}/rotate",
                settings::api_tokens::rotate,
            )
            .middleware(throttle_password_confirmation)
            .middleware(bind_personal_access_token)
            .middleware(block_shared);
        route
            .delete(
                "/settings/api/tokens/{personal_access_token}",
                settings::api_tokens::destroy,
            )
            .middleware(bind_personal_access_token)
            .middleware(block_shared);
        route
            .delete("/settings/api/apps/{client}", settings::api_tokens::destroy_app)
            .middleware(block_shared);

        route.get("/settings/categories", settings::categories::index);
        route.post("/settings/categories", settings::categories::store);
        route.middleware(hide_deleted_categories).group(|route| {
            route.patch("/settings/categories/{category}", settings::categories::update);
            route.delete("/settings/categories/{category}", settings::categories::destroy);
        });

        route.get("/settings/labels", settings::labels::index);
        route.post("/settings/labels", settings::labels::store);
        route.middleware(hide_deleted_labels).group(|route| {
            route.patch("/settings/labels/{label}", settings::labels::update);
            route.patch("/settings/labels/{label}/archived", settings::labels::update_archived);
            route.delete("/settings/labels/{label}", settings::labels::destroy);
        });

        route.get("/settings/automation-rules", settings::automation_rules::index);
        route.post("/settings/automation-rules", settings::automation_rules::store);
        route.get(
            "/settings/automation-rules/apply/status/{job_id}",
            settings::automation_rule_application::status,
        );
        route.middleware(hide_deleted_automation_rules).group(|route| {
            route.patch(
                "/settings/automation-rules/{automation_rule}",
                settings::automation_rules::update,
            );
            route.delete(
                "/settings/automation-rules/{automation_rule}",
                settings::automation_rules::destroy,
            );
            route.get(
                "/settings/automation-rules/{automation_rule}/matches",
                settings::automation_rule_application::matches,
            );
            route.post(
                "/settings/automation-rules/{automation_rule}/apply",
                settings::automation_rule_application::apply,
            );
        });
    });

    route.middleware(app()).group(|route| {
        route.get("/dashboard", dashboard::show);
        route.get("/integration-requests", integration_requests::index);
        route.get("/cashflow", cashflow::show);
        route.middleware(ensure_forecast_is_active).group(|route| {
            route.get("/forecast", forecast::index);
            route.post("/forecast/items", forecast::items::store);
            route.patch("/forecast/items/{forecast_item}", forecast::items::update);
            route.delete("/forecast/items/{forecast_item}", forecast::items::destroy);
            route.post("/forecast/items/{forecast_item}/drift", forecast::items::accept_drift);
            route.post("/forecast/simulation", forecast::simulation::store);
            route.post("/forecast/simulation/apply", forecast::simulation::apply);
            route.post("/forecast/simulation/keep", forecast::simulation::keep);
            route.post(
                "/forecast/simulation/items/{forecast_item}",
                forecast::simulation::store_change,
            );
            route.post(
                "/forecast/simulation/items/{forecast_item}/keep",
                forecast::simulation::keep_change,
            );
            route.delete("/forecast/simulation", forecast::simulation::destroy);
            route.post("/forecast/estimates", forecast::estimates::store);
            route.post("/forecast/spikes/{transaction}", forecast::spikes::store);
            route.patch("/forecast/accounts/{account}", forecast::account_settings::update);
            route.post("/forecast/review", forecast::review_answers::store);
            route.post("/forecast/start-over", forecast::start_over::store);
            route.post(
                "/forecast/alerts/{forecast_alert}/snooze",
                forecast::alert_snoozes::store,
            );
        });
        // Outside the Forecast group: the Transactions page's panel is every user's. Its writes are
        // closed to the shared accounts, whose charges everybody sees.
        route.get("/forecast/recurring-charges/{key}", forecast::recurring_charges::show);
        route.get(
            "/forecast/recurring-charges/{key}/link-candidates",
            forecast::recurring_link_candidates::index,
        );
        route.get(
            "/transactions/{transaction}/recurring-charges",
            forecast::recurring_charge_candidates::index,
        );
        route.post(
            "/forecast/recurring-charges/preview",
            forecast::recurring_created_charges::preview,
        );
        route.middleware(block_shared).group(|route| {
            route.post(
                "/forecast/recurring-charges",
                forecast::recurring_created_charges::store,
            );
            route.put(
                "/forecast/recurring-charges/{key}",
                forecast::recurring_created_charges::update,
            );
            route.delete(
                "/forecast/recurring-charges/{key}",
                forecast::recurring_created_charges::destroy,
            );
            route.put(
                "/forecast/recurring-charges/kinds",
                forecast::recurring_charges::update_kind,
            );
            route.post(
                "/forecast/recurring-charges/views",
                forecast::recurring_charges::mark_seen,
            );
            route.post("/forecast/recurring-charges/links", forecast::recurring_links::store);
            route.post(
                "/forecast/recurring-charges/rejections",
                forecast::recurring_links::reject,
            );
            route.delete(
                "/forecast/recurring-charges/links/{forecast_recurring_link}",
                forecast::recurring_links::destroy,
            );
        });
        route.get("/summaries", monthly_summaries::index);
        route.get("/summaries/{monthly_summary}", monthly_summaries::show);
        route.get(
            "/summaries/{summary}/card/{card}/{format}/{theme}",
            monthly_summaries::card::show,
        );
        route.post("/summaries/{monthly_summary}/share", monthly_summaries::share::store);
        route.delete("/summaries/{monthly_summary}/share", monthly_summaries::share::destroy);
        route.post(
            "/summaries/{monthly_summary}/dismiss",
            monthly_summaries::dismissal::store,
        );
        route
            .post("/dashboard/setup/dismiss", dashboard::setup_dismissal::store)
            .middleware(block_shared);
        // Polled while the user connects an assistant, so without a numeric throttle: those share
        // one counter per user, and it would use up the budget of the billing routes.
        route.get("/dashboard/ai-connector/status", dashboard::ai_connector_status::show);
        route
            .post(
                "/dashboard/ai-connector/dismiss",
                dashboard::ai_connector_dismissal::store,
            )
            .middleware(block_shared);
        // The data user widgets read through the widget gateway, open to the shared accounts too.
        route.get("/dashboards/{dashboard}/widgets/data", widgets::data::dashboard);
        route.get("/widgets/{widget}/data", widgets::data::show);
        route.get("/widgets/{widget}/data/{key}", widgets::data::lazy);
        // The user's own dashboards and the widgets placed on them. Writes are closed to the demo
        // and press accounts, whose dashboards everybody shares.
        route.middleware(block_shared).group(|route| {
            route.post("/dashboards", dashboard::management::store);
            route.patch("/dashboards/reorder", dashboard::management::reorder);
            route.put("/dashboards/default", dashboard::management::update_default);
            route.patch("/dashboards/{dashboard}", dashboard::management::update);
            route.delete("/dashboards/{dashboard}", dashboard::management::destroy);
            route.scope_bindings().group(|route| {
                route.post("/dashboards/{dashboard}/widgets", dashboard::placements::store);
                route.patch(
                    "/dashboards/{dashboard}/widgets/reorder",
                    dashboard::placements::reorder,
                );
                route.patch(
                    "/dashboards/{dashboard}/widgets/{widget}",
                    dashboard::placements::update,
                );
                route.delete(
                    "/dashboards/{dashboard}/widgets/{widget}",
                    dashboard::placements::destroy,
                );
            });
            route
                .post("/widgets/{widget}/errors", widgets::errors::store)
                .middleware(throttle_widget_errors);
            route.post("/widgets/{widget}/revert", widgets::revisions::revert);
            route
                .patch("/widgets/{widget}/state", widgets::state::update)
                .middleware(throttle_widget_state);
        });

        route.get("/budgets", budgets::index);
        route.post("/budgets", budgets::store);
        route.middleware(hide_deleted_budgets).group(|route| {
            route.get("/budgets/{budget}", budgets::show);
            route.patch("/budgets/{budget}", budgets::update);
            route.delete("/budgets/{budget}", budgets::destroy);
            route.post("/budgets/{budget}/archive", budgets::archive);
        });
        route.patch("/planning/reorder", planning::update);

        route.post("/savings-goals", savings_goals::store);
        route.middleware(hide_deleted_savings_goals).group(|route| {
            route.get("/savings-goals/{savings_goal}", savings_goals::show);
            route.patch("/savings-goals/{savings_goal}", savings_goals::update);
            route.put("/savings-goals/{savings_goal}/counting", savings_goals::update_counting);
            route.put(
                "/savings-goals/{savings_goal}/transactions",
                savings_goals::sync_transactions,
            );
            route.delete("/savings-goals/{savings_goal}", savings_goals::destroy);
            route.post("/savings-goals/{savings_goal}/archive", savings_goals::archive);
        });

        route.get("/accounts", accounts::index);
        route.patch("/accounts/reorder", accounts::order::update);
        route.middleware(hide_deleted_accounts).group(|route| {
            route.get("/accounts/{account}", accounts::show);
            route.patch("/accounts/{account}/visibility", accounts::visibility::update);
            route.patch("/accounts/{account}/archived", accounts::archive::update);
            route.patch(
                "/accounts/{account}/real-estate-detail",
                accounts::real_estate_detail::update,
            );
            route.patch("/accounts/{account}/loan-detail", accounts::loan_detail::update);
            route.patch(
                "/accounts/{account}/credit-card-detail",
                accounts::credit_card_detail::update,
            );
            route.delete(
                "/accounts/{account}/credit-card-detail",
                accounts::credit_card_detail::destroy,
            );
        });
        route.get("/transactions", transactions::index);
        route.get("/transactions/categorize", transactions::categorize::index);
        route
            .post("/transactions/export", transactions::export::store)
            .middleware(throttle_transaction_export);
        route.post("/transactions/re-evaluate-rules", transactions::re_evaluate_rules::bulk);
        route.get(
            "/transactions/re-evaluate-rules/status/{job_id}",
            transactions::re_evaluate_rules::status,
        );
        route.middleware(hide_deleted_transactions).group(|route| {
            route.post(
                "/transactions/{transaction}/re-evaluate-rules",
                transactions::re_evaluate_rules::single,
            );
            route.post("/transactions/{transaction}/split", transactions::split::store);
            route.delete("/transactions/{transaction}/split", transactions::split::destroy);
        });
    });

    // `['auth', 'verified']`, outside `app`'s onboarding gate: the onboarding imports,
    // categorizes and asks for the AI consent through them.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .group(|route| {
            route.post("/transactions", transactions::store);
            route.patch("/transactions/bulk", transactions::bulk::update);
            // The integration-requests board, a community board to propose and vote on bank
            // integrations.
            route.get("/integration-requests/data", integration_requests::data);
            route.post("/integration-requests", integration_requests::store);
            route.post(
                "/integration-requests/{integration_request}/vote",
                integration_requests::vote,
            );
            route.delete(
                "/integration-requests/{integration_request}/vote",
                integration_requests::destroy_vote,
            );
            // `block-shared` on the consent, its backfill and the rule suggestions: consent means
            // nothing when everybody holds the credentials, and every model call is paid.
            route.middleware(block_shared).group(|route| {
                route.post("/ai/consent", ai::consent::store);
                route.post("/ai/consent/dismiss", ai::consent::dismiss);
                route.delete("/ai/consent", ai::consent::destroy);
                route.get("/ai/categorization/{job_id}/status", ai::categorization::status);
                route.get("/ai/rule-suggestions", ai::rule_suggestions::show);
                route.post("/ai/rule-suggestions/generate", ai::rule_suggestions::generate);
                route.post("/ai/rule-suggestions/preview", ai::rule_suggestions::preview);
                route.post("/ai/rule-suggestions/accept", ai::rule_suggestions::accept);
            });
            route.middleware(hide_deleted_transactions).group(|route| {
                route.patch("/transactions/{transaction}", transactions::update);
                route.delete("/transactions/{transaction}", transactions::destroy);
            });
        });

    // `onboarded` and `subscribed`: neither says anything about being an admin.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .middleware(ensure_user_is_admin)
        .group(|route| {
            use admin::{commands, integration_requests, newsletter_delivery, newsletters, overview, users};

            route.get("/admin", overview::index);
            route.get("/admin/users", users::index);
            route.get("/admin/commands", commands::index);
            // As long as the command takes: `commands::run` limits it.
            route
                .post("/admin/run", commands::run)
                .middleware(Timeout::none())
                .middleware(run_to_the_end);
            route.get("/admin/integration-requests", integration_requests::index);
            route.patch(
                "/admin/integration-requests/{integration_request}",
                integration_requests::update,
            );
            route.get("/admin/newsletters", newsletters::index);
            route.get("/admin/newsletters/create", newsletters::create);
            route.post("/admin/newsletters", newsletters::store);
            route.post("/admin/newsletters/preview", newsletter_delivery::preview);
            route.get("/admin/newsletters/{newsletter}", newsletters::show);
            route.put("/admin/newsletters/{newsletter}", newsletters::update);
            route.delete("/admin/newsletters/{newsletter}", newsletters::destroy);
            route.post("/admin/newsletters/{newsletter}/test", newsletter_delivery::test);
            route.post("/admin/newsletters/{newsletter}/send", newsletter_delivery::send);
            route.post(
                "/admin/newsletters/{newsletter}/unschedule",
                newsletter_delivery::unschedule,
            );
        });

    // Outside the onboarding too: its gates sell the plan mid-way.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .group(|route| {
            route.get("/subscribe", subscribe::index);
            route
                .get("/subscribe/checkout", subscribe::checkout::show)
                .middleware(run_to_the_end);
            route.get("/subscribe/success", subscribe::checkout::success);
            route.get("/subscribe/cancel", subscribe::checkout::cancel);
            route.get("/subscribe/free-plan", subscribe::free_plan::show);
            route.post("/subscribe/free-plan", subscribe::free_plan::store);
            route
                .post("/subscribe/free-plan/survey", subscribe::free_plan::survey)
                .middleware(Throttle::per_minute(6));
        });

    // Outside the paywall: the prompt is drawn by the app shell wherever the user is.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .middleware(ensure_onboarding_complete)
        .group(|route| {
            route.get("/progress", achievements::index);
            route.get("/progress/medal/{medal}/{format}/{theme}", achievements::card);
            route.post("/progress/uncategorized/snooze", uncategorized_prompt::store);

            // The bell, outside the paywall like the progress screen: it is drawn wherever the app
            // shell is, so a reader without a subscription can still open a row, and meets the
            // paywall on the page it points to.
            route.get("/notifications", notifications::index);
            route.post("/notifications/read-all", notifications::read_all);
            route.get("/notifications/{notification}", notifications::show);

            // The header's news of the banks synced on opening the app, drawn by the shell too.
            route.get("/open-banking/app-open-sync/status", open_banking::app_open_sync::show);

            // The second Pro offer, a row on the transactions list seen once after the first import.
            route.get("/subscribe/second-offer/backlog", subscribe::second_offer::show);
            route.post("/subscribe/second-offer/shown", subscribe::second_offer::store);
            route
                .post("/trial-banner/dismiss", trial_banner_dismissal::store)
                .middleware(run_to_the_end);

            route.get("/onboarding", onboarding::index);
            route.get("/onboarding/sync-status", onboarding::sync_status::show);
            route.get("/onboarding/reveal", onboarding::reveal::show);
            route.get("/onboarding/summary", onboarding::summary::show);
            route.post("/onboarding/answers", onboarding::answers::store);
            route.patch("/onboarding/currency", onboarding::currency::update);
            route.post("/onboarding/categorize", onboarding::categorization::store);
            route.post("/onboarding/target", onboarding::target::store);
            route.post("/onboarding/quick-expenses", onboarding::quick_expenses::store);
            route.post("/onboarding/complete", onboarding::completion::store);
            route
                .post("/onboarding/import-link", onboarding::import_link::store)
                .middleware(throttle_onboarding_import_link);
        });

    // The bank's return is unauthenticated: an iOS PWA hands it to Safari, where the app session
    // does not exist. The connection is resolved from the state token instead.
    route
        .get("/open-banking/callback", open_banking::callback::show)
        .middleware(Throttle::per_minute(30))
        .middleware(ensure_open_banking_configured);

    // Outside the onboarding and the paywall, so a bank can be connected during the onboarding.
    // `block_shared` keeps a real bank off an account whose credentials are public. It runs after
    // the connection is bound: a missing one is a 404 for everyone. Only Enable Banking serves
    // these but `institutions`, which answers an empty catalogue instead and so keeps the brokers
    // in the picker.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .group(|route| {
            route
                .post("/open-banking/authorize", open_banking::authorization::store)
                .middleware(block_shared)
                .middleware(ensure_open_banking_configured);
            route
                .post(
                    "/open-banking/connections/{connection}/reauthorize",
                    open_banking::authorization::reauthorize,
                )
                .middleware(hide_deleted_banking_connections)
                .middleware(block_shared)
                .middleware(ensure_open_banking_configured);
            route
                .get(
                    "/open-banking/connections/{connection}/reconnect",
                    open_banking::authorization::reconnect,
                )
                .middleware(hide_deleted_banking_connections)
                .middleware(block_shared)
                .middleware(ensure_open_banking_configured);
            route
                .get("/open-banking/institutions", open_banking::institutions::index)
                .middleware(block_shared);
            route
                .post(
                    "/open-banking/indexa-capital/connect",
                    open_banking::indexa_capital::store,
                )
                .middleware(block_shared);
            route
                .post("/open-banking/binance/connect", open_banking::binance::store)
                .middleware(block_shared);
            route
                .post("/open-banking/bitpanda/connect", open_banking::bitpanda::store)
                .middleware(block_shared);
            route
                .post("/open-banking/kraken/connect", open_banking::kraken::store)
                .middleware(block_shared);
            route
                .post("/open-banking/coinbase/connect", open_banking::coinbase::store)
                .middleware(block_shared);
            route
                .post(
                    "/open-banking/interactive-brokers/connect",
                    open_banking::interactive_brokers::store,
                )
                .middleware(block_shared);
            route
                .post("/open-banking/wise/connect", open_banking::wise::store)
                .middleware(block_shared);
            route
                .middleware(hide_deleted_banking_connections)
                .middleware(block_shared)
                .group(|route| {
                    route.get(
                        "/open-banking/connections/{connection}/map-accounts",
                        open_banking::account_mapping::show,
                    );
                    route.post(
                        "/open-banking/connections/{connection}/map-accounts",
                        open_banking::account_mapping::store,
                    );
                    route.get(
                        "/open-banking/connections/{connection}/accounts",
                        open_banking::connection_accounts::index,
                    );
                    route.post(
                        "/open-banking/connections/{connection}/accounts/map",
                        open_banking::connection_accounts::map,
                    );
                });
            route
                .post(
                    "/open-banking/connections/{connection}/accounts/{account}/unlink",
                    open_banking::connection_accounts::unlink,
                )
                .middleware(hide_deleted_banking_connections)
                .middleware(hide_deleted_accounts)
                .middleware(block_shared);
        });

    // Where the emailed import link lands, outside the onboarding gate: it decides itself whether
    // that is the onboarding or the app's importer. Signed, so only a link we sent opens it.
    route
        .middleware(authenticate)
        .middleware(ensure_email_is_verified)
        .middleware(hide_deleted_accounts)
        .group(|route| {
            route
                .get("/onboarding/import-link/{account}", onboarding::import_link::show)
                .middleware(ValidateSignature);
        });

    route
        .get("/verify-email/{id}/{hash}", email_verification::verify_public)
        .middleware(ValidateSignature)
        .middleware(Throttle::per_minute(6));

    // The session-authenticated routes under `/api`: the `web` middleware, then `auth`.
    route
        .prefix("/api")
        .middleware(authenticate)
        .middleware(Throttle::per_minute(300))
        .group(|route| {
            route.get("/exchange-rate", exchange_rate::show);
            route.get("/import/data", import_data::index);
            route
                .post("/import/column-suggestions", import_data::column_suggestions)
                .middleware(throttle_import_column_suggestions);
            route.get("/import-configs", import_configs::index);

            route.get("/full-imports/context", full_imports::context);
            route.get("/full-imports/{import}", full_imports::show);
            route.middleware(block_shared).group(|route| {
                route.post("/full-imports/bank-matches", full_imports::bank_matches);
                route.post("/full-imports", full_imports::store);
                route.post("/full-imports/{import}/chunks", full_imports::store_chunk);
                route.post("/full-imports/{import}/start", full_imports::start);
            });
            route
                .post("/converted-amounts", converted_amounts::store)
                .middleware(Throttle::per_minute(30));

            route.get("/sync/transactions", transaction_sync::index);

            route.get("/transactions", transactions::api::index);
            route.get("/transactions/estimates", transactions::api::estimates);
            route.post("/transactions/check-duplicates", transactions::api::check_duplicates);
            route.get("/transactions/analysis", transactions::analysis::summary);
            route.get("/transactions/count", transactions::api::count);
            route.get("/transactions/summary", transactions::api::summary);
            route.patch("/transactions/bulk", transactions::api::bulk_update);
            route
                .get("/transactions/{transaction}", transactions::api::show)
                .middleware(hide_deleted_transactions);

            route.get("/saved-filters", saved_filters::index);
            route.post("/saved-filters", saved_filters::store);
            route.patch("/saved-filters/{saved_filter}", saved_filters::update);
            route.patch(
                "/saved-filters/{saved_filter}/analysis-days",
                saved_filters::update_analysis_days,
            );
            route.patch(
                "/saved-filters/{saved_filter}/analysis-mode",
                saved_filters::update_analysis_mode,
            );
            route.delete("/saved-filters/{saved_filter}", saved_filters::destroy);

            route
                .get(
                    "/categories/{category}/monthly-breakdown",
                    category_monthly_breakdown::show,
                )
                .middleware(hide_deleted_categories);

            route.get("/cashflow/summary", cashflow::analytics::summary);
            route.get("/cashflow/sankey", cashflow::analytics::sankey);
            route.get("/cashflow/trend", cashflow::analytics::trend);
            route.get("/cashflow/breakdown", cashflow::analytics::breakdown);
            route.get("/cashflow/category", cashflow::analytics::category);
            route.get("/cashflow/monthly-savings", cashflow::analytics::monthly_savings);

            route.get("/dashboard/net-worth", dashboard::net_worth::show);
            route.get("/dashboard/monthly-spending", dashboard::spending::monthly);
            route.get("/dashboard/top-categories", dashboard::spending::categories);
            route.get("/dashboard/net-worth-evolution", dashboard::net_worth::monthly);
            route.get("/dashboard/net-worth-daily-evolution", dashboard::net_worth::daily);

            route.middleware(hide_deleted_accounts).group(|route| {
                route.get(
                    "/dashboard/account/{account}/balance-evolution",
                    dashboard::balance_evolution::monthly,
                );
                route.get(
                    "/dashboard/account/{account}/daily-balance-evolution",
                    dashboard::balance_evolution::daily,
                );
                route.get("/accounts/{account}/import-config", import_configs::show);
                route.put("/accounts/{account}/import-config", import_configs::update);
                route.put("/accounts/{account}/balance/current", account_balances::update_current);
                route.get("/accounts/{account}/balances", account_balances::index);
                route.post("/accounts/{account}/balances", account_balances::store);
                route.post("/accounts/{account}/balances/bulk", account_balances::store_many);
                route.delete(
                    "/accounts/{account}/balances/{account_balance}",
                    account_balances::destroy,
                );
            });
        });

    // A shared card's public page: it exists only once the owner asked for a link.
    route.get("/s/{token}", monthly_summaries::shared::show);

    // One-click unsubscribe: GET for the footer link, POST for RFC 8058 clients that unsubscribe
    // from the mailbox without a browser, so no CSRF check. The signature is the authorisation, and
    // the route fixes which preference a link switches off.
    route
        .middleware(ValidateSignature)
        .without_middleware::<PreventRequestForgery>()
        .group(|route| {
            let both = [Method::GET, Method::POST];
            route.on(
                &both,
                "/unsubscribe/monthly-summary/{user}",
                email_unsubscribe::monthly_summary,
            );
            route.on(
                &both,
                "/unsubscribe/achievements/{user}",
                email_unsubscribe::achievements,
            );
            route.on(&both, "/unsubscribe/marketing/{user}", email_unsubscribe::marketing);
        });

    // Connecting an app: the consent screen, its two buttons and the token for the app's own
    // JavaScript.
    route
        .get("/oauth/authorize", oauth::authorization::show)
        .middleware(deny_framing);
    route.middleware(deny_framing).middleware(authenticate).group(|route| {
        route.post("/oauth/authorize", oauth::authorization::store);
        route.delete("/oauth/authorize", oauth::authorization::destroy);
        route.post("/oauth/token/refresh", oauth::transient_token::store);
    });

    // A newsletter's open pixel, loaded by mail clients: it checks its own signature and answers the
    // GIF either way, and runs without the session, so a hit starts none and sets no cookie.
    route
        .get("/newsletters/open/{recipientId}", newsletter_opens::show)
        .without_middleware::<EncryptCookies>()
        .without_middleware::<StartSession>()
        .without_middleware::<PreventRequestForgery>()
        .without_middleware::<accept_legacy_remember_cookie>()
        .without_middleware::<handle_appearance>()
        .without_middleware::<set_locale>()
        .without_middleware::<set_sentry_user>()
        .without_middleware::<track_last_active_at>()
        .without_middleware::<sync_banks_on_app_open>()
        .without_middleware::<block_shared_account_hijacks>()
        .without_middleware::<HandleInertiaRequests>();

    // These routes leave out the group's session, CSRF check and the rest one by one, so a
    // middleware added to the `web` group has to be left out here too. The signature on each
    // webhook is its authorisation, and a payment's id is the key to its page.
    route
        .prefix("/stripe")
        .without_middleware::<EncryptCookies>()
        .without_middleware::<StartSession>()
        .without_middleware::<PreventRequestForgery>()
        .without_middleware::<accept_legacy_remember_cookie>()
        .without_middleware::<handle_appearance>()
        .without_middleware::<set_locale>()
        .without_middleware::<track_last_active_at>()
        .without_middleware::<sync_banks_on_app_open>()
        .without_middleware::<set_sentry_user>()
        .without_middleware::<block_shared_account_hijacks>()
        .without_middleware::<HandleInertiaRequests>()
        .group(|route| {
            // As long as it takes: a backup may lock the tables for minutes.
            route
                .post("/webhook", stripe_webhook::store)
                .middleware(Timeout::none())
                .middleware(run_to_the_end);
            route.get("/payment/{id}", stripe_payment::show);
        });

    route.fallback(async || laravel::abort(404));
}
