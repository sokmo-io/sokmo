//! A range of versions as npm reads it, such as `^20.19 || >=22.12`. The one of Composer has the same signs with other
//! meanings: there, `~24.11` takes 24.12 too.

pub type Version = [u32; 3];

/// Above every version.
const END: Version = [u32::MAX, 0, 0];

/// All versions from `low` on and before `high`.
#[derive(Clone, Copy)]
pub struct Span {
    pub low: Version,
    pub high: Version,
    /// The range names `low` itself, so it is a release and not only a border.
    named: bool,
    /// The range names the last release that it has, as in `<=24.11.1`.
    last: Option<Version>,
}

impl Span {
    const ANY: Self = Self {
        low: [0; 3],
        high: END,
        named: false,
        last: None,
    };

    fn from(low: Version, named: bool) -> Self {
        Self {
            low,
            named,
            ..Self::ANY
        }
    }

    fn until(high: Version) -> Self {
        Self { high, ..Self::ANY }
    }

    fn and(self, other: Self) -> Self {
        let (low, named) = (self.low, self.named).max((other.low, other.named));
        Self {
            low,
            named,
            high: self.high.min(other.high),
            last: self.last.into_iter().chain(other.last).min(),
        }
    }

    /// The oldest release that is surely there and in it. Only a border that no release has to have gives none: then it
    /// is the first one of the next minor version.
    pub fn oldest(self) -> Option<Version> {
        let [major, minor, _] = self.low;
        let first = if self.named { self.low } else { [major, minor + 1, 0] };
        let first = (first < self.high && self.low != [0; 3]).then_some(first);
        first.or(self.last.filter(|last| self.low <= *last && *last < self.high))
    }
}

/// A version of which the end can be missing, such as `24` or `24.x`.
struct Partial {
    major: Option<u32>,
    minor: Option<u32>,
    patch: Option<u32>,
    /// It is from before the release, such as `24.0.0-rc.1`. No build takes one of these.
    early: bool,
}

impl Partial {
    fn read(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(version, _)| version);
        let (numbers, early) = text.split_once('-').map_or((text, None), |(a, b)| (a, Some(b)));
        let mut parts = [None; 3];
        let mut open = false;
        for (at, part) in numbers.split('.').enumerate() {
            let place = parts.get_mut(at)?;
            if matches!(part, "x" | "*") {
                open = true;
            } else if (1..=3).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()) {
                // What stands behind an open part does not count.
                *place = part.parse().ok().filter(|_| !open);
            } else {
                return None;
            }
        }
        let [major, minor, patch] = parts;
        let early = early.is_some_and(|rest| !rest.is_empty());
        (!early || patch.is_some()).then_some(Self {
            major,
            minor,
            patch,
            early,
        })
    }

    fn low(&self) -> Version {
        [self.major, self.minor, self.patch].map(Option::unwrap_or_default)
    }

    /// The first version that this text does not mean.
    fn after(&self) -> Version {
        match (self.major, self.minor, self.patch) {
            (None, ..) => END,
            (Some(major), None, _) => [major + 1, 0, 0],
            (Some(major), Some(minor), None) => [major, minor + 1, 0],
            (Some(major), Some(minor), Some(patch)) => [major, minor, patch + 1],
        }
    }
}

fn compared(sign: &str, version: &Partial) -> Option<Span> {
    let (low, after) = (version.low(), version.after());
    let Some(major) = version.major else {
        return (!matches!(sign, "<" | ">")).then_some(Span::ANY);
    };
    let up_to = |high| Some(Span::from(low, true).and(Span::until(high)));
    match sign {
        "" | "=" if version.early => None,
        "" | "=" => up_to(after),
        ">=" => Some(Span::from(low, true)),
        ">" if version.early => Some(Span::from(low, true)),
        ">" => Some(Span::from(after, version.patch.is_none())),
        "<" => Some(Span::until(low)),
        "<=" if version.early => Some(Span::until(low)),
        "<=" => Some(Span {
            last: version.patch.map(|_| low),
            ..Span::until(after)
        }),
        "~" | "~>" => up_to(version.minor.map_or(after, |minor| [major, minor + 1, 0])),
        "^" => up_to(match version.minor {
            Some(minor) if major == 0 => [0, minor + 1, 0],
            _ => [major + 1, 0, 0],
        }),
        _ => None,
    }
}

/// What stands between two `||`: every part of it has to be true.
fn span(text: &str) -> Option<Span> {
    if let Some((from, to)) = text.split_once(" - ") {
        let (from, to) = (Partial::read(from.trim())?, Partial::read(to.trim())?);
        return Some(compared(">=", &from)?.and(compared("<=", &to)?));
    }
    let mut all = Span::ANY;
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (sign, after) = rest.split_at(rest.find(|c| !"<>=~^".contains(c))?);
        let after = after.trim_start();
        let (version, next) = after.split_at(after.find(char::is_whitespace).unwrap_or(after.len()));
        all = all.and(compared(sign, &Partial::read(version)?)?);
        rest = next.trim_start();
    }
    Some(all)
}

/// Every stretch of versions that the range has. `None` when npm could not read it either.
pub fn spans(text: &str) -> Option<Vec<Span>> {
    let mut spans = text.split("||").map(span).collect::<Option<Vec<_>>>()?;
    spans.retain(|span| span.low < span.high);
    Some(spans)
}
