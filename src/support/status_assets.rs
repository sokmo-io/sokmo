//! The built files that a public status page loads. Its own domain gives out these and no other.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use serde::Deserialize;

const ENTRIES: [&str; 2] = ["resources/css/status-page.css", "resources/js/status-page.ts"];

#[derive(Deserialize)]
struct Chunk {
    file: String,
    #[serde(default)]
    css: Vec<String>,
    #[serde(default)]
    assets: Vec<String>,
    #[serde(default)]
    imports: Vec<String>,
}

/// The files of the build that was read last, and when that build was made.
static KNOWN: Mutex<Option<(SystemTime, HashSet<String>)>> = Mutex::new(None);

/// Whether `path`, such as `/build/assets/status-page-1.css`, belongs to a status page.
pub fn is_used(public: &Path, path: &str) -> bool {
    let Some(file) = path.strip_prefix("/build/") else {
        return false;
    };
    let manifest = public.join("build/manifest.json");
    let Ok(made) = fs::metadata(&manifest).and_then(|about| about.modified()) else {
        return false;
    };
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    match &*known {
        Some((at, files)) if *at == made => files.contains(file),
        _ => {
            let files = files(&fs::read(&manifest).unwrap_or_default());
            let used = files.contains(file);
            *known = Some((made, files));
            used
        }
    }
}

fn files(manifest: &[u8]) -> HashSet<String> {
    let chunks: HashMap<String, Chunk> = serde_json::from_slice(manifest).unwrap_or_default();
    let mut files = HashSet::new();
    let mut open: Vec<&str> = ENTRIES.to_vec();
    while let Some(chunk) = open.pop().and_then(|name| chunks.get(name)) {
        if files.insert(chunk.file.clone()) {
            files.extend(chunk.css.iter().chain(&chunk.assets).cloned());
            open.extend(chunk.imports.iter().map(String::as_str));
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_page_loads_is_used() {
        let manifest = serde_json::json!({
            (ENTRIES[0]): { "file": "assets/page.css", "assets": ["assets/geist.woff2"] },
            (ENTRIES[1]): { "file": "assets/page.js", "imports": ["_shared.js"] },
            "_shared.js": { "file": "assets/shared.js", "imports": ["_shared.js"] },
            "resources/js/app.tsx": { "file": "assets/app.js", "css": ["assets/app.css"] },
        });
        let mut found: Vec<String> = files(manifest.to_string().as_bytes()).into_iter().collect();
        found.sort_unstable();
        assert_eq!(
            found,
            [
                "assets/geist.woff2",
                "assets/page.css",
                "assets/page.js",
                "assets/shared.js"
            ]
        );
        assert!(files(b"").is_empty());
    }
}
