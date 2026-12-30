use super::*;

pub(super) const SCHEDULED: &str = "/run/systemd/shutdown/scheduled";
const DAY: u64 = 24 * 60 * 60;
// 30 Dec 2026, 03:30 on a server eight hours ahead of UTC.
const NIGHT: u64 = 1_798_572_600;
/// 29 Dec 2026, 16:00 on that server.
pub(super) const AFTERNOON: [Option<u64>; 4] = [
    Some(1_798_531_200),
    Some(NIGHT - 2 * DAY),
    Some(NIGHT - DAY),
    Some(NIGHT),
];
const RESTART: &str = "USEC=1798572600000000\nWARN_WALL=1\nMODE=reboot\n";

#[test]
fn off_cancels_only_the_next_nightly_reboot() -> Result<()> {
    let host = Machine::default();
    host.files.borrow_mut().insert(SCHEDULED.into(), RESTART.into());
    reboot_window(&host, true)?;
    assert!(host.exists(SCHEDULED)?);
    reboot_window(&host, false)?;
    assert!(!host.exists(SCHEDULED)?);
    assert!(!reboot_enabled(&host)?);
    Ok(())
}

#[test]
fn off_works_on_a_full_disk() -> Result<()> {
    let host = Machine::default();
    reboot_window(&host, true)?;
    host.room.set(Some(0));
    reboot_window(&host, false)?;
    assert!(!reboot_enabled(&host)?);
    Ok(())
}

#[test]
fn off_leaves_other_and_uncertain_plans_alone() -> Result<()> {
    for plan in [
        None,
        Some("MODE=reboot\nUSEC=1798578000000000\n"), // 05:00
        Some("USEC=1798572600000000\nMODE=reboot\nUID=0\nTTY=pts/0\n"), // typed by a person
        Some("MODE=poweroff\nUSEC=1798572600000000\n"),
        Some("MODE=reboot\nUSEC=1798572600000001\n"),
        Some("MODE=reboot\nUSEC=1798572601000000\n"),
        Some("MODE=reboot\nUSEC=1798659000000000\n"), // a night later
        Some("MODE=reboot\nUSEC=18446744073709551616\n"),
        Some("MODE=reboot\nUSEC=broken\n"),
        Some("USEC=1798572600000000\n"),
        Some("MODE=reboot\nMODE=poweroff\nUSEC=1798572600000000\n"),
        Some("MODE=reboot\nUSEC=1798572600000000\nUSEC=1\n"),
        Some("\u{FFFD}"),
    ] {
        let host = Machine::default();
        reboot_window(&host, true)?;
        if let Some(text) = plan {
            host.files.borrow_mut().insert(SCHEDULED.into(), text.into());
        }
        reboot_window(&host, false)?;
        assert!(!reboot_enabled(&host)?);
        assert_eq!(host.config_lossy(SCHEDULED)?.as_deref(), plan);
        assert!(!host.calls.borrow().iter().any(|call| call.contains("shutdown")));
    }
    Ok(())
}

#[test]
fn off_does_not_cancel_a_reboot_when_already_off() -> Result<()> {
    let host = Machine::default();
    host.files.borrow_mut().insert(SCHEDULED.into(), RESTART.into());
    reboot_window(&host, false)?;
    assert!(host.exists(SCHEDULED)?);
    Ok(())
}

