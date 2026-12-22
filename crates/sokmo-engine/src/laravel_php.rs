//! What is Laravel's own in a PHP site. The units, the socket, the pool, the sandbox and the way
//! folders are closed to Caddy hold for any PHP app, and take these values from here.

use crate::php::PhpVersion;

/// The folder visitors see, inside a release.
pub const PUBLIC: &str = "public";

/// The only PHP file that runs for a visitor, inside [`PUBLIC`].
pub const ENTRY: &str = "index.php";

/// A worker starts again after an hour, which gives back memory a job leaked.
pub const WORKER_ARGS: &str = " --max-time=3600";

/// Folders below `shared` that a release expects, parents first.
pub const FOLDERS: &[&str] = &[
    "storage",
    "storage/app",
    "storage/app/public",
    "storage/app/private",
    "storage/framework",
    "storage/framework/cache",
    "storage/framework/cache/data",
    "storage/framework/sessions",
    "storage/framework/views",
    "storage/logs",
];

/// The one of [`FOLDERS`] whose files visitors may see, through the `public/storage` link.
pub const UPLOADS: &str = "storage/app/public";

/// Runs the app's own commands, such as `queue:work`.
pub fn command(version: PhpVersion, base_dir: &str) -> String {
    format!("/usr/bin/php{version} {base_dir}/current/artisan")
}
