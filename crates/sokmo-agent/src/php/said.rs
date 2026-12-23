//! Which words of apt and dpkg leave the server.
//!
//! A package's own scripts print too, and a job also finishes packages that something else left
//! halfway. Some print a password they just made. So only lines of a known shape pass, not
//! everything without a known problem.

/// The line as the panel may show it.
pub fn worth_showing(line: &str) -> Option<String> {
    let known = one_package(line) || sum(line) || failure(line);
    known.then(|| without_addresses(line))
}

/// Such as `Setting up php8.5-cli (8.5.14-1) ...`.
fn one_package(line: &str) -> bool {
    let starts = ["Unpacking ", "Setting up ", "Removing ", "Processing triggers for "];
    let Some(rest) = starts.iter().find_map(|start| line.strip_prefix(start)) else {
        return false;
    };
    let Some((name, versions)) = rest.strip_suffix(" ...").and_then(|rest| rest.split_once(' ')) else {
        return false;
    };
    let is = |text: &str, signs: &str| {
        text.chars()
            .all(|char| char.is_ascii_alphanumeric() || signs.contains(char))
    };
    is(name, "+-.:") && versions.starts_with('(') && versions.ends_with(')') && is(versions, "+-.:~() ")
}

/// How much there is to do, and how much was read.
fn sum(line: &str) -> bool {
    let number = |rest: &str| rest.starts_with(|char: char| char.is_ascii_digit());
    if number(line) {
        // Nothing to do is the usual answer of the repair before the work.
        return line.contains(" newly installed, ") && !line.starts_with("0 upgraded, 0 newly installed, 0 to remove");
    }
    ["Need to get ", "After this operation, ", "Fetched "]
        .iter()
        .find_map(|start| line.strip_prefix(start))
        // The files are there already.
        .is_some_and(|rest| number(rest) && !rest.starts_with("0 B"))
}

/// An error of apt or dpkg itself.
fn failure(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("E: ")
        || line.starts_with("dpkg: error ")
        || (line.contains(" package ") && line.contains(" subprocess returned error exit status "))
}

/// A source can have a login or a token anywhere in its address, so only the name of the host stays.
fn without_addresses(line: &str) -> String {
    let mut shown = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        shown += before;
        let end = after
            .find(|char: char| char.is_whitespace() || matches!(char, '\'' | '"' | '<' | '>' | ',' | ')' | ']'))
            .unwrap_or(after.len());
        let (address, next) = after.split_at(end);
        let (host, path) = address.split_at(address.find(['/', '?', '#']).unwrap_or(address.len()));
        // An `@` later on can be the end of a password with a slash in it.
        if !path.contains('@') {
            shown += host.rsplit('@').next().unwrap_or_default();
        }
        if !path.is_empty() {
            shown += "/...";
        }
        rest = next;
    }
    shown + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_apt_does_passes() {
        for line in [
            "Unpacking php8.5-cli (8.5.14-1+debsuryorg24.04.1+1) ...",
            "Unpacking libpcre2-8-0:amd64 (10.46-1) over (10.42-4ubuntu2) ...",
            "Setting up php-common (2:108+debsuryorg24.04.1+1) ...",
            "Removing php8.5-fpm (8.5.14-1) ...",
            "Processing triggers for man-db (2.12.0-4build2) ...",
            "0 upgraded, 22 newly installed, 0 to remove and 5 not upgraded.",
            "0 upgraded, 0 newly installed, 17 to remove and 5 not upgraded.",
            "Need to get 38.2 MB of archives.",
            "After this operation, 150 MB of additional disk space will be used.",
            "Fetched 38.2 MB in 3s (12.7 MB/s)",
            "E: Sub-process /usr/bin/dpkg returned an error code (1)",
            "dpkg: error processing package php8.5-cli (--configure):",
            " installed php8.5-cli package post-installation script subprocess returned error exit status 1",
        ] {
            assert_eq!(worth_showing(line).as_deref(), Some(line));
        }
    }

    #[test]
    fn noise_and_the_words_of_a_packages_scripts_do_not() {
        for line in [
            "Reading package lists...",
            "Get:5 https://packages.sury.org/php noble/main amd64 php8.5-cli amd64 8.5.14-1 [1,934 kB]",
            "Hit:1 http://archive.ubuntu.com/ubuntu noble InRelease",
            "(Reading database ... 45%",
            "Selecting previously unselected package php8.5-common.",
            "Preparing to unpack .../00-php8.5-common_8.5.14-1_amd64.deb ...",
            "0 upgraded, 0 newly installed, 0 to remove and 5 not upgraded.",
            "Need to get 0 B/38.2 MB of archives.",
            "W: https://apt.example.com/dists/noble/InRelease: Key is stored in legacy trusted.gpg keyring",
            "Creating config file /etc/php/8.5/cli/php.ini with new version",
            "The generated password for the built-in superuser is : planted-secret",
            "Setting up the admin account, password planted-secret ...",
            "Setting up admin (password=planted) ...",
            "Setting up admin planted-secret",
            "Removing planted-secret",
            "password: planted-secret",
        ] {
            assert_eq!(worth_showing(line), None, "{line}");
        }
    }

    #[test]
    fn an_address_keeps_only_its_host() {
        for (line, shown) in [
            (
                "E: Failed to fetch https://acme:planted@apt.example.com/noble/InRelease  401  Unauthorized",
                "E: Failed to fetch https://apt.example.com/...  401  Unauthorized",
            ),
            (
                "E: The repository 'https://apt.example.com/planted-token/ubuntu noble Release' is not signed.",
                "E: The repository 'https://apt.example.com/... noble Release' is not signed.",
            ),
            (
                "E: https://acme:pla/nted@apt.example.com/a http://b.example.com?key=planted http://c.example.com",
                "E: https:///... http://b.example.com/... http://c.example.com",
            ),
        ] {
            let said = worth_showing(line).unwrap();
            assert_eq!(said, shown);
            assert!(!said.contains("planted") && !said.contains("nted@"));
        }
    }
}
