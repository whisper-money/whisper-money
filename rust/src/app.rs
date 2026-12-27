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
    APPEARANCE_COOKIE, CHART_COLOR_SCHEME_COOKIE, HandleInertiaRequests, SIDEBAR_COOKIE, accept_php_remember_cookie,
    add_link_headers_for_preloaded_assets, block_shared_account_hijacks, cache_fingerprinted_assets,
    default_cache_control, gzip, handle_appearance, match_php_api_responses, reject_unreadable_paths,
    reject_unrouted_paths, set_locale, set_sentry_request, set_sentry_route, set_sentry_user, sync_banks_on_app_open,
    track_last_active_at,
};
use crate::http::session_users::SessionUsers;
use crate::mail::transport;
use crate::queue::php_database::PhpDatabaseQueue;
use crate::services::error_tracking::ErrorTracker;
use crate::support::php_cache::{self, PhpDatabaseCache};
use crate::support::php_sessions::PhpDatabaseSessions;
use crate::support::redis_sessions::RedisSessions;
use crate::support::vite;
use crate::{config, queue, routes};

/// The path of the framework's health check, which answers before routing and any middleware.
pub const HEALTH_CHECK: &str = "/up";

/// What keeps the connection to Sentry open, when there is one.
struct SentryConnection(#[expect(dead_code, reason = "held for its `Drop`")] Option<sentry::ClientInitGuard>);

pub fn configure() -> ApplicationBuilder {
    let tracker = ErrorTracker::default();
    let (starting, reporting, logging_to) = (tracker.clone(), tracker.clone(), tracker);

    Application::configure()
        // Rust's own baseline schema, a copy of the PHP app's dump (rust/README.md, "The database
        // schema"). `migrate` loads it into a new database; the migrations it records are squashed.
        .with_schema(laravel::db::schema!("database/schema"))
        // The sections that mirror `config/*.php`, read as PHP's `env()` reads the same environment.
        .with_config(crate::config::php_env::apply)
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
            // Pennant's rows: the built-in `database` store would file users under `User|<id>`.
            app.features().extend("database", |app| async move {
                let config = &app.config().features;

                Ok(PennantStore {
                    connection: config.connection.clone(),
                    table: config.table.clone(),
                })
            });
            // The queue and cache keep PHP's tables (`rust/README.md`, "Queue and scheduler").
            app.queue()
                .extend(config::queue::PHP_DATABASE_DRIVER, |_app, connection| async move {
                    Ok(PhpDatabaseQueue {
                        name: connection.name().to_owned(),
                        settings: connection.settings::<queue::php_database::Settings>()?.clone(),
                    })
                });
            app.cache()
                .extend(config::cache::PHP_DATABASE_DRIVER, |_app, store| async move {
                    Ok(PhpDatabaseCache {
                        settings: store.settings::<php_cache::Settings>()?.clone(),
                    })
                });
            // In the place of the framework's driver, which can't write PHP's table.
            app.sessions().extend("database", |app| async move {
                Ok(PhpDatabaseSessions::new(&app.config().session))
            });
            // Under keys of Rust's own, beside PHP's (`src/support/redis_sessions.rs`).
            app.sessions().extend("redis", |app| async move {
                let config = app.config();
                Ok(RedisSessions::new(&config.session, config.section::<RedisKeys>()))
            });
            // `config/mail.php`'s mailers the framework lacks, and the checks every send passes.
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
            // Replaces the framework's `vite()` with PHP's `@vite` order, which preloads the
            // entries before anything else (`support::vite`).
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

            // Laravel answers a CSRF failure with 419 (`TokenMismatchException`), which the frontend
            // reads as an expired session (`session-expiry-recovery.ts`).
            errors.status::<TokenMismatch>(419);
            crate::http::error_pages::register(errors, config.app.debug);
            crate::http::validation_errors::register(errors);
            crate::http::api_v1::register(errors);
        })
        .with_auth(|auth, _| {
            auth.session::<SessionUsers>();
        })
        .with_routing(|routing, _| {
            // @parity route:GET /up
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .routes(routes::oauth::routes)
                .health(HEALTH_CHECK);

            #[cfg(feature = "test-hooks")]
            routing.web(routes::test_hooks::routes);
        })
        .with_middleware(|middleware, config| {
            middleware.prepend(match_php_api_responses);
            middleware.prepend(set_sentry_request);
            // PHP's `post_max_size` and nginx's timeout: the framework's defaults are 2 MB and 30 seconds.
            middleware.append(LimitBody::megabytes(8));
            middleware.append(Timeout::after(60.seconds()));
            middleware.append(default_cache_control);
            // What nginx does in front of the PHP app; in Rust's image nothing sits in front.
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
            // page shows the user as they leave it, as in PHP, where the props are read after them.
            // The shared-account block runs inside Inertia, as in PHP, so its redirect becomes a 303.
            // @parity middleware:group:web
            middleware.web(|web| {
                web.prepend(reject_unrouted_paths)
                    .prepend(set_sentry_route)
                    // Before anything asks who the user is.
                    .append(accept_php_remember_cookie)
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
