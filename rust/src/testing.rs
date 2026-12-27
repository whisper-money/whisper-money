use std::path::Path;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
/// Its `/_test/clock` and `/_test/reset` don't work: they need [`crate::build`]'s, which never drops.
pub fn create() -> Application {
    let builder = configure();
    #[cfg(feature = "test-hooks")]
    let builder = crate::test_hooks::register(builder, std::sync::Arc::default());

    builder.create()
}

pub fn configure() -> ApplicationBuilder {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");

    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            // `public/` and `resources/js` are the PHP app's, at the repository root.
            ("APP_BASE_PATH", repository.to_string_lossy().as_ref()),
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("FEATURE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
            ("SMS_SENDER", "log"),
            ("WORKFLOW_STORE", "memory"),
        ])
        .refresh_database()
}

/// The test application with two pages behind the middleware no ported route uses yet: `verified`
/// (`/_guarded/verified`) and `password.confirm` (`/_guarded/confirmed`), both after `auth`.
pub fn with_guarded_pages() -> Application {
    use crate::http::middleware::{authenticate, ensure_email_is_verified, require_password};

    configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.middleware(authenticate).group(|route| {
                    route
                        .get("/_guarded/verified", async || "verified")
                        .middleware(ensure_email_is_verified);
                    route
                        .get("/_guarded/confirmed", async || "confirmed")
                        .middleware(require_password);
                });
            });
        })
        .create()
}
