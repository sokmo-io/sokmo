use laravel::auth::Auth;
use laravel::db;
use laravel::inertia::{self, Inertia};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::http::handlers::{sessions, two_factor};
use crate::models::{AuditLog, RememberedDevice, User};
use crate::services::trusted_devices;

#[derive(Serialize)]
pub struct Device {
    id: Uuid,
    name: String,
    ip_address: Option<String>,
    last_used_at: Timestamp,
    expires_at: Timestamp,
    is_current: bool,
}

pub async fn list(user: &User, session: &Session) -> laravel::Result<Vec<Device>> {
    let current = trusted_devices::current_id(session);
    Ok(RememberedDevice::for_user(user.id)
        .await?
        .into_iter()
        .map(|device| Device {
            id: device.public_id,
            name: device.name,
            ip_address: device.ip_address,
            last_used_at: device.last_used_at,
            expires_at: device.expires_at,
            is_current: current == Some(device.id),
        })
        .collect())
}

pub async fn destroy(
    auth: Auth<User>,
    Authenticated(user): Authenticated<User>,
    session: Session,
    inertia: Inertia,
    device: RememberedDevice,
) -> laravel::Result<Response> {
    if device.user_id != user.id {
        return Err(laravel::abort(404));
    }
    let is_current = trusted_devices::current_id(&session) == Some(device.id);
    let name = device.name.clone();
    db::transaction(async |_| {
        device.delete().await?;
        AuditLog::user(&user, "device.forget", &name, "succeeded", None).await?;
        Ok(())
    })
    .await?;
    if is_current {
        return sessions::end(&auth, &inertia).await;
    }
    inertia::flash("success", format!("Signed out {name}."))?;
    Ok(redirect!(two_factor::show).into_response())
}

pub mod everywhere {
    use super::*;

    pub async fn destroy(
        auth: Auth<User>,
        Authenticated(user): Authenticated<User>,
        inertia: Inertia,
    ) -> laravel::Result<Response> {
        db::transaction(async |_| {
            let mut user = user.lock_for_security().await?;
            trusted_devices::sign_out_everywhere(&mut user).await?;
            AuditLog::user(&user, "sessions.revoke", &user.email, "succeeded", None).await?;
            Ok(())
        })
        .await?;
        sessions::end(&auth, &inertia).await
    }
}
