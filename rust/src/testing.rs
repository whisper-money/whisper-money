use std::path::Path;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    #[cfg(feature = "test-hooks")]
    return crate::test_hooks::create(configure()).unwrap_or_else(|error| panic!("{error}"));

    #[cfg(not(feature = "test-hooks"))]
    configure().create()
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
