use std::error::Error;

use laravel::cookie::EncryptCookies;
use laravel::foundation::ApplicationBuilder;
use laravel::head::Head;
use laravel::http::layer;
use laravel::http::middleware::{LimitBody, Timeout, TokenMismatch};
use laravel::time::ToSpan;
use laravel::view::minijinja::Value;
use laravel::view::minijinja::value::Rest;
use laravel::{Application, inertia};

use crate::config::proxies::Proxies;
use crate::config::redis::RedisKeys;
use crate::config::sentry::Sentry;
use crate::features::PennantStore;
use crate::http::middleware::{
    APPEARANCE_COOKIE, CHART_COLOR_SCHEME_COOKIE, HandleInertiaRequests, SIDEBAR_COOKIE, accept_legacy_remember_cookie,
    add_link_headers_for_preloaded_assets, block_shared_account_hijacks, cache_fingerprinted_assets,
    default_cache_control, gzip, handle_appearance, normalize_api_responses, reject_unreadable_paths,
    reject_unrouted_paths, set_locale, set_sentry_request, set_sentry_route, set_sentry_user, sync_banks_on_app_open,
    track_last_active_at,
};
use crate::http::session_users::SessionUsers;
use crate::mail::transport;
use crate::queue::database_queue::DatabaseQueue;
use crate::services::error_tracking::ErrorTracker;
use crate::support::cache_store::{self, DatabaseCache};
use crate::support::redis_sessions::RedisSessions;
use crate::support::session_store::DatabaseSessions;
use crate::support::vite;
use crate::{config, queue, routes};

/// The path of the framework's health check, which answers before routing and any middleware.
pub const HEALTH_CHECK: &str = "/up";

