use super::*;

// Real lines from servers with Ubuntu 24.04 and 26.04, 2026-12-21.
const PHP_24: &str = "Inst php8.5-redis [1.0-1] (6.3.0-5+debsuryorg24.04.1+1 noble [amd64])";
const PCRE_24: &str = "Inst libpcre2-8-0 [10.42-4ubuntu2.2] (10.49-1+debsuryorg24.04.1+1 noble [amd64])";
const COMMON_26: &str = "Inst php8.5-common (8.5.14-1+debsuryorg26.04.1+1 resolute [amd64])";
const SHARED_26: &str = "Inst php-common (2:108+debsuryorg26.04.1+1 resolute [all])";
const UBUNTU_24: &str =
    "Inst libpq5 (16.16-0ubuntu0.24.04.1 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])";
const UBUNTU_26: &str =
    "Inst libaom3 (3.13.1-2ubuntu0.1 Ubuntu:26.04/resolute-updates, Ubuntu:26.04/resolute-security [amd64])";
const ORDINARY_24: &str = "Inst libzip4t64 (1.7.3-1.1ubuntu2 Ubuntu:24.04/noble [amd64])";

// Not from a server: written after apt's source code (`pkgSimulate::Describe` and
// `VerIterator::RelStr`) and the real Release files of both archives.
const POSTGRESQL: &str = "Inst postgresql-18 [18.7-1.pgdg24.04+1] (18.8-1.pgdg24.04+1 PostgreSQL for Debian/Ubuntu repository:noble-pgdg [amd64])";
const KERNEL: &str =
    "Inst linux-image-6.8.0-91-generic (6.8.0-91.92 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])";
const TAIL: &str = "Inst libc6 [2.39-0ubuntu8.5] (2.39-0ubuntu8.6 Ubuntu:24.04/noble-security [amd64]) [libc-bin:amd64 on libc6:amd64] [libc-bin:amd64 ]";

const MYSQL: &str =
    "Inst mysql-community-server [9.7.3-1ubuntu24.04] (9.7.4.1-1ubuntu24.04 MySQL:repo.mysql.com [amd64])";

// From 2026-12-26. The words of Nginx's source are from its Release file.
const CADDY: &str = "Inst caddy [2.11.8] (2.11.9 source=none:any-version [amd64])";
const NGINX: &str = "Inst nginx [1.30.8-1~noble] (1.30.9-1~noble nginx:stable [amd64])";
const NJS: &str = "Inst nginx-module-njs [1.30.8+0.9.4-1~noble] (1.30.9+0.9.4-1~noble nginx:stable [amd64])";
const AGENT: &str = "Inst sokmo-agent [0.15.0] (0.16.0 Sokmo:stable [amd64])";

// `apt-config dump Unattended-Upgrade` of a server with PostgreSQL, 2026-12-26.
const RULES: &str = r#"Unattended-Upgrade "";
Unattended-Upgrade::Allowed-Origins "";
Unattended-Upgrade::Allowed-Origins:: "${distro_id}:${distro_codename}";
Unattended-Upgrade::Allowed-Origins:: "${distro_id}:${distro_codename}-security";
Unattended-Upgrade::Allowed-Origins:: "${distro_id}ESM:${distro_codename}-infra-security";
Unattended-Upgrade::Origins-Pattern "";
Unattended-Upgrade::Origins-Pattern:: "origin=Sokmo,codename=stable";
Unattended-Upgrade::Origins-Pattern:: "origin=apt.postgresql.org,codename=${distro_codename}-pgdg";
Unattended-Upgrade::Origins-Pattern:: "origin=deb.sury.org,codename=${distro_codename}";
Unattended-Upgrade::Origins-Pattern:: "origin=MySQL,codename=${distro_codename}";
Unattended-Upgrade::Origins-Pattern:: "origin=MariaDB,codename=${distro_codename}";
"#;

fn count(host: &impl Host) -> Result<Vec<WaitingUpdate>> {
    super::count(host, &holds(host))
}

