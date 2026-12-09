use std::error::Error;

use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;

/// The path of the framework's health check, which answers before routing and any middleware.
pub const HEALTH_CHECK: &str = "/up";

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        // Rust's own baseline schema, a copy of the PHP app's dump (rust/README.md, "The database
        // schema"). `migrate` loads it into a new database; the migrations it records are squashed.
        .with_schema(laravel::db::schema!("database/schema"))
        .with_views(|views, _| {
            views.namespace("rust", "rust/resources/views");
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            // @parity route:GET /up
            routing.web(routes::web::routes).health(HEALTH_CHECK);

            #[cfg(feature = "test-hooks")]
            routing.web(routes::test_hooks::routes);
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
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
