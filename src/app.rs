use laravel::cookie::EncryptCookies;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{SecurityHeaders, TrustHosts};
use laravel::{Application, inertia, model};

use crate::config::sokmo::Sokmo;
use crate::http::middleware::{
    HandleInertiaRequests, check_host, check_trusted_device, only_look, open_demo, require_team, require_two_factor,
};
use crate::models::User;
use crate::routes;
use crate::services::cookies;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_config(|config, _| {
            cookies::configure_session(config);
            // The panel serves its own files: public status pages allow scripts and styles from nowhere else.
            config.app.asset_url = None;
        })
        .with_ticks(|ticks, _| crate::notifications::worker_signs(ticks))
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .routes(routes::mcp::routes)
                .routes(routes::status::routes)
                .routes(routes::machine::routes);
        })
        .with_views(|views, config| {
            let public = config.app.public_path("");
            views.minijinja(move |environment| {
                let public = public.clone();
                environment.add_function("panel_fonts", move || crate::support::fonts::addresses(&public));
            });
        })
        .with_errors(|errors, _| {
            // A failed form is kept in the session; storage keys, API tokens and a site's
            // environment values must not be.
            errors.dont_flash(["access_key", "secret_key", "api_token", "value", "entries"]);
        })
        .with_middleware(|middleware, config| {
            let sokmo = config.section::<Sokmo>();
            // Not on other panels, where each step of the way costs stack.
            let demo = sokmo.demo;
            // The panel runs behind a proxy on the same machine (a web server in production, a tunnel such
            // as cloudflared in development). Trusting loopback lets it see the client's real IP
            // and the https:// scheme, so redirects and URLs it builds stay on https.
            middleware.trust_proxies(sokmo.trusted_proxies());
            middleware
                .remove::<TrustHosts>()
                .remove::<SecurityHeaders>()
                .prepend(check_host)
                .prepend(SecurityHeaders);
            middleware.replace(EncryptCookies::except([crate::http::daily::ZONE_COOKIE]));
            middleware.web(|web| {
                web.prepend(crate::http::middleware::background_request)
                    .append(check_trusted_device);
                if demo {
                    web.append(open_demo);
                }
                web.append(inertia::middleware(HandleInertiaRequests));
                if demo {
                    web.append(only_look);
                }
                web.append(require_two_factor).append(require_team);
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
