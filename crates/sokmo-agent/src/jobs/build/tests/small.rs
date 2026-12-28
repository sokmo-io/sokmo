//! The memory of a build script on a small server.

use super::super::small::values;
use super::*;

#[test]
fn a_small_server_gives_the_build_script_values_that_need_less_memory() {
    let machine = Machine::new();
    for (total, node, expected) in [
        // Sold with 1, 2 and 4 GB.
        (980_000, "24.24.0", 4),
        (2_014_000, "24.24.0", 4),
        (2_097_152, "20.0.0", 4),
        (2_097_153, "24.24.0", 0),
        (4_009_000, "24.24.0", 0),
        // It would end at once when it finds the last one.
        (980_000, "18.0.0", 3),
        (980_000, "16.20.2", 3),
    ] {
        machine
            .meminfo
            .set(format!("MemTotal:  {total} kB\nMemAvailable: 1 kB\n").leak());
        let values = values(&machine, node).unwrap();
        assert_eq!(values.len(), expected, "{total} {node}: {values:?}");
        assert_eq!(
            values.iter().any(|value| value.starts_with("NODE_OPTIONS=")),
            expected == 4
        );
    }
    machine.meminfo.set("MemAvailable: 1 kB\n");
    assert!(values(&machine, "24.24.0").is_err());
}

#[test]
fn only_the_build_script_gets_them() {
    let machine = Machine::new();
    machine
        .meminfo
        .set("MemTotal: 2000000 kB\nMemAvailable: 1900000 kB\nSwapFree: 1000000 kB\n");
    assert_eq!(machine.with_node("24").problem, None);
    let having: Vec<_> = machine
        .units()
        .iter()
        .map(|unit| {
            ["MALLOC_ARENA_MAX=2", "--max-semi-space-size=2"]
                .iter()
                .all(|value| unit.contains(value))
        })
        .collect();
    assert_eq!(having, [false, false, false, false, true, false]);
}
