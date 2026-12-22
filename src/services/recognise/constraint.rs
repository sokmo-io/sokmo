//! Composer's version constraints, as far as an app uses them to say which PHP it runs on.

type Version = (u32, u32, u32);

/// Whether the newest release of PHP `major.minor` fits. `None` when the text is not a constraint
/// this reads.
pub fn allows(constraint: &str, major: u32, minor: u32) -> Option<bool> {
    // A server gets the newest release of its version, so the last number is as high as it goes.
    let version = (major, minor, u32::MAX);
    let mut fits = false;
    for any in constraint.split('|').map(str::trim).filter(|part| !part.is_empty()) {
        fits |= all(any, version)?;
    }
    (!constraint.trim_matches(['|', ' ']).is_empty()).then_some(fits)
}

fn all(part: &str, version: Version) -> Option<bool> {
    if let Some((from, to)) = part.split_once(" - ") {
        let (from, _) = number(from)?;
        let (to, given) = number(to)?;
        return Some(
            version >= from
                && if given == 3 {
                    version <= to
                } else {
                    version < next(to, given)
                },
        );
    }
    let part = part.replace(',', " ");
    let mut words = part.split_whitespace().peekable();
    let mut fits = true;
    while let Some(word) = words.next() {
        // `>= 8.3` is one condition, with a space in it.
        let word = if word.trim_matches(['<', '>', '=', '!', '~', '^']).is_empty() {
            format!("{word}{}", words.next()?)
        } else {
            word.to_owned()
        };
        fits &= one(&word, version)?;
    }
    Some(fits)
}

fn one(word: &str, version: Version) -> Option<bool> {
    let word = word.split('@').next()?;
    let split = word.find(|c: char| !matches!(c, '<' | '>' | '=' | '!' | '~' | '^'))?;
    let (sign, text) = word.split_at(split);
    if text == "*" {
        return Some(true);
    }
    let (wanted, given) = number(text)?;
    Some(match sign {
        "^" => version >= wanted && version.0 == wanted.0,
        "~" => version >= wanted && version < next(wanted, given.saturating_sub(1).max(1)),
        ">=" => version >= wanted,
        ">" => version > wanted,
        "<=" => version <= wanted,
        "<" => version < wanted,
        "!=" | "<>" => !same(version, wanted, given),
        "" | "=" | "==" => same(version, wanted, given),
        _ => return None,
    })
}

/// An app that names one release, such as `8.4.3`, means its version: `8.4`.
fn same(version: Version, wanted: Version, given: usize) -> bool {
    version.0 == wanted.0 && (given < 2 || version.1 == wanted.1)
}

/// The first version after every one that starts with the first `given` numbers.
fn next(version: Version, given: usize) -> Version {
    match given {
        0 | 1 => (version.0.saturating_add(1), 0, 0),
        2 => (version.0, version.1.saturating_add(1), 0),
        _ => (version.0, version.1, version.2.saturating_add(1)),
    }
}

/// `8.4`, `v8.4.1`, `8.*` or `8.4.x-dev`, and how many numbers it gives.
fn number(text: &str) -> Option<(Version, usize)> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let text = text.split(['-', '+']).next()?;
    let mut numbers = [0; 3];
    let mut given = 0;
    for (index, part) in text.split('.').enumerate() {
        if matches!(part, "*" | "x" | "X") {
            break;
        }
        let value = part.parse().ok()?;
        // PHP has no fourth number, but Composer accepts one.
        if let Some(slot) = numbers.get_mut(index) {
            *slot = value;
            given = index + 1;
        }
    }
    (given > 0).then_some(((numbers[0], numbers[1], numbers[2]), given))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which of PHP 8.2 to 8.6 fit.
    fn fits(constraint: &str) -> Option<Vec<u32>> {
        let mut minors = Vec::new();
        for minor in 2..=6 {
            if allows(constraint, 8, minor)? {
                minors.push(minor);
            }
        }
        Some(minors)
    }

    #[test]
    fn the_constraints_people_write() {
        for (constraint, minors) in [
            ("^8.3", vec![3, 4, 5, 6]),
            ("^8.2|^8.3", vec![2, 3, 4, 5, 6]),
            ("^7.4 || ^8.0", vec![2, 3, 4, 5, 6]),
            ("^7.4", vec![]),
            ("~8.3", vec![3, 4, 5, 6]),
            ("~8.3.0", vec![3]),
            ("~8.3.0 || ~8.4.0", vec![3, 4]),
            (">=8.3", vec![3, 4, 5, 6]),
            (">= 8.3 < 8.5", vec![3, 4]),
            (">=8.2,<8.5", vec![2, 3, 4]),
            (">8.3 <=8.5", vec![3, 4]),
            ("8.4.*", vec![4]),
            ("8.*", vec![2, 3, 4, 5, 6]),
            ("8.4", vec![4]),
            ("8.4.3", vec![4]),
            ("=8.5.0", vec![5]),
            ("8.2 - 8.4", vec![2, 3, 4]),
            ("*", vec![2, 3, 4, 5, 6]),
            ("^8.2 !=8.4", vec![2, 3, 5, 6]),
            ("^8.4@dev", vec![4, 5, 6]),
            ("8.5.x-dev", vec![5]),
            ("^9.0", vec![]),
        ] {
            assert_eq!(fits(constraint), Some(minors), "{constraint}");
        }
    }

    #[test]
    fn anything_else_is_not_guessed() {
        for constraint in [
            "",
            " ",
            "||",
            "php",
            "^",
            ">=",
            "dev-main",
            "=>8.3",
            "8..3",
            "^99999999999999",
        ] {
            assert_eq!(allows(constraint, 8, 4), None, "{constraint:?}");
        }
        assert_eq!(allows("^4294967295", 8, 4), Some(false));
        assert_eq!(allows("~4294967295.4294967295.4294967295", 8, 4), Some(false));
    }
}
