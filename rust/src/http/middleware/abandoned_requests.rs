use laravel::http::{Next, middleware};
use laravel::prelude::*;
use tokio::sync::oneshot;
use tracing::Instrument;

/// Finishes the request though the browser leaves halfway, as PHP does: a click elsewhere drops the
/// handler here, which between two calls would leave Stripe charged and the plan here unchanged. A
/// deploy waits for it too, as long as `SERVER_SHUTDOWN_TIMEOUT`.
///
/// The request's time limit still drops the handler, as it runs inside this: a route that must outlast it
/// takes `Timeout::none()` as well.
#[middleware]
pub async fn run_to_the_end(request: Request, next: Next) -> laravel::Result<Response> {
    finished(next.run(request)).await
}

/// What `work` answers, finished though whoever waits for it leaves halfway.
///
/// # Errors
///
/// Fails when the work can't be started or panics.
pub async fn finished<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> laravel::Result<T> {
    let (answer, answered) = oneshot::channel();
    // Under the request's own span, so its trace holds what the work does and the memory it takes.
    let work = work.instrument(tracing::Span::current());
    laravel::task::background(async move {
        // Nobody is left to answer when the browser is gone.
        let _ = answer.send(work.await);

        Ok(())
    })?;

    Ok(answered.await?)
}
