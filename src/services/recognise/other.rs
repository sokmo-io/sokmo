//! Names an app that Sokmo cannot run, so that a person sees at once that it was read right.

use super::{COMPOSER, Files, PACKAGE, asks_for, php};

/// The first one counts: Next.js also brings React, and Remix can run on Express.
const NODE: [(&str, &str); 19] = [
    ("next", "nextjs"),
    ("nuxt", "nuxt"),
    ("@sveltejs/kit", "sveltekit"),
    ("@remix-run/react", "remix"),
    ("@react-router/dev", "react_router"),
    ("astro", "astro"),
    ("gatsby", "gatsby"),
    ("@docusaurus/core", "docusaurus"),
    ("@angular/core", "angular"),
    ("expo", "expo"),
    ("react-native", "react_native"),
    ("electron", "electron"),
    ("@strapi/strapi", "strapi"),
    ("@nestjs/core", "nestjs"),
    ("fastify", "fastify"),
    ("hono", "hono"),
    ("express", "express"),
    // A page without a server of its own.
    ("vite", "vite"),
    ("react-scripts", "react"),
];

const PHP: [(&str, &str); 7] = [
    ("laravel/lumen-framework", "lumen"),
    ("symfony/framework-bundle", "symfony"),
    ("drupal/core-recommended", "drupal"),
    ("johnpbloch/wordpress", "wordpress"),
    ("roots/wordpress", "wordpress"),
    ("cakephp/cakephp", "cakephp"),
    ("codeigniter4/framework", "codeigniter"),
];

/// The name that the page knows it by, such as `nextjs`. A language alone is not enough.
pub fn other_app(files: &Files) -> Option<&'static str> {
    if let Some(composer) = files.json(COMPOSER) {
        let known = PHP.iter().find(|(package, _)| php::requires(&composer, package));
        if let Some((_, name)) = known {
            return Some(name);
        }
        if matches!(composer["type"].as_str(), Some("library" | "laravel-package")) {
            return Some("php_package");
        }
    }
    if files.has("wp-config-sample.php") || files.has("wp-content/") {
        return Some("wordpress");
    }
    if files.has("manage.py") {
        return Some("django");
    }
    let python = ["requirements.txt", "pyproject.toml"]
        .iter()
        .filter_map(|file| files.text(file));
    if let Some(name) = python.flat_map(str::lines).find_map(|line| {
        first_word(line).and_then(|word| ["django", "fastapi", "flask"].into_iter().find(|name| *name == word))
    }) {
        return Some(name);
    }
    if files.text("Gemfile").is_some_and(|text| gem(text, "rails")) {
        return Some("rails");
    }
    if files.text("mix.exs").is_some_and(|text| text.contains("{:phoenix,")) {
        return Some("phoenix");
    }
    let package = files.json(PACKAGE)?;
    NODE.iter()
        .find(|(dependency, _)| asks_for(&package, dependency))
        .map(|(_, name)| *name)
}

/// `Django` in `Django>=5.2`, and `fastapi` in `    "fastapi[standard]>=0.115",`.
fn first_word(line: &str) -> Option<String> {
    let line = line.trim_start_matches([' ', '\t', '"', '\'']);
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(line.len());
    (end > 0).then(|| line[..end].to_ascii_lowercase())
}

fn gem(gemfile: &str, name: &str) -> bool {
    gemfile.lines().any(|line| {
        let rest = line.trim().strip_prefix("gem ").map(str::trim_start);
        rest.is_some_and(|rest| rest.trim_start_matches(['"', '\'']).split(['"', '\'']).next() == Some(name))
    })
}