fn waiting(lines: &[&str], rules: &'static str, nightly: &'static str) -> Vec<WaitingUpdate> {
    let summary = format!(
        "{} upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        lines.len()
    );
    count(&Apt {
        plan: output(lines, &summary),
        policy: String::new(),
        holds: Some(""),
        state: "",
        rules,
        nightly,
    })
    .unwrap()
}

fn output(lines: &[&str], summary: &str) -> String {
    let mut text =
        String::from("Reading package lists...\nBuilding dependency tree...\nReading state information...\n");
    text += "Calculating upgrade...\nThe following packages will be upgraded:\n  some names\n";
    text += summary;
    for line in lines {
        text += &format!("\n{line}");
    }
    text + "\nConf libzip4t64 (1.7.3-1.1ubuntu2 Ubuntu:24.04/noble [amd64])\n"
}

fn kinds(lines: &[&str]) -> Vec<WaitingKind> {
    let summary = format!(
        "{} upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        lines.len()
    );
    let plan = plan(&output(lines, &summary)).unwrap();
    plan.packages.into_iter().map(|package| package.kind).collect()
}

fn waits(kind: WaitingKind, program: Option<&str>, release: Option<&str>, packages: u32) -> WaitingUpdate {
    WaitingUpdate {
        kind,
        program: program.map(String::from),
        release: release.map(String::from),
        packages,
        by_hand: false,
        held: None,
        blocked_by_hold: false,
        kept_database: matches!(kind, WaitingKind::UbuntuSecurity | WaitingKind::Postgresql).then(Vec::new),
    }
}

struct Apt<'a> {
    plan: String,
    policy: String,
    holds: Option<&'a str>,
    state: &'static str,
    rules: &'a str,
    /// `APT::Periodic::Unattended-Upgrade`.
    nightly: &'static str,
}

impl Host for Apt<'_> {
    fn exists(&self, path: &str) -> Result<bool> {
        // The file of our setup can be there with every line switched off.
        Ok(path == "/etc/apt/apt.conf.d/52sokmo-nginx" || path == "/usr/bin/unattended-upgrade")
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok((path == "/var/lib/sokmo/database.json" && !self.state.is_empty()).then(|| self.state.into()))
    }

    fn short(&self, program: &str, args: &[&str], most: u64) -> Result<String> {
        assert_eq!(program, "/usr/bin/timeout");
        assert!(args.ends_with(&["/usr/bin/apt-mark", "showhold"]));
        let holds = self.exec(program, args)?;
        ensure!(holds.len() as u64 <= most, "too much output");
        Ok(holds)
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        Ok(if program == APT_GET {
            self.plan.clone()
        } else if args.contains(&"showhold") {
            self.holds.context("could not read holds")?.into()
        } else if args.contains(&"APT::Periodic") {
            format!("APT::Periodic::Unattended-Upgrade \"{}\";\n", self.nightly)
        } else if args.contains(&"Unattended-Upgrade") {
            self.rules.into()
        } else if args.contains(&"is-enabled") {
            "enabled\n".into()
        } else {
            self.policy.clone()
        })
    }
}

