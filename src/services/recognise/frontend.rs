//! What builds the frontend of an app: the part of its files that a build on a server needs.

use sokmo_engine::build::frontend::is_manager_version;
use tokio::time::timeout;

use super::read::{Found, Repository, TIME, names};
use super::{Certainty, Files, LOCKS, PACKAGE, library_of, node, node_words, package_manager};
use crate::models::{AskedNode, FoundFrontend, NamedManager};

/// The files that say which Node.js an app wants, beside `package.json`.
const NODE_FILES: [&str; 2] = [".nvmrc", ".node-version"];

/// The same as in [`super::recognise`], with one request and at any commit.
pub async fn read_frontend(repository: &impl Repository) -> laravel::Result<FoundFrontend> {
    // The empty path is the folder of the app itself: the lock files count by their names, and they are long.
    let paths = ["", PACKAGE, NODE_FILES[0], NODE_FILES[1]].map(str::to_owned);
    let unread = || laravel::Error::msg("The repository did not say how its frontend is built.");
    let answers = timeout(TIME, repository.look(&paths)).await.map_err(|_| unread())??;
    let mut files = Files::default();
    let mut top = false;
    for (path, answer) in paths.into_iter().zip(answers) {
        match answer {
            Some(Found::Folder(entries)) if path.is_empty() => {
                top = true;
                files.names.extend(names(entries));
            }
            Some(Found::File(Some(text))) => {
                files.texts.insert(path, text);
            }
            Some(Found::File(None)) => files.unread.push(path),
            _ => {}
        }
    }
    if !top {
        return Err(unread());
    }
    found(&files).ok_or_else(unread)
}

/// `None` when there is a `package.json` that nobody can read.
pub(super) fn found(files: &Files) -> Option<FoundFrontend> {
    if !files.has(PACKAGE) {
        return Some(FoundFrontend::default());
    }
    let package = files.json(PACKAGE).filter(serde_json::Value::is_object)?;
    let manager = package_manager(files, Some(&package));
    let locks = LOCKS.iter().map(|(file, _)| *file).filter(|file| files.has(file));
    let locks: Vec<String> = locks.map(str::to_owned).collect();
    let version = package["packageManager"]
        .as_str()
        .and_then(|text| text.split_once('@'))
        .and_then(|(_, version)| version.split('+').next())
        .filter(|version| is_manager_version(version))
        .map(str::to_owned);
    let node = node(files, Some(&package));
    // Without its words when nobody can read them: that is not the same as an app that asks for nothing.
    let unread = || {
        let cut = NODE_FILES
            .into_iter()
            .filter(|file| files.unread.iter().any(|unread| unread == file));
        let file = cut
            .chain(node_words(files, Some(&package)).map(|(file, _)| file))
            .next();
        file.map(|file| (String::new(), file.to_owned()))
    };
    Some(FoundFrontend {
        // An empty one builds nothing. The agent has the same rule.
        builds: package["scripts"]["build"]
            .as_str()
            .is_some_and(|script| !script.trim().is_empty()),
        library: library_of(&package),
        node: node
            .value
            .zip(node.file)
            .or_else(unread)
            .map(|(text, file)| AskedNode { text, file }),
        manager: manager
            .value
            .zip(manager.file)
            // Without a lock file and without a word about it, npm is only Sokmo's suggestion.
            .filter(|(_, file)| file != PACKAGE || manager.certainty == Certainty::Found)
            .map(|(name, file)| NamedManager {
                name,
                version: version.filter(|_| file == PACKAGE),
                file,
            }),
        locks,
    })
}

#[cfg(test)]
mod tests {
    use sokmo_engine::build::PackageManager;

    use super::*;
    use crate::services::recognise::Library;
    use crate::services::recognise::node::node_for;
    use crate::services::recognise::read::Entry;

    fn app(texts: &[(&str, &str)]) -> Option<FoundFrontend> {
        let mut files = Files::default();
        for (name, text) in texts {
            files.names.insert((*name).to_owned());
            files.texts.insert((*name).to_owned(), (*text).to_owned());
        }
        found(&files)
    }

    #[test]
    fn the_adapter_of_inertia_names_the_library() {
        let vue = r#"{"scripts":{"build":"vite build"},"dependencies":{"@inertiajs/vue3":"^3.0"}}"#;
        assert_eq!(app(&[("package.json", vue)]).unwrap().library, Some(Library::Vue));
    }

    #[test]
    fn a_frontend_is_what_the_build_script_makes() {
        let react =
            r#"{"scripts":{"build":"vite build"},"devDependencies":{"react":"^19.0"},"engines":{"node":">=22"}}"#;
        let found = app(&[("package.json", react), ("package-lock.json", "{}")]).unwrap();
        assert!(found.builds);
        assert_eq!(found.library, Some(Library::React));
        assert_eq!(found.lock_of(PackageManager::Npm), Some("package-lock.json"));
        let node = found.node.unwrap();
        assert_eq!((node.text.as_str(), node.file.as_str()), (">=22", "package.json"));
        let manager = found.manager.unwrap();
        assert_eq!(
            (manager.name, manager.file.as_str()),
            (PackageManager::Npm, "package-lock.json")
        );
    }

