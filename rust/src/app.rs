use std::error::Error;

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
            // @parity route:GET /up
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
