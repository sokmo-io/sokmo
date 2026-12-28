//! Whether a plain `cargo build --release` puts Redis into a Laravel for Rust app.

use std::collections::BTreeSet;

use super::RUST_CRATE;

/// `None` when the file does not say it: a feature that is off by itself needs a build that asks for it.
pub(super) fn built_with_redis(cargo: &toml::Table) -> Option<bool> {
    let shared = cargo
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(toml::Value::as_table);
    let shared_crate = |name: &str| {
        shared
            .and_then(|table| table.get(name))
            .filter(|value| is_laravel(name, value))
    };
    let own = cargo.get("dependencies").and_then(toml::Value::as_table);
    let mut names: Vec<&str> = Vec::new();
    for (name, value) in own.into_iter().flatten() {
        let from_workspace = value.get("workspace").and_then(toml::Value::as_bool) == Some(true);
        let shared = shared_crate(name).filter(|_| from_workspace);
        if shared.is_none() && !is_laravel(name, value) {
            continue;
        }
        if has_redis(value) || shared.is_some_and(has_redis) {
            return Some(true);
        }
        names.push(name);
    }
    let features = cargo.get("features").and_then(toml::Value::as_table);
    let leads = |entry: &str| {
        entry
            .strip_suffix("/redis")
            .is_some_and(|name| names.contains(&name.trim_end_matches('?')))
    };
    if by_default(features).into_iter().any(leads) {
        return Some(true);
    }
    let on_request = features
        .into_iter()
        .flatten()
        .flat_map(|(_, list)| strings(list))
        .any(leads);
    // The package that is built is in another file then.
    let elsewhere = names.is_empty()
        || shared
            .into_iter()
            .flatten()
            .any(|(name, value)| is_laravel(name, value) && has_redis(value));
    (!on_request && !elsewhere).then_some(false)
}

fn is_laravel(name: &str, value: &toml::Value) -> bool {
    value.get("package").and_then(toml::Value::as_str).unwrap_or(name) == RUST_CRATE
}

fn has_redis(dependency: &toml::Value) -> bool {
    dependency
        .get("features")
        .into_iter()
        .flat_map(strings)
        .any(|feature| feature == "redis")
}

fn strings(list: &toml::Value) -> impl Iterator<Item = &str> {
    list.as_array().into_iter().flatten().filter_map(toml::Value::as_str)
}

/// Everything that the feature `default` turns on, also through another feature.
fn by_default(features: Option<&toml::Table>) -> BTreeSet<&str> {
    let mut on = BTreeSet::new();
    let mut next = vec!["default"];
    while let Some(name) = next.pop() {
        if on.insert(name)
            && let Some(list) = features.and_then(|features| features.get(name))
        {
            next.extend(strings(list));
        }
    }
    on
}
