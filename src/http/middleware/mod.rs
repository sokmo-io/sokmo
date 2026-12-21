mod handle_inertia_requests;
mod two_factor_required;

pub use handle_inertia_requests::HandleInertiaRequests;
pub use two_factor_required::require_two_factor;

use laravel::http::{Next, Request, Response, middleware};

#[middleware]
pub async fn favicon_request(mut request: Request, next: Next) -> laravel::Result<Response> {
    if request.route_is(crate::http::handlers::site_favicons::show) {
        // StartSession remembers non-AJAX GETs and Authenticate saves browser URLs for login.
        let headers = request.headers_mut();
        headers.insert("x-requested-with", http::HeaderValue::from_static("XMLHttpRequest"));
        headers.insert("accept", http::HeaderValue::from_static("application/json"));
    }
    Ok(next.run(request).await)
}
