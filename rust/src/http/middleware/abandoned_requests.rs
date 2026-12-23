use laravel::http::{Next, middleware};
use laravel::prelude::*;
use tokio::sync::oneshot;

/// Finishes the request though the browser leaves halfway, as PHP does: a click elsewhere drops the
/// handler here, which between two calls would leave Stripe charged and the plan here unchanged. A
/// deploy waits for it too.
#[middleware]
pub async fn run_to_the_end(request: Request, next: Next) -> laravel::Result<Response> {
    let (answer, answered) = oneshot::channel();
    laravel::task::background(async move {
        // Nobody is left to answer when the browser is gone.
        let _ = answer.send(next.run(request).await);

        Ok(())
    })?;

    Ok(answered.await?)
}
