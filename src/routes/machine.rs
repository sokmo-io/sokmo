use laravel::prelude::*;

use crate::http::handlers::machine;
use crate::http::middleware::only_from_this_server;

/// For programs on the panel's own server.
pub fn routes(route: &mut Router) {
    // Not `.health()`: that answers on every host name, also on the own domain of a status page.
    route.get("/up", machine::up);
    route
        .get(machine::CERTIFICATES, machine::certificate)
        .middleware(only_from_this_server);
}
