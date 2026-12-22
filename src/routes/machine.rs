use laravel::prelude::*;

use crate::http::handlers::machine;

/// For programs on the panel's own server. `check_host` decides who can reach them.
pub fn routes(route: &mut Router) {
    // Not `.health()`: that answers on every host name, also on the own domain of a status page.
    route.get("/up", machine::up);
    route.get(machine::CERTIFICATES, machine::certificate);
}
