//! The panel's fonts in the current frontend build, so a page can ask for them before its scripts.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

/// The Latin files of Geist and Geist Mono. Other scripts load when a page needs them.
const FILES: [&str; 2] = [
    "node_modules/@fontsource-variable/geist/files/geist-latin-wght-normal.woff2",
    "node_modules/@fontsource-variable/geist-mono/files/geist-mono-latin-wght-normal.woff2",
];

#[derive(Deserialize)]
struct Asset {
    file: String,
}

/// Their addresses. Empty without a build, and while Vite's dev server runs.
pub fn addresses(public: &Path) -> Vec<String> {
    if public.join("hot").exists() {
        return Vec::new();
    }
    let build = public.join("build");
    let manifest = fs::read(build.join("manifest.json")).or_else(|_| fs::read(build.join(".vite/manifest.json")));
    let Some(assets) = manifest
        .ok()
        .and_then(|json| serde_json::from_slice::<HashMap<String, Asset>>(&json).ok())
    else {
        return Vec::new();
    };
    FILES
        .iter()
        .filter_map(|file| assets.get(*file))
        .map(|asset| format!("/build/{}", asset.file))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_hashed_files_of_the_build() -> std::io::Result<()> {
        let public = std::env::temp_dir().join(format!("sokmo-fonts-{}", std::process::id()));
        fs::create_dir_all(public.join("build"))?;
        assert!(addresses(&public).is_empty());

        let manifest = serde_json::json!({
            "resources/js/app.tsx": { "file": "assets/app-1.js", "isEntry": true },
            (FILES[0]): { "file": "assets/geist-2.woff2" },
            (FILES[1]): { "file": "assets/geist-mono-3.woff2" },
        });
        fs::write(public.join("build/manifest.json"), manifest.to_string())?;
        assert_eq!(
            addresses(&public),
            ["/build/assets/geist-2.woff2", "/build/assets/geist-mono-3.woff2"]
        );

        fs::write(public.join("hot"), "http://localhost:5173")?;
        assert!(addresses(&public).is_empty());
        fs::remove_dir_all(public)
    }
}
