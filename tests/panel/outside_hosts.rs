//! Every outside host that the code names is on the page that tells people what their panel sends out.
//! Only names in the code count. An address that a person fills in has no name here.

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;

const PAGE: &str = include_str!("../../docs/connections.md");

/// They look like hosts, but nothing opens them: two XML formats, a package source, a Go module and the first
/// line of a file that Git LFS left in place of another.
const ONLY_NAMES: [&str; 5] = [
    "www.w3.org",
    "s3.amazonaws.com",
    "deb.sury.org",
    "go.laravel.com",
    "git-lfs.github.com",
];

/// Without `://` in front, only these endings make a host. `restore.run` and `disk.sh` are code and files.
const ENDINGS: [&str; 8] = ["com", "org", "net", "io", "dev", "ai", "cloud", "eu"];

/// What makes a browser load something. A plain link opens only when somebody presses it.
const LOADS: [&str; 7] = [
    "src=",
    "url(",
    "fetch(",
    "@import",
    "<link",
    "EventSource(",
    "WebSocket(",
];

fn is_host(before: &str, word: &str, after: &str) -> bool {
    if let Ok(ip) = word.parse::<Ipv4Addr>() {
        let ours = ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified();
        return !ours && !ip.is_documentation() && (before.ends_with("://") || after.starts_with(':'));
    }
    let labels: Vec<&str> = word.split('.').collect();
    let ending = labels[labels.len() - 1];
    let reserved = ["test", "example", "invalid", "localhost"].contains(&ending)
        || labels.ends_with(&["example", "com"])
        || labels.ends_with(&["example", "net"])
        || labels.ends_with(&["example", "org"]);
    let known = before.ends_with("://") || (!before.ends_with(['@', '/']) && ENDINGS.contains(&ending));
    labels.len() > 1
        && labels.iter().all(|label| !label.is_empty())
        && ending.bytes().all(|byte| byte.is_ascii_lowercase())
        && !reserved
        && known
        && !after.starts_with('(')
}

/// The hosts in one line of code, without its comment.
fn hosts(line: &str) -> Vec<String> {
    let line = line.trim();
    if line.starts_with("//") || line.starts_with('#') || line.starts_with('*') {
        return Vec::new();
    }
    let line = line.split(" // ").next().unwrap_or(line);
    let part = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = line[at..].find(part).map(|next| at + next) {
        let end = line[start..].find(|c| !part(c)).map_or(line.len(), |next| start + next);
        let word = line[start..end].trim_end_matches('.');
        if is_host(&line[..start], word, &line[end..]) {
            found.push(word.to_owned());
        }
        at = end;
    }
    found
}

fn read(folder: &Path, found: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "examples" {
                read(&path, found);
            }
            continue;
        }
        let skipped = name == "tests.rs" || name.contains(".test.") || name.ends_with(".md") || name.ends_with(".asc");
        let Some(code) = (!skipped).then(|| fs::read_to_string(&path).ok()).flatten() else {
            continue;
        };
        let page = path.components().any(|part| part.as_os_str() == "resources");
        let (mut marked, mut tests) = (false, false);
        for (number, line) in code.lines().enumerate() {
            // `mod tests` is the last thing in a file. A module of tests with another name ends at its brace.
            if marked && line == "mod tests {" {
                break;
            }
            tests = (tests && line != "}") || (marked && line.starts_with("mod ") && line.ends_with('{'));
            marked = line.starts_with("#[cfg(test)]");
            if tests {
                continue;
            }
            if page && !LOADS.iter().any(|load| line.contains(load)) {
                continue;
            }
            for host in hosts(line) {
                let place = format!("{}:{}", path.display(), number + 1);
                found.entry(host).or_insert(place);
            }
        }
    }
}

#[test]
fn every_outside_host_is_on_the_page() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = BTreeMap::new();
    for folder in ["src", "ops", "resources"] {
        read(&root.join(folder), &mut found);
    }
    for member in fs::read_dir(root.join("crates")).unwrap() {
        read(&member.unwrap().path().join("src"), &mut found);
    }
    assert!(
        found.contains_key("api.github.com"),
        "the search finds nothing any more"
    );

    let missing: Vec<_> = found
        .iter()
        .filter(|(host, _)| !ONLY_NAMES.contains(&host.as_str()) && !PAGE.contains(&format!("`{host}`")))
        .map(|(host, place)| format!("{host} in {place}"))
        .collect();
    assert!(
        missing.is_empty(),
        "Say in docs/connections.md what goes to these hosts, why, and how to turn it off:\n{}",
        missing.join("\n")
    );
}

#[test]
fn a_host_is_told_from_code_files_and_comments() {
    for (line, expected) in [
        (
            r#"const API: &str = "https://api.acme.travel/v1";"#,
            vec!["api.acme.travel"],
        ),
        (r#"("github.com", 443)"#, vec!["github.com"]),
        ("curl -fsS https://get.acme.sh | sh", vec!["get.acme.sh"]),
        (r#"default = "9.9.9.9:53,10.0.0.1:53""#, vec!["9.9.9.9"]),
        (r#"client.get(url) // see https://acme.com"#, vec![]),
        ("//! From https://acme.com", vec![]),
        (r#"format!("https://{domain}/")"#, vec![]),
        (r#""ada@acme.com", "shop.example.com", "version 1.2.3.4""#, vec![]),
        ("restore.run(site.page).await; step.sh", vec![]),
    ] {
        assert_eq!(hosts(line), expected, "{line}");
    }
}
