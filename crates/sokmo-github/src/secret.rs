//! A string that never shows up in logs.

use std::fmt;

/// A secret value: a token, a private key, a webhook secret or a signed URL.
///
/// `Debug` and `Display` print `[redacted]`, so a secret inside a struct that is logged with `{:?}` stays hidden.
/// Call [`Secret::expose`] at the one place that needs the real value.
///
/// `==` compares in constant time for values of equal length, so comparing a secret received from outside (such as
/// the manifest flow's `state`) does not leak how many leading bytes matched.
#[derive(Clone)]
pub struct Secret(String);

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        let (left, right) = (self.0.as_bytes(), other.0.as_bytes());
        // The length is not secret; the contents are. Fold every byte so the time does not depend on where the
        // first difference is.
        left.len() == right.len()
            && std::hint::black_box(left.iter().zip(right).fold(0u8, |diff, (a, b)| diff | (a ^ b))) == 0
    }
}

impl Eq for Secret {}

impl Secret {
    /// Wraps a secret value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Returns the real value. Do not log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl<'de> serde::Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;

    #[test]
    fn equality_compares_the_whole_value() {
        assert_eq!(Secret::new("state-abc"), Secret::new("state-abc"));
        assert_ne!(Secret::new("state-abc"), Secret::new("state-abd"));
        assert_ne!(Secret::new("state-abc"), Secret::new("state-ab"));
        assert_ne!(Secret::new(""), Secret::new("x"));
        assert_eq!(Secret::new(""), Secret::new(""));
    }
}
