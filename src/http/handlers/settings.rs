use crate::models::{Team, User};
use laravel::inertia::{self, Page};
use laravel::prelude::*;

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Team::current(&user).await?;
    Ok(inertia::render("Settings/Profile", ()))
}

pub mod about {
    use super::*;

    pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
        Team::current(&user).await?;
        Ok(inertia::render("Settings/About", ()))
    }
}
