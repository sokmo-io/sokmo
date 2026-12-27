//! A server's second public address: IPv6 beside IPv4, or IPv4 beside IPv6. The connect report and every
//! measurement name the addresses the server has, and the panel tries the second one from outside.

use std::net::IpAddr;

use laravel::db;
use laravel::model::{create, update};
use laravel::time::{Dates, ToSpan};
use serde_json::json;

use crate::models::{ActorType, AuditLog, Server};
use crate::services::health_report::Reboot;
use crate::services::public_http::is_own_public;
use crate::services::remote::Remote;

/// How long an answer counts. A little less than a day, so the time of the day does not drift.
const TRIED_FOR_HOURS: i64 = 23;

/// The address of the family that `main` is not.
pub fn beside(main: IpAddr, v4: Option<IpAddr>, v6: Option<IpAddr>) -> Option<IpAddr> {
    let other = if main.is_ipv4() { v6 } else { v4 };
    other.filter(|address| is_own_public(*address))
}

/// Keeps the second address as the measurement tells it, and tries it when it is new or was last tried
/// about a day ago.
pub async fn follow(server: &Server, report: &Reboot, remote: &dyn Remote) -> laravel::Result<()> {
    let second = second(server, report);
    let changed = second != server.second_ip_address;
    let tried_before = laravel::now().minus(TRIED_FOR_HOURS.hours()).timestamp();
    let due = second.is_some() && server.second_ip_checked_at.is_none_or(|at| at <= tried_before);
    if !changed && !due {
        return Ok(());
    }
    let answers = match second {
        Some(address) => remote.answers_outside(address).await,
        None => None,
    };

    db::transaction(async |_| {
        let Some(mut current) = Server::query().lock_for_update().find(server.id).await? else {
            return Ok(());
        };
        // Somebody gave it another address while the panel tried this one.
        if current.ip_address != server.ip_address || current.second_ip_address != server.second_ip_address {
            return Ok(());
        }
        update!(current {
            second_ip_address: second,
            second_ip_answers: answers,
            second_ip_checked_at: second.map(|_| laravel::now().timestamp()),
        })
        .await?;
        // DNS records can name the old address. The first one Sokmo learns is no news.
        if let Some(old) = server.second_ip_address.filter(|_| changed) {
            create!(AuditLog {
                team_id: current.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: "server.address",
                target: &current.name,
                result: "succeeded",
                meta: Some(json!({ "server": server.public_id, "from": old, "to": second })),
            })
            .await?;
        }
        Ok(())
    })
    .await
}

fn second(server: &Server, report: &Reboot) -> Option<IpAddr> {
    let known = server.second_ip_address;
    let reported = if server.ip_address.is_ipv4() {
        &report.public_ipv6
    } else {
        &report.public_ipv4
    };
    match reported.as_deref() {
        None => known,
        // Behind NAT a server does not see its own IPv4 address.
        Some([]) if server.ip_address.is_ipv6() => known,
        // One of several stays the one that the records name.
        Some(all) if known.is_some_and(|known| all.contains(&known)) => known,
        Some(all) => all.first().copied(),
    }
}
