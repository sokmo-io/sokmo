//! TOML from a repository. Its reader and the value it makes use the stack for every level, and a stack that is
//! full ends the whole program.

use toml::{Table, Value};

/// A `Cargo.toml` has about five levels, with a table for each target or tool a few more.
const LEVELS: usize = 32;
/// Room for the deepest text that the reader takes: it stops at 80 brackets and at 80 parts of a name, and one
/// inside the other makes 6,500 levels. Only what is used costs memory.
const STACK: usize = 64 * 1024 * 1024;

/// `None` when it is not TOML, or has more levels than any real file.
pub fn read(text: &str) -> Option<Table> {
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new().stack_size(STACK);
        let read = reader.spawn_scoped(scope, || {
            let table = text.parse::<Table>().ok()?;
            table.values().all(|value| fits(value, LEVELS)).then_some(table)
        });
        read.ok()?.join().ok()?
    })
}

fn fits(value: &Value, levels: usize) -> bool {
    match value {
        Value::Table(table) => levels > 0 && table.values().all(|value| fits(value, levels - 1)),
        Value::Array(list) => levels > 0 && list.iter().all(|value| fits(value, levels - 1)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `parts` names in each key, and `levels` tables inside each other.
    fn nested(parts: usize, levels: usize) -> String {
        let key = vec!["a"; parts].join(".");
        format!("{}b = 1{}", format!("{key} = {{ ").repeat(levels), " }".repeat(levels))
    }

    #[test]
    fn a_text_with_very_many_levels_is_refused_and_ends_nothing() {
        // On a thread as small as those that answer requests.
        let read_there = |text: String| {
            let small = std::thread::Builder::new().stack_size(2 * 1024 * 1024);
            small.spawn(move || read(&text).is_some()).unwrap().join().unwrap()
        };
        assert!(read_there(nested(3, 5)));
        for (parts, levels) in [(3, 20), (79, 1), (79, 78), (2, 200), (200, 2)] {
            assert!(!read_there(nested(parts, levels)), "{parts} {levels}");
        }
        assert!(!read_there("not = = toml".into()));
        let header = vec!["a"; 79].join(".");
        assert!(!read_there(format!("[{header}]\n{}", nested(79, 78))));
    }
}
