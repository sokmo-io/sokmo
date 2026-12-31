mod demo;
mod demo_past;
pub mod fleet;

use laravel::db::seeder;

pub use demo::demo;
pub use demo_past::demo_past;
pub use fleet::{fleet, old_fleet};

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    demo().await
}
