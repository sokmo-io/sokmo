use std::collections::HashSet;

const MAX_LENGTH: usize = 40;
pub const RESERVED: &[&str] = &["panel", "sokmo", "sokmo-panel", "panel-new", "sokmo-build"];

pub fn valid_format(name: &str) -> bool {
    (2..=MAX_LENGTH).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn slugify(raw: &str) -> String {
    let slug = raw
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    if slug.is_empty() {
        "site".into()
    } else if slug.len() == 1 || slug.as_bytes()[0].is_ascii_digit() {
        format!("site-{slug}")
    } else {
        slug
    }
}

pub fn suggest(raw: &str, taken: &HashSet<String>) -> String {
    let base = slugify(raw);
    for n in 1u64.. {
        let suffix = if n == 1 { String::new() } else { format!("-{n}") };
        let prefix = &base[..base.len().min(MAX_LENGTH - suffix.len())];
        let candidate = format!("{}{suffix}", prefix.trim_end_matches('-'));
        if !RESERVED.contains(&candidate.as_str()) && !taken.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sokmo_engine::agent::SiteSpec;

    #[test]
    fn suggests_valid_names_with_room_for_suffixes() {
        let mut taken = HashSet::new();
        for (raw, expected) in [
            ("Sokmo_Hello", "sokmo-hello"),
            ("  sokmo...HELLO--", "sokmo-hello-2"),
            ("Sokmo Hello", "sokmo-hello-3"),
            ("42", "site-42"),
            ("X", "site-x"),
            ("界", "site"),
            ("panel", "panel-2"),
        ] {
            let name = suggest(raw, &taken);
            assert_eq!(name, expected);
            assert!(valid_format(&name));
            taken.insert(name);
        }
        let long = format!("{}-more", "a".repeat(37));
        taken.insert(suggest(&long, &taken));
        assert_eq!(suggest(&long, &taken), format!("{}-2", "a".repeat(37)));
    }

    #[test]
    fn panel_names_fit_agent_registrations() {
        for bad in [
            "",
            "a",
            "Aa",
            "a_b",
            "a.b",
            "a b",
            "a--b",
            "-ab",
            "ab-",
            "0a",
            "a界",
            "ab\n",
            &"a".repeat(41),
        ] {
            assert!(!valid_format(bad), "{bad:?}");
        }
        for name in ["ab", "a1", "a-b-2", "root", "panel-2", "systemd-app", &"a".repeat(40)]
            .into_iter()
            .chain(RESERVED.iter().copied())
        {
            let spec = SiteSpec {
                id: 1,
                owner: "owner-1".into(),
                user: Some("app".into()),
                database: None,
                database_kind: Default::default(),
                share_with: None,
                slug: name.into(),
                domain: "different.example".into(),
                aliases: vec![],
                www_redirect: false,
                port: 8001,
                binary_name: "app".into(),
                workers: 1,
                queues: vec![],
                horizon: false,
                runtime: None,
                php: None,
                php_settings: Default::default(),
                php_extensions: Default::default(),
                php_extensions_until: None,
                php_extensions_held: Default::default(),
                redirects: vec![],
                arrival: Default::default(),
                web_server: Default::default(),
            };
            assert!(valid_format(name));
            // A site from before builds can have the name of their user, and stays as it is.
            let refused = RESERVED.contains(&name) && name != "sokmo-build";
            assert_eq!(spec.target().is_err(), refused, "{name}");
        }
    }
}
