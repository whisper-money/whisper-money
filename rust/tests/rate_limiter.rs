//! `support::rate_limiter` when its cache fails, as `ThrottleCacheFailoverTest` checks it.

use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::models::User;
use app::support::rate_limiter::{self, Hit};
use laravel::rate_limit::Limit;
use laravel::testing::prelude::*;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

/// The `database` store over a table that isn't there, so every hit fails to be counted.
fn broken_cache() -> Application {
    app::testing::configure()
        .with_env("CACHE_STORE", "database")
        .with_env("DB_CACHE_TABLE", "missing_cache")
        .create()
}

/// The failovers logged, one line each.
#[derive(Clone, Default)]
struct Failovers(Arc<Mutex<Vec<String>>>);

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.push_str(&format!("{field}={value:?} "));
    }
}

impl<S: tracing::Subscriber> Layer<S> for Failovers {
    fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
        let mut line = Line(format!("{} ", event.metadata().level()));
        event.record(&mut line);
        if line.0.contains("Cache store failed over") {
            self.0.lock().expect("the lines").push(line.0);
        }
    }
}

#[laravel::test(app = broken_cache)]
async fn a_hit_the_cache_cannot_count_is_let_through_and_logged(_app: Application) {
    let failovers = Failovers::default();
    let _logging = tracing::subscriber::set_default(tracing_subscriber::registry().with(failovers.clone()));

    let hit = rate_limiter::attempt("someone", 6, Duration::from_secs(60)).await;

    assert_eq!(hit, Hit::Allowed { remaining: 6 });
    let lines = failovers.0.lock().expect("the lines").clone();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("WARN "), "{lines:?}");
    assert!(lines[0].contains("store=\"database\""), "{lines:?}");
    assert!(lines[0].contains("missing_cache"), "{lines:?}");

    assert!(rate_limiter::take_slot("emails", Limit::per_second(1)).await.is_ok());
    assert_eq!(failovers.0.lock().expect("the lines").len(), 2);
}

/// The request PHP-LARAVEL-J answered with a `500`, and the login, whose limiters are others.
#[laravel::test(app = broken_cache)]
async fn throttled_requests_are_served_when_the_cache_fails(app: Application) -> laravel::Result<()> {
    let failovers = Failovers::default();
    let _logging = tracing::subscriber::set_default(tracing_subscriber::registry().with(failovers.clone()));
    let user = User::factory().onboarded().create().await?;

    app.get("/api/import/data").acting_as(&user).await.assert_ok();
    assert_eq!(failovers.0.lock().expect("the lines").len(), 1);

    app.post("/login")
        .form([("email", "nobody@example.com"), ("password", "wrong")])
        .await
        .assert_redirect();
    assert_eq!(failovers.0.lock().expect("the lines").len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_working_limiter_still_refuses_once_the_limit_is_reached(_app: Application) {
    let minute = Duration::from_secs(60);
    for remaining in [1, 0] {
        let hit = rate_limiter::attempt("someone", 2, minute).await;
        assert_eq!(hit, Hit::Allowed { remaining });
    }

    let refused = rate_limiter::attempt("someone", 2, minute).await;
    assert!(
        matches!(
            refused,
            Hit::Throttled {
                retry_after: 1..=60,
                ..
            }
        ),
        "{refused:?}"
    );

    assert!(rate_limiter::take_slot("emails", Limit::per_second(1)).await.is_ok());
    assert!(rate_limiter::take_slot("emails", Limit::per_second(1)).await.is_err());
}
