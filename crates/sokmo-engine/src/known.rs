//! Answers from an agent that may be newer than the reader.

use std::collections::BTreeMap;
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

/// For `#[serde(skip_serializing_if = "known::is_empty")]`.
pub fn is_empty<T>(list: &Known<T>) -> bool {
    list.items.is_empty()
}

/// The same for a single value, for `#[serde(default, deserialize_with = "known::one")]`: a word from
/// the future counts as none.
pub fn one<'de, T: DeserializeOwned, D: Deserializer<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(deserializer)?).ok())
}

/// The same for a map: an entry with a word from the future on either side is left out. The second answer is
/// whether there was one. The reader has to say so.
pub fn map<K: DeserializeOwned + Ord, V: DeserializeOwned>(
    entries: BTreeMap<String, serde_json::Value>,
) -> (BTreeMap<K, V>, bool) {
    let all = entries.len();
    let known = entries.into_iter().filter_map(|(key, value)| {
        let key = serde_json::from_value(serde_json::Value::String(key)).ok()?;
        Some((key, serde_json::from_value(value).ok()?))
    });
    let known: BTreeMap<K, V> = known.collect();
    let skipped = known.len() < all;
    (known, skipped)
}

/// Why an answer of the agent could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// It is whole, and in a form that this version does not know: the agent is newer.
    Newer,
    /// It was cut off, or the agent did not write it.
    Garbled,
}

/// Reads an answer of the agent.
pub fn read<T: DeserializeOwned>(output: &str) -> Result<T, Unread> {
    use serde_json::Value;

    serde_json::from_str(output.trim()).map_err(|_| match serde_json::from_str(output.trim()) {
        Ok(Value::Object(_) | Value::Array(_)) => Unread::Newer,
        _ => Unread::Garbled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::PhpVersion;

    #[test]
    fn a_whole_answer_in_a_new_form_is_not_one_that_was_cut_off() {
        let of = read::<Known<PhpVersion>>;
        assert_eq!(of(" [\"8.4\"]\n").unwrap().len(), 1);
        assert_eq!(of(r#"{"versions":["8.4"]}"#), Err(Unread::Newer));
        for text in ["", "[\"8.4\"", "Error: Unknown operation", "8.4", "null"] {
            assert_eq!(of(text), Err(Unread::Garbled), "{text}");
        }
    }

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
