//! The memory limit for the background work of a site: its workers and its scheduler.
//!
//! A unit cannot give it to PHP as an argument, because the scheduler starts each command as a PHP of its
//! own. So one ini file, the same for every site, takes the limit from the environment, which every PHP
//! below the unit inherits.

use super::extensions::VARIABLE;

/// The folder of [`FILE`]. PHP reads it after the one with the extensions of the site.
pub const FOLDER: &str = "/usr/lib/sokmo-php-jobs";
/// Written by the agent.
pub const FILE: &str = "/usr/lib/sokmo-php-jobs/memory.ini";
/// Without the variable there is no limit, as PHP has it in a terminal.
pub const INI: &str = "; Managed by the sokmo-agent package.\nmemory_limit = ${SOKMO_JOB_MEMORY:--1}\n";

/// The lines of the units for background work: where PHP finds the extensions in `folder`, and the
/// megabytes for one job. Empty without either.
pub fn environment(folder: Option<&str>, memory: Option<u16>) -> String {
    let folders: String = [folder, memory.map(|_| FOLDER)]
        .into_iter()
        .flatten()
        .map(|folder| format!(":{folder}"))
        .collect();
    let mut lines = String::new();
    if !folders.is_empty() {
        lines = format!("Environment={VARIABLE}={folders}\n");
    }
    if let Some(megabytes) = memory {
        lines += &format!("Environment=SOKMO_JOB_MEMORY={megabytes}M\n");
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_names_only_what_the_site_has() {
        let own = Some("/etc/sokmo-php.d/shop/8.5-1");
        let line = "Environment=PHP_INI_SCAN_DIR=:/etc/sokmo-php.d/shop/8.5-1";
        assert_eq!(environment(None, None), "");
        assert_eq!(environment(own, None), format!("{line}\n"));
        assert_eq!(
            environment(own, Some(256)),
            format!("{line}:/usr/lib/sokmo-php-jobs\nEnvironment=SOKMO_JOB_MEMORY=256M\n")
        );
        assert_eq!(
            environment(None, Some(256)),
            "Environment=PHP_INI_SCAN_DIR=:/usr/lib/sokmo-php-jobs\nEnvironment=SOKMO_JOB_MEMORY=256M\n"
        );
        assert!(FILE.starts_with(FOLDER) && INI.contains("${SOKMO_JOB_MEMORY:-"));
    }
}
