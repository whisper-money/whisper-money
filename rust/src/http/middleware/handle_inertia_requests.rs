use laravel::inertia::{self, Props, RootPage, props};
use laravel::prelude::*;
use laravel::view::Html;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    /// The root view lives in `rust/resources/views`: the PHP app keeps `resources/views` for Blade.
    fn root_view(&self, page: &RootPage<'_>) -> laravel::Result<Html> {
        page.view("rust::app").render()
    }

    async fn share(&self, _request: &Request) -> laravel::Result<Props> {
        let config = laravel::config();

        Ok(props! {
            name => config.app.name.clone(),
            appUrl => config.app.url.clone(),
        })
    }
}
