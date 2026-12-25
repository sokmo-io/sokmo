//! Files that visitors send to a PHP site. PHP loads one file of Sokmo before each request, and that looks at
//! them before the app does. It is `uploads/uploads.php` with the settings of the site behind it. See
//! `docs/decisions/0034-uploaded-files.md`.

use crate::protection::Mode;
use crate::target::SiteTarget;

const AGENT: &str = "/usr/sbin/sokmo-agent";
const LIBRARY: &str = include_str!("uploads/uploads.php");
/// Every file of Sokmo with this name has it in its first lines.
const MARK: &str = "// Managed by Sokmo";
const NOTE: &str =
    "; Looks at uploaded files. Not `php_admin_value`: a file that the app names in its .user.ini wins.\n";
const NAME: &str = "php_value[auto_prepend_file] = ";

/// How the agent says that PHP was not reloaded because of this file.
pub const UNUSABLE: &str = "PHP cannot use the file that checks uploaded files,";
/// What `php ready` ends with when PHP must not reload. Every other end, and none at all, stops nothing.
pub const DAMAGED: i32 = 65;

/// The file that PHP loads before each request. systemd ignores it, as it does the pool file beside it.
pub fn file_path(slug: &str) -> String {
    format!("/etc/systemd/system/{slug}-web.php")
}

/// Where the check writes what it found: in memory, and only the site's user can open the folder.
pub fn log_path(slug: &str) -> String {
    format!("/run/{slug}-web/uploads.log")
}

/// Whether Sokmo wrote this file, and not somebody who uses the same name.
pub fn is_ours(text: &str) -> bool {
    text.lines().take(3).any(|line| line.contains(MARK))
}

/// The line of the pool that lets PHP load the file.
pub fn pool_line(slug: &str) -> String {
    format!("{NAME}{}", file_path(slug))
}

/// A pool that names no file. PHP answers nothing while its pool names one that it cannot read.
pub fn without(pool: &str) -> String {
    pool.split_inclusive('\n')
        .filter(|line| *line != NOTE && !line.starts_with(NAME))
        .collect()
}

/// PHP takes one such file. One that the whole server has goes on, because this one loads it.
const OF_THE_SERVER: &str = "
// PHP loads only one such file, so this one loads what php.ini names for the whole server.
if (!in_array(get_cfg_var('auto_prepend_file'), [false, '', 'none'], true)) {
    require get_cfg_var('auto_prepend_file');
}
";

/// The whole file of a site. `None` when it checks no files.
pub(crate) fn file(site: &SiteTarget) -> Option<String> {
    if site.php.is_none() || !site.protection.checks_uploads() {
        return None;
    }
    let mode = if site.protection.mode == Mode::On {
        "on"
    } else {
        "watch"
    };
    let paths = site.protection.uploads.iter().flat_map(|uploads| &uploads.paths);
    // Such a path has no character that ends the text.
    let paths: Vec<_> = paths.map(|path| format!("'{path}'")).collect();
    let library = LIBRARY
        .replacen(
            "<?php\n",
            &format!("<?php\n\n{MARK}. Edits are overwritten when the site changes.\n"),
            1,
        )
        .replacen("\nreturn static function (", "\n(static function (", 1);
    let library = library.trim_end().trim_end_matches(';');
    Some(format!(
        "{library})([\n    'mode' => '{mode}',\n    'log' => '{}',\n    'address' => true,\n    \
         'allow' => [{}],\n]);\n{OF_THE_SERVER}",
        log_path(site.slug()),
        paths.join(", "),
    ))
}

/// What the unit and the pool of a site have for it. Without the check they are the files of before.
pub(crate) fn values(site: &SiteTarget) -> [(&'static str, String); 4] {
    let names = ["uploads_start", "uploads_reload", "uploads_stop", "uploads_pool"];
    if site.php.is_none() || !site.protection.checks_uploads() {
        return names.map(|name| (name, String::new()));
    }
    let (id, file) = (site.id, file_path(site.slug()));
    let pool = format!("/etc/systemd/system/{}-web.conf", site.slug());
    let texts = [
        // An empty file checks nothing, and the site still answers. A start may take 90 seconds, and a stop 30.
        format!(
            "# PHP answers nothing without this file, so whoever starts or reloads it, the agent first repairs it, or\n\
             # takes its name out of the pool. The agent can be missing or an older one, so its answer decides nothing.\n\
             ExecStartPre=-+/usr/bin/timeout -k 5 30 {AGENT} php ready {id}\n\
             ExecStartPre=-+/usr/bin/dash -c '! grep -qF {file} {pool} || test -e {file} || \
             {{ echo \"<?php {MARK}\" > {file}; chmod 644 {file}; }}'\n"
        ),
        format!(
            "# Only when the agent knows that the file is damaged, and could repair nothing, the reload ends here.\n\
             ExecReload=+/usr/bin/dash -c '/usr/bin/timeout -k 5 30 {AGENT} php ready {id}; test $$? -ne {DAMAGED}'\n\
             # The same when the pool names it and the site cannot read it. The PHP that runs goes on.\n\
             ExecReload=/usr/bin/dash -c 'test -r {file} || ! grep -qF {file} {pool}'\n"
        ),
        format!(
            "# What was found is in memory, and goes with the folder of the service.\n\
             ExecStopPost=-+/usr/bin/timeout -k 5 15 {AGENT} php keep {id}\n"
        ),
        format!("{NOTE}{}\n", pool_line(site.slug())),
    ];
    let mut texts = texts.into_iter();
    names.map(|name| (name, texts.next().unwrap_or_default()))
}

/// Whether an app names a file of its own in its `.user.ini`. PHP takes that one, also when it is empty.
pub fn has_own_file(user_ini: &str) -> bool {
    user_ini.lines().any(|line| {
        line.trim_start()
            .strip_prefix("auto_prepend_file")
            .is_some_and(|rest| rest.trim_start().starts_with('=') || rest.trim().is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_becomes_one_call_and_leaves_no_name() {
        assert_eq!(LIBRARY.matches("\nreturn static function (").count(), 1);
        assert!(LIBRARY.starts_with("<?php\n") && LIBRARY.ends_with("\n};\n"));
        // The engine refuses a file that still has a place to fill in.
        assert!(!LIBRARY.contains("{{"));
    }

    #[test]
    fn an_app_with_its_own_file_is_known() {
        for text in [
            "auto_prepend_file = first.php\n",
            "memory_limit=1G\r\n  auto_prepend_file=\"/a/b.php\"\r\n",
            "auto_prepend_file =\n",
            "auto_prepend_file",
        ] {
            assert!(has_own_file(text), "{text:?}");
        }
        for text in [
            "",
            "; auto_prepend_file = first.php\n",
            "auto_prepend_files = 1\n",
            "auto_append_file = a.php",
        ] {
            assert!(!has_own_file(text), "{text:?}");
        }
    }
}
