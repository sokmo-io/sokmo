mod confirmed_recently;
mod demo;
mod handle_inertia_requests;
mod served_hosts;
mod status_visitors;
mod team_required;
mod trusted_device;
mod two_factor_required;

pub use confirmed_recently::require_confirmation;
pub use demo::{only_look, open_demo};
pub use handle_inertia_requests::HandleInertiaRequests;
pub use served_hosts::{OwnDomain, check_host, only_from_this_server};
pub use status_visitors::limit_status_visitors;
pub use team_required::require_team;
pub use trusted_device::check_trusted_device;
pub use two_factor_required::require_two_factor;

use crate::http::handlers::{site_favicons, site_log_streams};
use laravel::http::{Next, Request, Response, middleware};

#[middleware]
pub async fn background_request(mut request: Request, next: Next) -> laravel::Result<Response> {
    if request.route_is(site_favicons::show) || request.route_is(site_log_streams::show) {
        // StartSession remembers non-AJAX GETs and Authenticate saves browser URLs for login.
        let headers = request.headers_mut();
        headers.insert("x-requested-with", http::HeaderValue::from_static("XMLHttpRequest"));
        headers.insert("accept", http::HeaderValue::from_static("application/json"));
    }
    Ok(next.run(request).await)
}