    #[test]
    fn a_version_that_nobody_can_read_is_not_the_same_as_none() {
        let asked = |range: &str, more: &[(&str, &str)]| {
            let package = serde_json::json!({ "scripts": { "build": "x" }, "engines": { "node": range } }).to_string();
            let texts = [&[("package.json", package.as_str())], more].concat();
            app(&texts).unwrap().node
        };
        let long = "^12.22.0 || ^14.17.0 || ^16.13.0 || ^18.12.0 || ^20.9.0 || ^22.11.0 || ^24.11.0";
        let node = node_for(&asked(long, &[]).unwrap().text).unwrap();
        assert_eq!((node.version.as_str(), node.least.as_deref()), ("24", Some("24.11.0")));

        // The page and the log say then that Sokmo found no version for it. None of its words are kept.
        let longer = [long; 3].join(" || ");
        for hostile in [longer.as_str(), "24; $(id)"] {
            let node = asked(hostile, &[]).unwrap();
            assert_eq!((node.text.as_str(), node.file.as_str()), ("", "package.json"));
            assert_eq!(node_for(&node.text), None);
            // Another file can say it.
            assert_eq!(asked(hostile, &[(".node-version", "22")]).unwrap().text, "22");
            assert_eq!(asked("22", &[(".nvmrc", hostile)]).unwrap().text, "22");
        }
        assert_eq!(asked(" ", &[(".nvmrc", "\n")]), None);
    }

    #[test]
    fn an_app_without_a_build_script_at_the_top_has_none() {
        for texts in [
            vec![("composer.json", "{}")],
            vec![("package.json", r#"{"scripts":{"lint":"eslint","build":"  "}}"#)],
            vec![("package.json", r#"{"scripts":{"build":["vite"]}}"#)],
            // The apps of a monorepo have their own files, in folders.
            vec![("package.json", r#"{"workspaces":["apps/*"]}"#)],
        ] {
            assert!(!app(&texts).unwrap().builds, "{texts:?}");
        }
        // Nobody knows what is in this one.
        assert_eq!(app(&[("package.json", "{ no json")]), None);
        assert_eq!(app(&[("package.json", "[]")]), None);
    }

    #[test]
    fn nothing_that_a_stranger_writes_becomes_a_version_of_a_package_manager() {
        let named = |text: &str| {
            let package = serde_json::json!({ "scripts": { "build": "x" }, "packageManager": text }).to_string();
            app(&[("package.json", &package)]).unwrap().manager
        };
        let exact = named("pnpm@10.4.1+sha512.abcdef").unwrap();
        assert_eq!(
            (exact.name, exact.version.as_deref()),
            (PackageManager::Pnpm, Some("10.4.1"))
        );
        for hostile in [
            "pnpm@$(id)",
            "pnpm@1.0.0; rm -rf /",
            "pnpm@latest",
            "pnpm@../../x",
            "pnpm@",
        ] {
            assert_eq!(named(hostile).and_then(|manager| manager.version), None, "{hostile}");
        }
        assert_eq!(named("evil@1.0.0"), None);
    }

    /// A repository that answers the same for each path.
    struct Says(fn(&str) -> Option<Found>);

    impl Repository for Says {
        async fn list(&self, _: &[&str]) -> laravel::Result<Vec<Entry>> {
            unreachable!("one request reads it all")
        }

        async fn text(&self, _: &[&str]) -> laravel::Result<Option<String>> {
            unreachable!("one request reads it all")
        }

        async fn look(&self, paths: &[String]) -> laravel::Result<Vec<Option<Found>>> {
            Ok(paths.iter().map(|path| (self.0)(path)).collect())
        }
    }

    fn top(names: &[&str]) -> Option<Found> {
        let entries = names.iter().map(|name| Entry {
            name: (*name).to_owned(),
            folder: false,
            size: None,
            inside: Vec::new(),
        });
        Some(Found::Folder(entries.collect()))
    }

    #[tokio::test]
    async fn what_cannot_be_read_is_unknown_and_never_an_app_without_a_frontend() {
        let whole = Says(|path| match path {
            "" => top(&["package.json", ".nvmrc", "yarn.lock"]),
            "package.json" => Some(Found::File(Some(r#"{"scripts":{"build":"vite"}}"#.into()))),
            ".nvmrc" => Some(Found::File(Some("v24\n".into()))),
            _ => None,
        });
        let found = read_frontend(&whole).await.unwrap();
        assert_eq!(found.node.unwrap().text, "24");
        assert_eq!(found.locks, ["yarn.lock"]);

        // GitHub cuts a file that is too long, and then nobody knows what it asks for.
        let cut = Says(|path| match path {
            "" => top(&["package.json", ".nvmrc"]),
            "package.json" => Some(Found::File(Some(r#"{"scripts":{"build":"vite"}}"#.into()))),
            ".nvmrc" => Some(Found::File(None)),
            _ => None,
        });
        let node = read_frontend(&cut).await.unwrap().node.unwrap();
        assert_eq!((node.text.as_str(), node.file.as_str()), ("", ".nvmrc"));

        let nothing = Says(|_| None);
        assert!(read_frontend(&nothing).await.is_err());
        // Too large, or no text.
        let large = Says(|path| match path {
            "" => top(&["package.json"]),
            _ => Some(Found::File(None)),
        });
        assert!(read_frontend(&large).await.is_err());
        let blade = Says(|path| if path.is_empty() { top(&["composer.json"]) } else { None });
        assert!(!read_frontend(&blade).await.unwrap().builds);
    }
}
