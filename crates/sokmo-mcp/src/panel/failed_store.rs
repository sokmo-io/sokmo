use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where the app records its failed jobs, as far as its environment says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailedStore {
    /// In the table `failed_jobs` of the site's database, which is what Sokmo reads.
    Here,
    /// Only the app can tell.
    #[default]
    Unknown,
    /// In another table, another database or no database.
    Elsewhere,
}

impl FailedStore {
    #[must_use]
    pub const fn prefer_elsewhere_then_unknown(self, other: Self) -> Self {
        match (self, other) {
            (Self::Elsewhere, _) | (_, Self::Elsewhere) => Self::Elsewhere,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Here, Self::Here) => Self::Here,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FailedStore::{Elsewhere, Here, Unknown};

    #[test]
    fn elsewhere_wins_over_unknown_and_only_two_here_answers_agree_on_here() {
        for (left, right, expected) in [
            (Here, Here, Here),
            (Here, Unknown, Unknown),
            (Here, Elsewhere, Elsewhere),
            (Unknown, Here, Unknown),
            (Unknown, Unknown, Unknown),
            (Unknown, Elsewhere, Elsewhere),
            (Elsewhere, Here, Elsewhere),
            (Elsewhere, Unknown, Elsewhere),
            (Elsewhere, Elsewhere, Elsewhere),
        ] {
            assert_eq!(
                left.prefer_elsewhere_then_unknown(right),
                expected,
                "{left:?} and {right:?}"
            );
        }
    }
}
