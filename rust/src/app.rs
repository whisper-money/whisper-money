use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        // The PHP app owns the schema: Rust has no migrations yet, and builds its test databases
        // from the PHP schema dump.
        .with_schema(laravel::db::schema!("../database/schema"))
        .with_views(|views, _| {
            views.namespace("rust", "rust/resources/views");
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(routes::web::routes).health("/up");

            #[cfg(feature = "test-hooks")]
            routing.web(routes::test_hooks::routes);
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}
