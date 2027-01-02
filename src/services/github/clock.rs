//! GitHub's clock and ours. A push has GitHub's time, and what people choose in the panel has ours.

use laravel::time::Timestamp;
use laravel::time::fmt::rfc2822::DateTimeParser;

/// How many seconds the two clocks may be apart.
pub const MOST_APART: i64 = 5 * 60;

static DATES: DateTimeParser = DateTimeParser::new();

/// How many seconds GitHub's clock is at most ahead of ours, from the `Date` header of an answer. Below zero when it is
/// behind. GitHub wrote it at some moment after the question, so a slow answer leaves more room and never less, up to
/// [`MOST_APART`]. Without a date, or with one that is further behind than that, nobody knows the difference, and it
/// counts as none.
pub fn most_ahead(asked: Timestamp, date: Option<&str>) -> i64 {
    let Some(theirs) = date.and_then(|date| DATES.parse_timestamp(date).ok()) else {
        return 0;
    };
    // The header has whole seconds, so that one can be almost over.
    let most = theirs.as_second() + 1 - asked.as_second();
    if most < -MOST_APART { 0 } else { most.min(MOST_APART) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_of_an_answer_says_how_far_the_clocks_are_apart_at_most() {
        for (date, seconds) in [
            ("Sun, 03 Jan 2027 10:00:00 GMT", 1),
            ("Sun, 03 Jan 2027 10:02:00 GMT", 121),
            ("Sun, 03 Jan 2027 09:59:30 GMT", -29),
            ("Sun, 03 Jan 2027 10:04:59 GMT", 300),
            // A slow answer of a clock that is almost five minutes ahead.
            ("Sun, 03 Jan 2027 10:05:10 GMT", 300),
            ("Thu, 01 Jan 2099 00:00:00 GMT", 300),
        ] {
            let found = most_ahead("2027-01-03T10:00:00.9Z".parse().unwrap(), Some(date));
            assert_eq!(found, seconds, "{date}");
        }
    }

    #[test]
    fn a_date_that_says_nothing_useful_changes_nothing() {
        let now = "2027-01-03T10:00:00Z".parse().unwrap();
        assert_eq!(most_ahead(now, None), 0);
        let long = "9".repeat(100_000);
        for date in [
            "",
            "soon",
            "1767434400",
            "2027-01-03T10:02:00Z",
            "Sun, 03 Jan 2027",
            "Sun, 32 Jan 2027 10:02:00 GMT",
            "Mon, 03 Jan 2027 10:02:00 GMT",
            "Sun, 03 Jan 2027 09:54:58 GMT",
            "Thu, 01 Jan 1970 00:00:00 GMT",
            // Later than a time can be here.
            "Fri, 31 Dec 9999 23:59:59 GMT",
            "Sun, 03 Jan 2027 10:02:00 GMT\0",
            &long,
        ] {
            assert_eq!(most_ahead(now, Some(date)), 0, "{}", &date[..date.len().min(40)]);
        }
    }
}
