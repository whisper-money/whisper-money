use laravel::prelude::*;

pub fn routes(route: &mut Router) {
    // @parity route:GET /up
    route.get("/up", health);

    // The page lacks the shared props.
    // @parity route:GET /privacy partial
    // @parity inertia:privacy
    /// Renders the privacy page.
    route.get("/privacy", privacy);

    // A comment that only mentions @parity is not a marker.
    route.fallback(async || laravel::abort(404));
}