/// What keeps the connection to Sentry open, when there is one.
struct SentryConnection(#[expect(dead_code, reason = "held for its `Drop`")] Option<sentry::ClientInitGuard>);

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    let tracker = ErrorTracker::default();
    let (starting, reporting, logging_to) = (tracker.clone(), tracker.clone(), tracker);

    Application::configure()
        // The baseline schema, the PHP app's last dump (rust/README.md, "The database schema").
        // `migrate` loads it into a new database; the migrations it records are squashed.
        .with_schema(laravel::db::schema!("database/schema"))
        .with_migrations(migrations())
        // The app's own sections, which read the environment their own way (`config::env_values`).
        .with_config(crate::config::env_values::apply)
        .with_logging(move |logging, config| {
            let sentry = config.section::<Sentry>();
            if sentry.dsn.is_some() {
                logging.layer(ErrorTracker::traces());
                if sentry.enable_logs {
                    logging.layer(logging_to.logs(config.logging.level.as_str()));
                }
            }
        })
        .with_services(move |app| {
            // Kept by the container, so what is still queued is sent when the application ends.
            app.singleton(move |_| {
                let starting = starting.clone();
                async move { Ok(SentryConnection(starting.start(laravel::config().section::<Sentry>()))) }
            });
            // The stored rows name a user by PHP class (`App\Models\User|<id>`), where the built-in
            // `database` store would file them under `User|<id>`.
            app.features().extend("database", |app| async move {
                let config = &app.config().features;

                Ok(PennantStore {
                    connection: config.connection.clone(),
                    table: config.table.clone(),
                })
            });
            // The queue and cache tables have other columns than the framework's drivers expect
            // (`rust/README.md`, "Queue and scheduler").
            app.queue()
                .extend(config::queue::DATABASE_DRIVER, |_app, connection| async move {
                    Ok(DatabaseQueue {
                        name: connection.name().to_owned(),
                        settings: connection.settings::<queue::database_queue::Settings>()?.clone(),
                    })
                });
            app.cache()
                .extend(config::cache::DATABASE_DRIVER, |_app, store| async move {
                    Ok(DatabaseCache {
                        settings: store.settings::<cache_store::Settings>()?.clone(),
                    })
                });
            // In the place of the framework's driver, which expects other columns.
            app.sessions().extend("database", |app| async move {
                Ok(DatabaseSessions::new(&app.config().session))
            });
            // Under keys of the app's own (`src/support/redis_sessions.rs`).
            app.sessions().extend("redis", |app| async move {
                let config = app.config();
                Ok(RedisSessions::new(&config.session, config.section::<RedisKeys>()))
            });
            // The mailers the framework lacks, and the checks every send passes.
            app.mail()
                .extend(config::mail::SMTP, |_app, mailer| async move {
                    Ok(mailer.settings::<transport::Smtp>()?.clone())
                })
                .extend(
                    config::mail::ARRAY,
                    |_app, _mailer| async move { Ok(transport::Discard) },
                )
                .extend(config::mail::GUARDED, |_app, mailer| async move {
                    Ok(mailer.settings::<transport::Guarded>()?.clone())
                });
        })
        .with_head(|head, _| {
            // The pages name themselves, in React and in the root view. A title of the framework's own
            // (the app's name) would take the place of the one the SSR server renders.
            head.defaults(Head::new().exact_title(""));
        })
        .with_views(|views, _| {
            views.namespace("rust", "rust/resources/views");
            // Replaces the framework's `vite()`, to preload the entries before anything else
            // (`support::vite`).
            views.minijinja(|environment| {
                environment.add_function("vite", |entries: Rest<String>| {
                    Value::from_safe_string(vite::tags(&entries))
                });
            });
        })
        .booted(|app| async move { app.resolve::<SentryConnection>().await.map(drop) })
        .with_errors(move |errors, config| {
            if config.section::<Sentry>().dsn.is_some() {
                errors
                    .capture_backtraces(true)
                    .report_all(move |error| reporting.report(error));
            }

            // A CSRF failure is a 419, which the frontend reads as an expired session
            // (`session-expiry-recovery.ts`).
            errors.status::<TokenMismatch>(419);
            crate::http::error_pages::register(errors, config.app.debug);
            crate::http::validation_errors::register(errors);
            crate::http::api_v1::register(errors);
        })
        .with_auth(|auth, _| {
            auth.session::<SessionUsers>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .routes(routes::oauth::routes)
                .health(HEALTH_CHECK);

            #[cfg(feature = "test-hooks")]
            routing.web(routes::test_hooks::routes);
        })
        .with_middleware(|middleware, config| {
            middleware.prepend(normalize_api_responses);
            middleware.prepend(set_sentry_request);
            // Above the framework's defaults of 2 MB and 30 seconds (`docker/rust/README.md`).
            middleware.append(LimitBody::megabytes(8));
            middleware.append(Timeout::after(60.seconds()));
            middleware.append(default_cache_control);
            // Nothing sits in front of the app in its image, so it sets the assets' cache headers
            // and compresses itself.
            middleware.append(cache_fingerprinted_assets);
            middleware.append(layer(gzip()));
            middleware.append(reject_unreadable_paths);
            middleware.trust_proxies(config.section::<Proxies>().for_framework());

            // The frontend writes these itself and the root view reads them before any script runs.
            middleware.replace(EncryptCookies::except([
                APPEARANCE_COOKIE,
                SIDEBAR_COOKIE,
                CHART_COLOR_SCHEME_COOKIE,
            ]));

            // The middleware that writes to the user runs before the shared props are read, so the
            // page shows the user as they leave it. The shared-account block runs inside Inertia,
            // so its redirect becomes a 303.
            middleware.web(|web| {
                web.prepend(reject_unrouted_paths)
                    .prepend(set_sentry_route)
                    // Before anything asks who the user is.
                    .append(accept_legacy_remember_cookie)
                    .append(handle_appearance)
                    .append(set_locale)
                    .append(set_sentry_user)
                    .append(track_last_active_at)
                    .append(sync_banks_on_app_open)
                    .append(add_link_headers_for_preloaded_assets)
                    .append(inertia::middleware(HandleInertiaRequests))
                    .append(block_shared_account_hijacks);
            });

            middleware.api(|api| {
                api.prepend(set_sentry_route);
            });

            // First in each group, so a response the group's other middleware cut short is marked too.
            #[cfg(feature = "test-hooks")]
            {
                middleware.web(|web| {
                    web.prepend(crate::test_hooks::exercised::mark_app_route);
                });
                middleware.api(|api| {
                    api.prepend(crate::test_hooks::exercised::mark_app_route);
                });
            }
        })
}

/// Builds the application, with the `/_test/*` hooks attached when the `test-hooks` feature is on.
///
/// # Errors
///
/// Fails when the application can't start.
pub fn build(builder: ApplicationBuilder) -> Result<Application, Box<dyn Error>> {
    #[cfg(feature = "test-hooks")]
    return crate::test_hooks::create(builder);

    #[cfg(not(feature = "test-hooks"))]
    Ok(builder.try_create()?)
}
