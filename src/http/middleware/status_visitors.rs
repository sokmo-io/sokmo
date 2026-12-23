use laravel::cache;
use laravel::http::{Next, Request, Response, middleware};
use laravel::time::ToSpan;

/// Requests a visitor may send to status pages in a minute.
pub const PER_MINUTE: i64 = 60;

/// `Throttle` counts in the default cache store, which can be the database. A public page that many
/// people open during an outage must not write there for each of them, so this counts in memory.
#[middleware]
pub async fn limit_status_visitors(request: Request, next: Next) -> laravel::Result<Response> {
    let key = format!("status-visitor:{}", request.ip_network());
    let sent = cache::store("memory")?.increment_or_add(&key, 1, 1.minute()).await?;
    if sent > PER_MINUTE {
        return Err(laravel::abort(429).with_header("retry-after", "60"));
    }
    Ok(next.run(request).await)
}