#[test]
fn a_hold_only_stops_the_named_package_even_when_its_source_installs_at_night() {
    let mut apt = Apt {
        plan: output(
            &[NGINX, NJS],
            "2 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        ),
        policy: String::new(),
        holds: Some("nginx\nphp8.5-common\n"),
        state: "",
        rules: r#"Unattended-Upgrade::Origins-Pattern:: "origin=nginx";"#,
        nightly: "1",
    };
    let updates = count(&apt).unwrap();
    assert_eq!(updates.len(), 2, "{updates:?}");
    let held = updates.iter().find(|update| update.by_hand).unwrap();
    assert_eq!(held.packages, 1);
    assert_eq!(serde_json::to_value(held).unwrap()["held"], "nginx");
    assert!(updates.contains(&waits(WaitingKind::Nginx, None, None, 1)));

    let too_large = "nginx\n".repeat(20_000);
    for unreadable in [None, Some(too_large.as_str())] {
        apt.holds = unreadable;
        assert_eq!(
            count(&apt).unwrap(),
            [waits(WaitingKind::Nginx, None, Some("1.30.9"), 2)]
        );
    }
}

#[test]
fn a_hold_can_name_one_architecture_and_a_database_can_also_be_excluded() {
    let apt = Apt {
        plan: output(
            &[
                TAIL,
                "Inst libc6:i386 [1] (2 Ubuntu:24.04/noble-security [i386])",
                POSTGRESQL,
            ],
            "3 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        ),
        policy: String::new(),
        holds: Some("libc6:i386\npostgresql-18\n"),
        state: "",
        rules: &format!("{RULES}Unattended-Upgrade::Package-Blacklist:: \"^postgresql\";\n"),
        nightly: "1",
    };
    let updates = count(&apt).unwrap();
    assert_eq!(updates.len(), 3);
    assert!(updates.contains(&WaitingUpdate {
        by_hand: true,
        blocked_by_hold: true,
        ..waits(WaitingKind::UbuntuSecurity, None, None, 1)
    }));
    let held = |name| updates.iter().find(|u| u.held.as_deref() == Some(name)).unwrap();
    assert!(held("libc6:i386").by_hand);
    assert_eq!(
        held("postgresql-18").kept_database.as_ref().unwrap(),
        &["postgresql-18"]
    );
}

#[test]
fn another_architecture_waits_for_a_person_without_being_on_hold() {
    let updates = group(
        vec![
            package("libc6:amd64", "", WaitingKind::UbuntuSecurity),
            package("libc6:i386", "", WaitingKind::UbuntuSecurity),
            package("libc6-dev", "", WaitingKind::UbuntuSecurity),
        ],
        RULES,
        true,
        &HashSet::from(["libc6:i386".into()]),
        &HashSet::new(),
    );
    let one = waits(WaitingKind::UbuntuSecurity, None, None, 1);
    assert!(updates.contains(&WaitingUpdate {
        by_hand: true,
        blocked_by_hold: true,
        ..one.clone()
    }));
    assert!(updates.contains(&one));
    assert_eq!(
        updates.iter().filter_map(|u| u.held.as_deref()).collect::<Vec<_>>(),
        ["libc6:i386"]
    );
}

#[test]
fn the_fifty_first_hold_is_separate_from_other_manual_updates() {
    let names: Vec<_> = (1..=51).map(|i| format!("libtest{i}")).collect();
    let mut packages: Vec<_> = names
        .iter()
        .map(|name| package(name, "2", WaitingKind::UbuntuSecurity))
        .collect();
    packages.push(package("libfree", "2", WaitingKind::UbuntuSecurity));
    let updates = group(packages, RULES, false, &names.into_iter().collect(), &HashSet::new());
    assert_eq!(updates.len(), 52);
    assert_eq!(updates.iter().filter(|u| u.held.is_some()).count(), 50);
    let unnamed: Vec<_> = updates.iter().filter(|u| u.held.is_none()).collect();
    assert!(unnamed.iter().all(|u| u.by_hand && u.packages == 1));
    assert_eq!(unnamed.iter().filter(|u| u.blocked_by_hold).count(), 1);
}

#[test]
fn many_holds_fit_in_the_panels_answer_and_still_wait_for_a_person() {
    let mut names: Vec<_> = (0..2499).map(|i| format!("libsecurity-test-bin-{i:04}")).collect();
    let mut lines: Vec<_> = names.iter().map(|name| UBUNTU_24.replace("libpq5", name)).collect();
    names.push("sokmo-agent".into());
    lines.push(AGENT.into());
    lines.push(UBUNTU_26.into());
    let holds = names.join("\n");
    let updates = count(&Apt {
        plan: output(
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
            "2501 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        ),
        policy: String::new(),
        holds: Some(&holds),
        state: "",
        rules: RULES,
        nightly: "1",
    })
    .unwrap();
    let status = sokmo_engine::updates::UpdatesStatus {
        now: 0,
        reboot_plan: None,
        php_sites_starting: None,
        sources: Default::default(),
        waiting: Some(updates.into()),
        agent_held: true,
        record_errors: Vec::new(),
        old_files: Default::default(),
        changes: None,
    };
    let bytes = sokmo_engine::agent::answer(&status).unwrap().len() + 1;
    assert!(bytes <= 256 * 1024, "{bytes} bytes");
    let updates = status.waiting.unwrap();
    assert_eq!(updates.iter().filter(|u| u.held.is_some()).count(), 50);
    assert!(updates.iter().any(|u| u.held.as_deref() == Some("sokmo-agent")));
    assert_eq!(
        updates.iter().filter(|u| u.by_hand).map(|u| u.packages).sum::<u32>(),
        2500
    );
    assert!(updates.contains(&WaitingUpdate {
        by_hand: true,
        blocked_by_hold: true,
        ..waits(WaitingKind::UbuntuSecurity, None, None, 2450)
    }));
    assert!(updates.contains(&waits(WaitingKind::UbuntuSecurity, None, None, 1)));
}

/// The nightly updates leave a database alone that was there before Sokmo.
#[test]
fn only_a_database_of_sokmo_gets_its_updates_by_itself() {
    let mariadb = "Inst mariadb-server [1:12.3.3+maria~ubu2404] (1:12.3.4+maria~ubu2404 MariaDB:noble [amd64])";
    let kinds = |line: &str, state| {
        let plan = output(
            &[line],
            "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
        );
        let policy = String::new();
        let waiting = count(&Apt {
            plan,
            policy,
            holds: Some(""),
            state,
            rules: RULES,
            nightly: "1",
        })
        .unwrap();
        waiting.into_iter().map(|update| update.kind).collect::<Vec<_>>()
    };
    let of_mariadb = r#"{"kind":"mariadb","version":"12.3"}"#;
    assert_eq!(kinds(mariadb, of_mariadb), [WaitingKind::Mariadb]);
    assert_eq!(kinds(mariadb, ""), [WaitingKind::Other]);
    assert_eq!(
        kinds(MYSQL, r#"{"kind":"mysql","version":"9.7"}"#),
        [WaitingKind::Mysql]
    );
    assert_eq!(kinds(MYSQL, of_mariadb), [WaitingKind::Other]);
}

/// The web server faces the internet, so its updates are no "other packages".
#[test]
fn a_web_server_counts_and_says_who_installs_it() {
    let nginx = |by_hand| WaitingUpdate {
        by_hand,
        ..waits(WaitingKind::Nginx, None, Some("1.30.9"), 2)
    };
    let caddy = |by_hand| WaitingUpdate {
        by_hand,
        ..waits(WaitingKind::Caddy, None, Some("2.11.9"), 1)
    };
    let with = |rule: &str| format!("{RULES}{rule}\n").leak() as &str;
    assert_eq!(waiting(&[NJS, NGINX], RULES, "1"), [nginx(true)]);
    let ours =
        with(r#"Unattended-Upgrade::Origins-Pattern:: "origin=nginx,codename=${distro_codename},suite=stable";"#);
    assert_eq!(waiting(&[NJS, NGINX], ours, "1"), [nginx(false)]);
    assert_eq!(waiting(&[NGINX, NJS], ours, "1"), [nginx(false)]);
    assert_eq!(waiting(&[CADDY], ours, "1"), [caddy(true)]);
    // Somebody can add a rule for it. Its source has no origin, so the rule names the address.
    let own = with(r#"Unattended-Upgrade::Origins-Pattern:: "site=dl.cloudsmith.io";"#);
    assert_eq!(waiting(&[CADDY], own, "1"), [caddy(false)]);
    // The server installs its own agent.
    assert_eq!(
        waiting(&[AGENT, ORDINARY_24], RULES, "1"),
        [
            waits(WaitingKind::Sokmo, None, None, 1),
            waits(WaitingKind::Other, None, None, 1)
        ]
    );
    let ubuntu = "Inst caddy [2.6.2-6] (2.6.2-6ubuntu0.24.04.3 Ubuntu:24.04/noble-security [amd64])";
    assert_eq!(kinds(&[ubuntu]), [WaitingKind::UbuntuSecurity]);
}

/// The file with a rule can be there and say nothing, and a later one can switch everything off.
#[test]
fn only_a_rule_in_force_installs_anything() {
    let by_hand = |rules, nightly| -> Vec<bool> {
        waiting(&[POSTGRESQL, TAIL, KERNEL], rules, nightly)
            .iter()
            .map(|update| update.by_hand)
            .collect()
    };
    assert_eq!(by_hand(RULES, "1"), [false; 3]);
    assert_eq!(by_hand(RULES, "0"), [true; 3]);
    assert_eq!(by_hand("Unattended-Upgrade \"\";\n", "1"), [true; 3]);
    let kept = format!("{RULES}Unattended-Upgrade::Package-Blacklist:: \"^postgresql\";\n").leak();
    assert_eq!(by_hand(kept, "1"), [true, false, false]);
}

#[test]
fn a_kept_back_web_server_gets_its_origin_from_the_policy() {
    // Real output on Ubuntu 24.04.
    let policy = "nginx:
  Installed: 1.28.0-1~noble
  Candidate: 1.30.9-1~noble
  Version table:
     1.30.9-1~noble 500
        500 https://nginx.org/packages/ubuntu noble/nginx amd64 Packages
     1.30.8-1~noble 500
        500 https://nginx.org/packages/ubuntu noble/nginx amd64 Packages
caddy:
  Installed: 2.11.8
  Candidate: 2.11.9
  Version table:
     2.11.9 500
        500 https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version/main amd64 Packages
 *** 2.11.8 100
        100 /var/lib/dpkg/status
";
    let nginx = candidate(policy, "nginx", None).unwrap();
    assert_eq!((nginx.kind, release(&nginx.version)), (WaitingKind::Nginx, "1.30.9"));
    assert_eq!(candidate(policy, "caddy", None).unwrap().kind, WaitingKind::Caddy);
    // The same host has the packages of many others.
    let other = policy.replace("public/caddy", "public/example");
    assert_eq!(candidate(&other, "caddy", None).unwrap().kind, WaitingKind::Other);
}

/// Ubuntu fixes its own MariaDB, and the source of the maker has a newer version.
#[test]
fn a_security_fix_for_the_database_of_a_person_is_never_hidden() {
    let policy = "mariadb-server:
  Installed: 1:10.11.13-0ubuntu0.24.04.1
  Candidate: 1:12.3.4+maria~ubu2404
  Version table:
     1:12.3.4+maria~ubu2404 500
        500 https://deb.mariadb.org/12.3/ubuntu noble/main amd64 Packages
     1:10.11.14-0ubuntu0.24.04.1 500
        500 http://security.ubuntu.com/ubuntu noble-security/universe amd64 Packages
 *** 1:10.11.13-0ubuntu0.24.04.1 500
        500 http://archive.ubuntu.com/ubuntu noble-updates/universe amd64 Packages
        100 /var/lib/dpkg/status
";
    let planned = output(
        &["Inst mariadb-server [1:10.11.13-0ubuntu0.24.04.1] (1:12.3.4+maria~ubu2404 MariaDB:noble [amd64])"],
        "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
    );
    let kept_back = output(
        &["The following packages have been kept back:", "  mariadb-server"],
        "0 upgraded, 0 newly installed, 0 to remove and 1 not upgraded.",
    );
    for plan in [planned, kept_back] {
        let kinds = |state| {
            let (plan, policy) = (plan.clone(), policy.to_owned());
            let waiting = count(&Apt {
                plan,
                policy,
                holds: Some(""),
                state,
                rules: RULES,
                nightly: "1",
            })
            .unwrap();
            waiting.into_iter().map(|update| update.kind).collect::<Vec<_>>()
        };
        assert_eq!(kinds(""), [WaitingKind::UbuntuSecurity], "{plan}");
        assert_eq!(kinds(r#"{"kind":"mariadb","version":"12.3"}"#), [WaitingKind::Mariadb]);
    }
}

#[test]
fn each_origin_has_its_kind() {
    use WaitingKind::{Kernel, Mysql, Other, Php, Postgresql, UbuntuSecurity};
    assert_eq!(kinds(&[MYSQL]), [Mysql]);
    assert_eq!(kinds(&[PHP_24, PCRE_24, COMMON_26, SHARED_26]), [Php; 4]);
    assert_eq!(kinds(&[UBUNTU_24, UBUNTU_26, TAIL]), [UbuntuSecurity; 3]);
    assert_eq!(kinds(&[ORDINARY_24, POSTGRESQL, KERNEL]), [Other, Postgresql, Kernel]);
    // The mark alone is not enough, and a package from nowhere known still waits.
    assert_eq!(
        kinds(&[
            "Inst tool [1] (2+debsuryorg24.04.1+1 Example:1/stable [amd64])",
            "Inst tool [1] (2 packages.example.com [amd64])",
            "Inst linux-libc-dev [1] (2 Ubuntu:24.04/noble-security [amd64])",
        ]),
        [Other, Other, UbuntuSecurity]
    );
}

#[test]
fn a_line_or_a_number_that_does_not_add_up_is_an_error() {
    let one = "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.";
    assert!(plan(&output(&[PHP_24], one)).is_ok());
    for bad in [
        output(&[], one),
        output(&[PHP_24, PCRE_24], one),
        output(&[PHP_24], "Upgrading: 1, Installing: 0, Removing: 0, Not Upgrading: 0"),
        output(&[PHP_24], "1 upgraded, 0 set aside, 0 to remove and 0 not upgraded."),
        output(
            &[PHP_24],
            "1 upgraded, 0 newly installed, 0 to remove and 2 not upgraded.",
        ),
        output(&["Inst php8.5-redis 1.0-1 => 6.3.0-5"], one),
        output(&["Inst php8.5-redis [1.0-1] (6.3.0-5)"], one),
        String::new(),
        "Reading package lists...\n".into(),
    ] {
        assert!(plan(&bad).is_err(), "{bad}");
    }
    let nothing = plan("0 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n").unwrap();
    assert!(nothing.packages.is_empty() && nothing.kept_back.is_empty());
}

#[test]
fn a_phased_update_does_not_wait_and_a_kept_back_one_does() {
    let text = "The following upgrades have been deferred due to phasing:
  python3-pkg-resources python3-setuptools
  perl-base
The following packages have been kept back:
  php8.5-redis linux-generic
The following packages will be upgraded:
  php8.5-common
1 upgraded, 0 newly installed, 0 to remove and 5 not upgraded.
";
    let plan = plan(&format!("{text}{COMMON_26}\n")).unwrap();
    assert_eq!(plan.kept_back, ["php8.5-redis", "linux-generic"]);
    assert_eq!(plan.packages.len(), 1);
}

#[test]
fn a_kept_back_package_gets_its_origin_from_the_policy() {
    // Real output of `apt-cache policy` on Ubuntu 26.04.
    let policy = "php8.5-redis:
  Installed: 1.0-1
  Candidate: 6.3.0-5+debsuryorg26.04.1+1
  Version table:
     6.3.0-5+debsuryorg26.04.1+1 600
         -1 https://packages.sury.org/php resolute/main amd64 Packages
     6.2.0-1ubuntu1 500
        500 http://sgp1.clouds.archive.ubuntu.com/ubuntu resolute/universe amd64 Packages
 *** 1.0-1 100
        100 /var/lib/dpkg/status
php8.5-cli:
  Installed: 8.5.4-0ubuntu1
  Candidate: 8.5.4-0ubuntu1.9
  Version table:
     8.5.4-0ubuntu1.9 500
        500 http://sgp1.clouds.archive.ubuntu.com/ubuntu resolute-updates/main amd64 Packages
        500 http://security.ubuntu.com/ubuntu resolute-security/main amd64 Packages
 *** 8.5.4-0ubuntu1 500
        500 http://sgp1.clouds.archive.ubuntu.com/ubuntu resolute/main amd64 Packages
        100 /var/lib/dpkg/status
";
    let redis = candidate(policy, "php8.5-redis", None).unwrap();
    assert_eq!((redis.kind, release(&redis.version)), (WaitingKind::Php, "6.3.0"));
    let cli = candidate(policy, "php8.5-cli", None).unwrap();
    assert_eq!(
        (cli.kind, release(&cli.version)),
        (WaitingKind::UbuntuSecurity, "8.5.4")
    );
    assert!(candidate(policy, "linux-generic", None).is_err());
}

#[test]
fn a_security_fix_behind_a_newer_ordinary_version_still_counts() {
    // Real output on Ubuntu 24.04, where the security archive has nothing above the installed version.
    let current = "linux-image-virtual:
  Installed: 6.8.0-155.155
  Candidate: 6.8.0-163.163
  Version table:
     6.8.0-163.163 500
        500 http://mirrors.digitalocean.com/ubuntu noble-updates/main amd64 Packages
 *** 6.8.0-155.155 500
        500 http://security.ubuntu.com/ubuntu noble-security/main amd64 Packages
        100 /var/lib/dpkg/status
     6.8.0-31.31 500
        500 http://mirrors.digitalocean.com/ubuntu noble/main amd64 Packages
";
    assert!(!security_waits(current, "linux-image-virtual"));
    let ordinary = candidate(current, "linux-image-virtual", None).unwrap();
    assert_eq!(ordinary.kind, WaitingKind::Other);
    // The same server, one security fix later.
    let behind = current.replace(
        " *** 6.8.0-155.155 500\n",
        "     6.8.0-160.160 500\n        500 http://security.ubuntu.com/ubuntu noble-security/main amd64 Packages\n *** 6.8.0-155.155 500\n",
    );
    assert!(security_waits(&behind, "linux-image-virtual"));
    assert_eq!(
        candidate(&behind, "linux-image-virtual", None).unwrap().kind,
        WaitingKind::Kernel
    );
    // A new package has no installed version, so its archive decides.
    assert!(!security_waits(
        &behind.replace(" *** ", "     "),
        "linux-image-virtual"
    ));
    assert!(!security_waits(&behind, "bc"));
}

#[test]
fn packages_of_one_program_are_one_update() {
    let text = [
        SHARED_26,
        PCRE_24,
        "Inst php8.4-redis [6.2.0-1+debsuryorg24.04.1+1] (6.3.0-5+debsuryorg24.04.1+1 noble [amd64])",
        "Inst php8.4-cli [8.4.28-1+debsuryorg24.04.1+1] (8.4.29-1+debsuryorg24.04.1+1 noble [amd64])",
        "Inst php8.5-common [8.5.13-1+debsuryorg24.04.1+1] (8.5.14-1+debsuryorg24.04.1+1 noble [amd64])",
        POSTGRESQL,
        "Inst postgresql-client-18 [18.7-1.pgdg24.04+1] (18.8-1.pgdg24.04+1 PostgreSQL for Debian/Ubuntu repository:noble-pgdg [amd64])",
        MYSQL,
        "Inst mysql-common [9.7.3-1ubuntu24.04] (9.7.4.1-1ubuntu24.04 MySQL:repo.mysql.com [amd64])",
        "Inst mariadb-server [1:12.3.3+maria~ubu2404] (1:12.3.4+maria~ubu2404 MariaDB:noble [amd64])",
        "Inst libmariadb3 [1:12.3.3+maria~ubu2404] (1:12.3.4+maria~ubu2404 MariaDB:noble [amd64])",
        "Inst galera-4 [26.4.24-ubu2404] (26.4.25-ubu2404 MariaDB:noble [amd64])",
        UBUNTU_24,
        ORDINARY_24,
    ];
    let plan = plan(&output(
        &text,
        "12 upgraded, 2 newly installed, 0 to remove and 0 not upgraded.",
    ))
    .unwrap();
    assert_eq!(
        group(plan.packages, RULES, true, &HashSet::new(), &HashSet::new()),
        [
            waits(WaitingKind::Php, Some("8.4"), Some("8.4.29"), 4),
            waits(WaitingKind::Php, Some("8.5"), Some("8.5.14"), 1),
            waits(WaitingKind::Postgresql, Some("18"), Some("18.8"), 2),
            waits(WaitingKind::Mysql, Some("9.7"), Some("9.7.4.1"), 2),
            waits(WaitingKind::Mariadb, None, None, 1),
            waits(WaitingKind::Mariadb, Some("12.3"), Some("12.3.4"), 2),
            waits(WaitingKind::UbuntuSecurity, None, None, 1),
            waits(WaitingKind::Other, None, None, 1),
        ]
    );
}

#[test]
fn a_database_excluded_from_nightly_updates_still_counts_as_a_security_fix() {
    for (family, name) in [
        ("mysql", "mysql-server-8.0"),
        ("mariadb", "mariadb-server"),
        ("percona", "percona-server-server"),
        ("postgresql", "postgresql-16"),
    ] {
        let line = format!("Inst {name}:amd64 [1] (2 Ubuntu:24.04/noble-security [amd64])");
        let rules = format!("{RULES}Unattended-Upgrade::Package-Blacklist:: \"^{family}\";\n").leak();
        let updates = waiting(&[&line, UBUNTU_24], rules, "1");
        assert_eq!(updates.len(), 2, "{name}: {updates:?}");
        assert!(
            updates
                .iter()
                .all(|update| update.kind == WaitingKind::UbuntuSecurity && update.packages == 1)
        );
        let kept = updates.iter().find(|update| update.by_hand).unwrap();
        assert_eq!(
            serde_json::to_value(kept).unwrap()["kept_database"],
            serde_json::json!([name])
        );
        assert_eq!(updates.iter().filter(|update| !update.by_hand).count(), 1);

        let manual = waiting(&[&line, UBUNTU_24], rules, "0");
        assert!(manual.iter().all(|update| update.by_hand));
        assert!(manual.contains(kept), "{name}: {manual:?}");
    }
}

#[test]
fn only_the_excluded_packages_of_the_postgresql_source_need_a_person() {
    let library = "Inst libpq5 (18.8-1.pgdg24.04+1 PostgreSQL for Debian/Ubuntu repository:noble-pgdg [amd64])";
    let rules = format!("{RULES}Unattended-Upgrade::Package-Blacklist:: \"^postgresql\";\n").leak();
    let updates = waiting(&[POSTGRESQL, library], rules, "1");
    assert_eq!(updates.len(), 2, "{updates:?}");
    let kept = updates.iter().find(|update| update.by_hand).unwrap();
    assert_eq!(kept.kind, WaitingKind::Postgresql);
    assert_eq!(
        serde_json::to_value(kept).unwrap()["kept_database"],
        serde_json::json!(["postgresql-18"])
    );
    assert_eq!(updates.iter().filter(|update| !update.by_hand).count(), 1);
}

#[test]
fn a_library_that_a_person_left_out_waits_too() {
    let library = "Inst libpq5 (18.8-1.pgdg24.04+1 PostgreSQL for Debian/Ubuntu repository:noble-pgdg [amd64])";
    let list = "Unattended-Upgrade::Package-Blacklist:: ";
    let rules = format!("{RULES}{list}\"^postgresql\";\n{list}\"^libpq\";\n").leak();
    let updates = waiting(&[POSTGRESQL, library], rules, "1");
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert!(updates.iter().all(|update| update.by_hand), "{updates:?}");
}

#[test]
fn all_excluded_postgresql_packages_keep_their_names_after_grouping() {
    let shared = "Inst postgresql-common (1 PostgreSQL for Debian/Ubuntu repository:noble-pgdg [amd64])";
    let rules = format!("{RULES}Unattended-Upgrade::Package-Blacklist:: \"^postgresql\";\n").leak();
    let updates = waiting(&[shared, POSTGRESQL], rules, "1");
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].packages, 2);
    assert_eq!(
        updates[0].kept_database.as_ref().unwrap(),
        &["postgresql-18", "postgresql-common"]
    );
}