#[test]
fn off_finds_the_nightly_reboot_at_any_hour_and_when_the_clock_changes() -> Result<()> {
    let hour = 60 * 60;
    let before = [
        Some(NIGHT - 3 * hour),
        Some(NIGHT - DAY),
        Some(NIGHT),
        Some(NIGHT + DAY),
    ];
    // The clock goes forward, or back, in the night before NIGHT + DAY.
    let spring = [
        Some(NIGHT + hour),
        Some(NIGHT - DAY),
        Some(NIGHT),
        Some(NIGHT + DAY - hour),
    ];
    let autumn = [
        Some(NIGHT + hour),
        Some(NIGHT - DAY),
        Some(NIGHT),
        Some(NIGHT + DAY + hour),
    ];
    // That night has no 03:30.
    let none = [Some(NIGHT + hour), Some(NIGHT - DAY), Some(NIGHT), None];
    let unknown = [None, Some(NIGHT - DAY), Some(NIGHT), Some(NIGHT + DAY)];
    for (nights, planned, cancelled) in [
        (before, NIGHT, true),
        (before, NIGHT + DAY, false),
        // At 03:30 itself the next one is a day later.
        ([Some(NIGHT), before[1], before[2], before[3]], NIGHT + DAY, true),
        (spring, NIGHT + DAY - hour, true),
        (spring, NIGHT + DAY, true),
        (spring, NIGHT + DAY + hour, false),
        (autumn, NIGHT + DAY + hour, true),
        (autumn, NIGHT + DAY, true),
        (autumn, NIGHT + DAY - hour, false),
        (none, NIGHT + DAY, true),
        (unknown, NIGHT, false),
    ] {
        let host = Machine::default();
        reboot_window(&host, true)?;
        host.nights.set(Some(nights));
        let plan = format!("MODE=reboot\nUSEC={planned}000000\n");
        host.files.borrow_mut().insert(SCHEDULED.into(), plan);
        reboot_window(&host, false)?;
        assert_eq!(!host.exists(SCHEDULED)?, cancelled, "{nights:?} {planned}");
    }
    Ok(())
}

#[test]
fn off_that_was_cut_off_goes_on_the_next_time() -> Result<()> {
    for steps in 0.. {
        let host = Machine::default();
        reboot_window(&host, true)?;
        host.files.borrow_mut().insert(SCHEDULED.into(), RESTART.into());
        host.steps.set(Some(steps));
        let finished = reboot_window(&host, false).is_ok();
        host.steps.set(None);
        reboot_window(&host, false)?;
        assert!(!reboot_enabled(&host)?);
        assert!(!host.exists(SCHEDULED)?, "after {steps} steps");
        if finished {
            assert!(steps > 2);
            return Ok(());
        }
    }
    unreachable!()
}

#[test]
fn off_waits_for_an_update_run_that_could_still_plan_a_reboot() -> Result<()> {
    let host = Machine::default();
    reboot_window(&host, true)?;
    let run = crate::host::try_lock(host.daily_lock())?;
    let error = reboot_window(&host, false).unwrap_err().to_string();
    assert_eq!(
        error,
        "The server is looking for updates or installing them. Try again in a few minutes."
    );
    assert!(reboot_enabled(&host)?);
    drop(run);
    reboot_window(&host, false)?;
    assert!(!reboot_enabled(&host)?);
    Ok(())
}

#[test]
fn a_failed_off_keeps_the_setting_and_can_be_repeated() -> Result<()> {
    let host = Machine::default();
    reboot_window(&host, true)?;
    host.files.borrow_mut().insert(SCHEDULED.into(), RESTART.into());
    for failure in ["shutdown -c", "apt-config"] {
        host.reject.set(failure);
        assert!(reboot_window(&host, false).is_err());
        assert!(reboot_enabled(&host)?);
    }
    host.reject.set("");
    reboot_window(&host, false)?;
    assert!(!reboot_enabled(&host)?);
    assert!(!host.exists(SCHEDULED)?);
    Ok(())
}

#[test]
fn off_leaves_a_reboot_replaced_during_the_check() -> Result<()> {
    let host = Machine::default();
    reboot_window(&host, true)?;
    host.files.borrow_mut().insert(SCHEDULED.into(), RESTART.into());
    let later = "MODE=reboot\nUSEC=1798578000000000\n";
    host.replacement_reboot.set(Some(later));
    reboot_window(&host, false)?;
    assert_eq!(host.config(SCHEDULED)?.as_deref(), Some(later));
    Ok(())
}
