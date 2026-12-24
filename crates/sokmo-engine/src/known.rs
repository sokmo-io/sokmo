//! Lists from an agent that may be newer than the reader.

use std::ops::Deref;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A list that leaves out the entries this version cannot read, and counts them.
///
/// Servers update the agent by themselves and a panel waits for a person, so an answer with a word
/// from the future is normal. It must not make the rest unreadable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known<T> {
    items: Vec<T>,
    skipped: Vec<serde_json::Value>,
}

impl<T> Known<T> {
    /// How many entries were left out. The reader has to say so.
    pub fn skipped(&self) -> usize {
        self.skipped.len()
    }

    /// Whether an entry that was left out can be about this site.
    pub fn hides(&self, site: u64) -> bool {
        let of = |entry: &serde_json::Value| entry.get("site").and_then(serde_json::Value::as_u64);
        self.skipped.iter().any(|entry| of(entry).is_none_or(|of| of == site))
    }
}

impl<T> Default for Known<T> {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl<T> From<Vec<T>> for Known<T> {
    fn from(items: Vec<T>) -> Self {
        Self {
            items,
            skipped: Vec::new(),
        }
    }
}

impl<T> Deref for Known<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<'a, T> IntoIterator for &'a Known<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

impl<T: Serialize> Serialize for Known<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.items.serialize(serializer)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Known<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut known = Self::default();
        for value in Vec::<serde_json::Value>::deserialize(deserializer)? {
            match T::deserialize(&value) {
                Ok(item) => known.items.push(item),
                Err(_) => known.skipped.push(value),
            }
        }
        Ok(known)
    }
}

/// The same for a single value, for `#[serde(default, deserialize_with = "known::one")]`: a word from
/// the future counts as none.
pub fn one<'de, T: DeserializeOwned, D: Deserializer<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(deserializer)?).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::PhpVersion;

    #[test]
    fn an_entry_from_the_future_is_left_out_and_counted() {
        let list: Known<PhpVersion> = serde_json::from_str(r#"["8.4","8.7",{"new":"shape"},"8.5"]"#).unwrap();
        assert_eq!(&*list, [PhpVersion::V8_4, PhpVersion::V8_5]);
        assert_eq!(list.skipped(), 2);
        assert_eq!(serde_json::to_string(&list).unwrap(), r#"["8.4","8.5"]"#);
        assert!(serde_json::from_str::<Known<PhpVersion>>(r#"{"not":"a list"}"#).is_err());
    }

    #[test]
    fn an_entry_that_was_left_out_counts_for_its_own_site() {
        let hidden = |json: &str| {
            let list: Known<crate::php::SiteExtensions> = serde_json::from_str(json).unwrap();
            (list.len(), list.hides(1), list.hides(2))
        };
        assert_eq!(hidden(r#"[{"site":1,"on":["gmp"]}]"#), (1, false, false));
        assert_eq!(hidden(r#"[{"site":1,"on":["new"]}]"#), (0, true, false));
        assert_eq!(hidden(r#"[{"site":"shop","on":[]}]"#), (0, true, true));
    }
}
