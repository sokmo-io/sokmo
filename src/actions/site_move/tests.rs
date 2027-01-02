use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde_json::json;
use sokmo_engine::php::PhpVersion;

use super::fit::{Agent, Host, Needs, Reading, destinations};
use super::{State, disk_needed};
use crate::models::{METRICS_FRESH_SECONDS, Provider, ServerRole};

#[test]
fn room_includes_two_copies_and_two_gibibytes() {
    assert_eq!(disk_needed(Some(100)), Some(2_147_483_848));
    assert_eq!(disk_needed(None), None);
    assert_eq!(disk_needed(Some(-1)), None);
    assert_eq!(disk_needed(Some(i64::MAX)), None);
}

fn needs() -> Needs<'static> {
    Needs {
        site: "shop",
        php: Some(PhpVersion::V8_4),
        postgres: Some(18),
        disk: disk_needed(Some(100)),
    }
}

fn now() -> Timestamp {
    "2026-12-01T12:00:00Z".parse().unwrap()
}

fn reading() -> Reading {
    Reading {
        at: now(),
        memory: Some(512 << 20),
        disk: needs().disk,
        room_for_php: Some(true),
        no_memory_to_build: None,
    }
}

fn host() -> Host<'static> {
    Host {
        id: Uuid::nil(),
        name: "web-2",
        provider: Provider::Hetzner,
        role: ServerRole::AppDatabase,
        agent: Agent::Ready,
        conflict: None,
        away: None,
        postgres: Some(18),
        has_php: true,
        has_installation: false,
        reading: Some(reading()),
    }
}

fn check(needs: Needs<'_>, host: Host<'_>, state: State, why: &str) {
    let rows = destinations(&needs, [host], now());
    let row = &rows[0];
    assert_eq!(row.state, state);
    assert!(!row.suggested && row.installs.is_empty());
    let reason = row.reason.as_deref().unwrap();
    assert!(
        reason.contains("shop") && reason.contains("web-2") && reason.contains(why),
        "{reason}"
    );
    assert!(reason.chars().count() <= 90);
}

#[test]
fn roles_versions_and_agents_can_rule_out_even_a_busy_server() {
    for (role, why) in [
        (ServerRole::Database, "apps"),
        (ServerRole::App, "databases"),
        (ServerRole::Unknown, "panel"),
    ] {
        check(needs(), Host { role, ..host() }, State::DoesNotFit, why);
    }
    let old = Host {
        postgres: Some(16),
        away: Some("Wait until web-2 is ready.".into()),
        ..host()
    };
    check(needs(), old, State::DoesNotFit, "PostgreSQL 16");
    for (agent, why) in [
        (Agent::Missing, "switch"),
        (Agent::Old, "update"),
        (Agent::Newer, "panel"),
    ] {
        check(needs(), Host { agent, ..host() }, State::DoesNotFit, why);
    }
    for reason in [
        "Wait until web-2 is ready.",
        "web-2 does not answer now. Try again when it does.",
    ] {
        check(
            needs(),
            Host {
                away: Some(reason.into()),
                ..host()
            },
            State::DoesNotFit,
            reason,
        );
    }
}

#[test]
fn either_disk_or_memory_can_be_too_small() {
    for (read, why) in [
        (
            Reading {
                disk: Some(2_147_483_847),
                ..reading()
            },
            "disk",
        ),
        (
            Reading {
                memory: Some((45 << 20) - 1),
                ..reading()
            },
            "memory",
        ),
        (
            Reading {
                room_for_php: Some(false),
                ..reading()
            },
            "memory",
        ),
    ] {
        check(
            needs(),
            Host {
                reading: Some(read),
                ..host()
            },
            State::DoesNotFit,
            why,
        );
    }
}

#[test]
fn a_server_that_cannot_build_the_site_does_not_fit() {
    let reason = "web-2 needs more memory to build shop. Choose another server or build with GitHub Actions.";
    let small = |at| Host {
        reading: Some(Reading {
            at,
            no_memory_to_build: Some(reason.into()),
            ..reading()
        }),
        ..host()
    };
    check(needs(), small(now()), State::DoesNotFit, reason);
    // The server can have more memory since.
    let old = now().minus((METRICS_FRESH_SECONDS + 1).seconds());
    check(needs(), small(old), State::Unknown, "Wait");
}

#[test]
fn missing_numbers_and_old_readings_never_fit() {
    for needs in [
        Needs {
            postgres: None,
            ..needs()
        },
        Needs { disk: None, ..needs() },
        Needs { php: None, ..needs() },
    ] {
        check(needs, host(), State::Unknown, "Wait");
    }
    check(
        needs(),
        Host {
            postgres: None,
            ..host()
        },
        State::Unknown,
        "Wait",
    );
    check(
        needs(),
        Host {
            agent: Agent::Unknown,
            ..host()
        },
        State::Unknown,
        "Wait",
    );
    let old = now().minus((METRICS_FRESH_SECONDS + 1).seconds());
    for reading in [
        None,
        Some(Reading { at: old, ..reading() }),
        Some(Reading {
            disk: None,
            ..reading()
        }),
        Some(Reading {
            memory: None,
            ..reading()
        }),
        Some(Reading {
            room_for_php: None,
            ..reading()
        }),
    ] {
        check(needs(), Host { reading, ..host() }, State::Unknown, "Wait");
    }
}

#[test]
fn same_or_newer_postgres_fits_and_only_missing_php_is_installed() {
    let boundary = now().minus(METRICS_FRESH_SECONDS.seconds());
    let read = Reading {
        memory: Some(45 << 20),
        at: boundary,
        ..reading()
    };
    let install = Host {
        postgres: Some(19),
        has_php: false,
        reading: Some(read),
        ..host()
    };
    let rows = destinations(&needs(), [host(), install], now());
    assert_eq!(rows[0].state, State::Fits);
    assert!(rows[0].installs.is_empty() && rows[0].reason.is_none());
    assert_eq!(
        json!(rows[1]),
        json!({
            "id": Uuid::nil(), "name": "web-2", "provider": "hetzner", "free_memory_bytes": 45 << 20,
            "free_disk_bytes": 2_147_483_848_i64, "measured_at": boundary, "state": "fits_after_install",
            "installs": ["PHP 8.4"], "reason": null, "suggested": false, "has_installation": false
        })
    );
}

#[test]
fn suggest_one_with_the_most_free_memory_including_after_install() {
    let more = Reading {
        memory: Some(768 << 20),
        ..reading()
    };
    let big = Host {
        has_php: false,
        reading: Some(more),
        ..host()
    };
    let old = Host {
        postgres: Some(16),
        reading: Some(Reading {
            memory: Some(1024 << 20),
            ..reading()
        }),
        ..host()
    };
    let rows = destinations(&needs(), [host(), big, old], now());
    assert_eq!(
        rows.iter().map(|row| row.suggested).collect::<Vec<_>>(),
        [false, true, false]
    );
    let tied = destinations(&needs(), [host(), host()], now());
    assert!(tied[0].suggested && !tied[1].suggested);
    assert!(destinations(&needs(), [host()], now())[0].suggested);
    assert!(destinations(&needs(), [], now()).is_empty());
}

#[test]
fn a_destination_says_whether_it_has_an_old_installation() {
    let mut former = host();
    former.has_installation = true;
    let rows = destinations(&needs(), [host(), former], now());
    assert_eq!(json!(rows[0])["has_installation"], false);
    assert_eq!(json!(rows[1])["has_installation"], true);
}
