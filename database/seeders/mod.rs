mod demo;
pub mod fleet;

use laravel::db::seeder;

pub use demo::demo;
pub use fleet::fleet;

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    demo().await
}
