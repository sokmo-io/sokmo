use super::*;
use std::collections::BTreeMap;

const NOW: i64 = 1_798_100_000;
const DAY: i64 = 86_400;

fn listener(address: &str, port: u16, program: &str, user: &str) -> Listener {
    Listener {
        udp: false,
        address: address.into(),
        port,
        program: Some(program.into()),
        user: Some(user.into()),
    }
}

fn allow(port: u16, protocol: &str, from: Option<&str>) -> FirewallRule {
    FirewallRule {
        allow: true,
        ports: Some((port, port)),
        protocol: Some(protocol.into()),
        from: from.map(Into::into),
        ..FirewallRule::default()
    }
}

fn path(path: &str, user: &str, mode: u32) -> PathFact {
    PathFact {
        path: path.into(),
        user: user.into(),
        group: user.into(),
        mode,
    }
}

fn user(name: &str, root: Option<&str>) -> UserSignIn {
    UserSignIn {
        user: name.into(),
        root: root.map(Into::into),
        ..UserSignIn::default()
    }
}

/// A server as Sokmo sets it up, with two sites.
fn healthy() -> (SecurityFacts, Needs) {
    let site = |id: u64, user: &str, slug: &str| SiteFacts {
        id,
        user: user.into(),
        home: Some(path(&format!("/home/{user}"), user, 0o750)),
        folder: Some(path(&format!("/home/{user}/{slug}"), user, 0o755)),
        env: Some(path(&format!("/home/{user}/{slug}/shared/.env"), user, 0o600)),
        groups: vec!["sokmo-sites".into()],
        debug: Some(false),
        cached_debug: None,
    };
    let certificate = |site, name: &str| Certificate {
        site,
        name: name.into(),
        from: Some(NOW - 30 * DAY),
        until: Some(NOW + 60 * DAY),
        issuer: Some("Let's Encrypt".into()),
        trusted: true,
    };
    let key = |user: &str, fingerprint: &str, comment: &str| KeyFact {
        user: user.into(),
        fingerprint: fingerprint.into(),
        kind: "ssh-ed25519".into(),
        comment: comment.into(),
        file: "/root/.ssh/authorized_keys".into(),
    };
    let facts = SecurityFacts {
        now: NOW,
        sign_in: Some(SignIn {
            ports: vec![22],
            penalties: false,
            users: vec![user("root", Some("without-password")), user("sokmo", None)],
        }),
        keys: Some(vec![
            key("sokmo", "SHA256:sokmo", ""),
            key("root", "SHA256:maria", "maria@laptop"),
        ]),
        key_uses: Some(Vec::new()),
        full_rights: Some(vec![FullRights {
            user: "root".into(),
            through: vec![Through::UserId],
        }]),
        listeners: Some(vec![
            listener("0.0.0.0", 22, "sshd", "root"),
            listener("*", 80, "nginx", "root"),
            listener("*", 443, "nginx", "root"),
            Listener {
                udp: true,
                ..listener("0.0.0.0", 443, "nginx", "root")
            },
            Listener {
                udp: true,
                ..listener("203.0.113.9", 68, "systemd-network", "systemd-network")
            },
            listener("127.0.0.1", 5432, "postgres", "postgres"),
            listener("127.0.0.1", 3306, "mysqld", "mysql"),
            listener("0.0.0.0", 9000, "shop", "site_1"),
        ]),
        firewall: Some(Firewall {
            active: true,
            closed: true,
            rules: vec![
                allow(22, "tcp", None),
                allow(80, "tcp", None),
                allow(443, "tcp", None),
                allow(443, "udp", None),
            ],
        }),
        blocking: Some(Blocking {
            running: true,
            banned: Some(2),
            tries: Some(5),
            seconds: Some(3600),
        }),
        automatic_updates: Some(true),
        restart: Some(Restart::default()),
        sites: Some(vec![site(1, "site_1", "shop"), site(2, "site_2", "blog")]),
        certificates: Some(vec![
            certificate(1, "shop.example.com"),
            certificate(2, "blog.example.com"),
        ]),
    };
    let known = |id, name: &str| SiteNeeds {
        id,
        name: name.into(),
        laravel: true,
    };
    let backup = |site, name: &str| SiteBackup {
        site,
        name: name.into(),
        state: BackupState::Good,
        last: Some(NOW - 3600),
        tested: Some(NOW - 3 * DAY),
        test_overdue: false,
        test_failed: None,
    };
    let needs = Needs {
        now: NOW,
        today: (2026, 12, 24),
        web: true,
        ssh_port: 22,
        keys: BTreeMap::from([("SHA256:maria".into(), "Maria Chen".into())]),
        own_key: Some("SHA256:sokmo".into()),
        key_memory: BTreeMap::from([(
            "SHA256:maria".into(),
            KeyMemory {
                first_seen: NOW - DAY,
                last_used: None,
            },
        )]),
        sites: vec![known(1, "shop"), known(2, "blog")],
        updates: UpdateNeeds {
            waiting_since: None,
            last: Some(NOW - 3600),
        },
        started_at: Some(NOW - 12 * DAY),
        versions: vec![Version {
            name: "PHP 8.5".into(),
            until: (2029, 12, 31),
            page: Page::SitePhp,
            site: Some(1),
        }],
        backups: vec![backup(1, "shop"), backup(2, "blog")],
    };
    (facts, needs)
}

type Change = fn(&mut SecurityFacts, &mut Needs);

fn after(change: Change) -> Vec<Checked> {
    let (mut facts, mut needs) = healthy();
    change(&mut facts, &mut needs);
    judge(&facts, &needs)
}

fn of(checked: &[Checked], check: Check) -> &Checked {
    checked.iter().find(|one| one.check == check).unwrap()
}

#[test]
fn a_server_that_sokmo_set_up_is_fine_in_every_check() {
    let checked = after(|_, _| {});
    let facts: Vec<_> = checked
        .iter()
        .map(|one| {
            assert_eq!(one.state, State::Fine, "{one:?}");
            one.fact.as_ref().map_or("", |fact| &fact.text)
        })
        .collect();
    assert_eq!(
        facts,
        [
            "Passwords are off, also for root",
            "1 key of 1 person",
            "root and the Sokmo agent",
            "22, 80 and 443",
            "MySQL and PostgreSQL listen on this server only",
            "For an hour after 5 tries",
            "Last one",
            "Runs since",
            "PHP 8.5 until December 2029",
            "2 sites, 2 users",
            "Debug mode is off on 2 Laravel sites",
            "The next one renews on",
            "Last one",
            "Last one",
        ]
    );
}

/// Answers of `sokmo-agent security look` on two servers that Sokmo set up, with other names and addresses.
#[test]
fn the_answers_of_real_servers_need_a_look_only_at_the_key_without_a_name() {
    for (answer, sites, ways) in [
        (
            include_str!("answers/ubuntu-24.04.json"),
            &[(23, "shop")][..],
            "1 site, 1 user",
        ),
        (
            include_str!("answers/ubuntu-26.04.json"),
            &[(24, "shop"), (22, "blog")],
            "2 sites, 2 users",
        ),
    ] {
        let facts = SecurityFacts::parse(answer).unwrap();
        let own = facts.keys.as_ref().unwrap().iter().find(|key| key.user == "sokmo");
        let (_, mut needs) = healthy();
        needs.now = facts.now;
        needs.own_key = own.map(|key| key.fingerprint.clone());
        needs.key_memory = BTreeMap::new();
        needs.started_at = Some(facts.now - DAY);
        needs.sites = sites
            .iter()
            .map(|(id, name)| SiteNeeds {
                id: *id,
                name: (*name).into(),
                laravel: true,
            })
            .collect();
        let checked = judge(&facts, &needs);
        for one in &checked {
            let kinds: Vec<_> = one.findings.iter().map(|finding| finding.kind).collect();
            if one.check == Check::Keys {
                assert_eq!(kinds, [Kind::KeyWithoutName]);
            } else {
                let nothing = one.check == Check::Databases && ways.starts_with('2');
                let state = if nothing { State::DoesNotApply } else { State::Fine };
                assert_eq!((one.state, kinds), (state, vec![]), "{one:?}");
            }
        }
        assert_eq!(of(&checked, Check::Ports).fact.as_ref().unwrap().text, "22, 80 and 443");
        assert_eq!(of(&checked, Check::SiteFiles).fact.as_ref().unwrap().text, ways);
    }
}

#[test]
fn each_problem_is_named_by_its_own_check_and_by_no_other() {
    use Check as C;
    use Kind as K;
    let cases: &[(&str, Change, Check, Kind, &str)] = &[
        (
            "password for everyone",
            |f, _| f.sign_in.as_mut().unwrap().users[1].password = true,
            C::KeysOnly,
            K::PasswordSignIn,
            "Password sign-in is on",
        ),
        (
            "the keyboard way asks for the password too",
            |f, _| f.sign_in.as_mut().unwrap().users[1].keyboard = true,
            C::KeysOnly,
            K::PasswordSignIn,
            "Password sign-in is on",
        ),
        (
            "root with a password",
            |f, _| {
                let root = &mut f.sign_in.as_mut().unwrap().users[0];
                root.password = true;
                root.root = Some("yes".into());
            },
            C::KeysOnly,
            K::PasswordSignIn,
            "root can sign in with a password",
        ),
        (
            "a key that says nothing",
            |f, n| {
                f.keys.as_mut().unwrap()[1].comment.clear();
                n.keys.clear();
            },
            C::Keys,
            K::KeyWithoutName,
            "A key of root has no name",
        ),
        (
            "a key that nobody uses",
            |_, n| n.key_memory.get_mut("SHA256:maria").unwrap().first_seen = NOW - 181 * DAY,
            C::Keys,
            K::KeyNotUsed,
            "The key Maria Chen is not used",
        ),
        (
            "a second administrator",
            |f, _| {
                f.full_rights.as_mut().unwrap().push(FullRights {
                    user: "deploy".into(),
                    through: vec![Through::Group("sudo".into())],
                });
            },
            C::FullRights,
            K::FullRights,
            "deploy has full rights",
        ),
        (
            "an open port",
            |f, _| {
                f.listeners
                    .as_mut()
                    .unwrap()
                    .push(listener("0.0.0.0", 8080, "node", "root"));
                f.firewall.as_mut().unwrap().rules.push(allow(8080, "tcp", None));
            },
            C::Ports,
            K::OpenPort,
            "Port 8080 is open to everyone",
        ),
        (
            "Docker goes past the firewall",
            |f, _| {
                f.listeners
                    .as_mut()
                    .unwrap()
                    .push(listener("0.0.0.0", 8080, "docker-proxy", "root"));
            },
            C::Ports,
            K::OpenPort,
            "Port 8080 is open to everyone",
        ),
        (
            "no firewall",
            |f, _| f.firewall.as_mut().unwrap().active = false,
            C::Ports,
            K::FirewallOff,
            "The firewall is off",
        ),
        (
            "an open default",
            |f, _| f.firewall.as_mut().unwrap().closed = false,
            C::Ports,
            K::FirewallOff,
            "The firewall lets everything in",
        ),
        (
            "a database on all addresses behind the firewall",
            |f, _| f.listeners.as_mut().unwrap()[5].address = "0.0.0.0".into(),
            C::Databases,
            K::DatabaseListens,
            "PostgreSQL listens on all addresses",
        ),
        (
            "a database that the firewall lets through",
            |f, _| {
                f.listeners.as_mut().unwrap()[6].address = "*".into();
                f.firewall.as_mut().unwrap().rules.push(allow(3306, "tcp", None));
            },
            C::Databases,
            K::DatabaseOpen,
            "MySQL answers the internet",
        ),
        (
            "no fail2ban",
            |f, _| f.blocking = Some(Blocking::default()),
            C::WrongSignIns,
            K::NoBlocking,
            "Wrong sign-ins are not blocked",
        ),
        (
            "no automatic updates",
            |f, _| f.automatic_updates = Some(false),
            C::SecurityUpdates,
            K::NoAutomaticUpdates,
            "Security updates do not install by themselves",
        ),
        (
            "an update that waits, whatever the setting says",
            |_, n| n.updates.waiting_since = Some(NOW - 3 * DAY),
            C::SecurityUpdates,
            K::UpdateWaits,
            "A security update has waited for 3 days",
        ),
        (
            "a restart that waits",
            |f, _| {
                f.restart = Some(Restart {
                    waits: true,
                    since: Some(NOW - 8 * DAY),
                });
            },
            C::Restart,
            K::RestartWaits,
            "A restart has waited for 8 days",
        ),
        (
            "a version without fixes",
            |_, n| n.versions[0].until = (2026, 12, 23),
            C::Versions,
            K::VersionEnded,
            "PHP 8.5 gets no more fixes",
        ),
        (
            "an open folder",
            |f, _| f.sites.as_mut().unwrap()[0].home.as_mut().unwrap().mode = 0o755,
            C::SiteFiles,
            K::FolderOpen,
            "Others can open the files of shop",
        ),
        (
            "an open .env",
            |f, _| f.sites.as_mut().unwrap()[1].env.as_mut().unwrap().mode = 0o644,
            C::SiteFiles,
            K::EnvironmentOpen,
            "Others can read the .env of blog",
        ),
        (
            "a site in the group of another",
            |f, _| f.sites.as_mut().unwrap()[0].groups.push("site_2".into()),
            C::SiteFiles,
            K::SiteInGroup,
            "shop is in the group site_2",
        ),
        (
            "debug mode",
            |f, _| f.sites.as_mut().unwrap()[0].debug = Some(true),
            C::ErrorPages,
            K::DebugMode,
            "Debug mode is on for shop",
        ),
        (
            "debug mode in the settings of the last deploy",
            |f, _| f.sites.as_mut().unwrap()[0].cached_debug = Some(true),
            C::ErrorPages,
            K::DebugMode,
            "Debug mode is on for shop",
        ),
        (
            "no certificate",
            |f, _| f.certificates.as_mut().unwrap()[0].until = None,
            C::Certificates,
            K::NoCertificate,
            "shop.example.com has no HTTPS",
        ),
        (
            "a certificate for another name",
            |f, _| f.certificates.as_mut().unwrap()[0].trusted = false,
            C::Certificates,
            K::BadCertificate,
            "Browsers do not accept the certificate of shop.example.com",
        ),
        (
            "a certificate that nobody renewed",
            |f, _| {
                let certificate = &mut f.certificates.as_mut().unwrap()[0];
                (certificate.from, certificate.until) = (Some(NOW - 80 * DAY), Some(NOW + 10 * DAY));
            },
            C::Certificates,
            K::CertificateEnds,
            "The certificate of shop.example.com ends soon",
        ),
        (
            "no schedule",
            |_, n| {
                n.backups[0].state = BackupState::Unplanned;
                n.backups[0].last = None;
            },
            C::Backups,
            K::NoSchedule,
            "shop has no backup schedule",
        ),
        (
            "no new backup",
            |_, n| n.backups[1].state = BackupState::Late,
            C::Backups,
            K::BackupLate,
            "blog has no new backup",
        ),
        (
            "another database",
            |_, n| n.backups[1].state = BackupState::Elsewhere,
            C::Backups,
            K::OtherDatabase,
            "blog uses a database that Sokmo does not back up",
        ),
        (
            "no test",
            |_, n| n.backups[1].test_overdue = true,
            C::RestoreTests,
            K::NotTested,
            "No backup of blog was tested for 3 weeks",
        ),
        (
            "a failed test, which is worse than none",
            |_, n| {
                n.backups[1].test_overdue = true;
                n.backups[1].test_failed = Some("The backup is damaged.".into());
            },
            C::RestoreTests,
            K::TestFailed,
            "The last backup of blog could not be restored",
        ),
    ];
    for (name, change, check, kind, title) in cases {
        for one in after(*change) {
            if one.check == *check {
                assert_eq!(one.state, State::Look, "{name}");
                assert_eq!(one.fact, None, "{name}");
                let found: Vec<_> = one.findings.iter().map(|f| (f.kind, &*f.title)).collect();
                assert_eq!(found, [(*kind, *title)], "{name}");
            } else {
                assert_eq!(one.state, State::Fine, "{name}: {one:?}");
            }
        }
    }
}

#[test]
fn what_could_not_be_read_is_never_fine() {
    let cases: &[(Change, &[Check])] = &[
        (|f, _| f.sign_in = None, &[Check::KeysOnly]),
        (|f, _| f.keys = None, &[Check::Keys]),
        (|f, _| f.full_rights = None, &[Check::FullRights]),
        (|f, _| f.listeners = None, &[Check::Ports, Check::Databases]),
        (|f, _| f.firewall = None, &[Check::Ports, Check::Databases]),
        (|f, _| f.blocking = None, &[Check::WrongSignIns]),
        (|f, _| f.automatic_updates = None, &[Check::SecurityUpdates]),
        (|f, _| f.restart = None, &[Check::Restart]),
        (|_, n| n.versions.clear(), &[Check::Versions]),
        (|f, _| f.sites = None, &[Check::SiteFiles, Check::ErrorPages]),
        (
            |f, _| f.sites.as_mut().unwrap().truncate(1),
            &[Check::SiteFiles, Check::ErrorPages],
        ),
        (|f, _| f.certificates = None, &[Check::Certificates]),
        (
            |f, _| f.certificates.as_mut().unwrap().truncate(1),
            &[Check::Certificates],
        ),
    ];
    for (at, (change, unread)) in cases.iter().enumerate() {
        for one in after(*change) {
            let state = if unread.contains(&one.check) {
                State::NotRead
            } else {
                State::Fine
            };
            assert_eq!(one.state, state, "case {at}: {one:?}");
        }
    }
    // An answer without any part, as from an agent that names them all differently.
    let (_, needs) = healthy();
    let nothing = SecurityFacts::parse("{}").unwrap();
    let fine: Vec<_> = judge(&nothing, &needs)
        .into_iter()
        .filter(|one| one.state == State::Fine)
        .map(|one| one.check)
        .collect();
    assert_eq!(fine, [Check::Versions, Check::Backups, Check::RestoreTests]);
}

#[test]
fn a_problem_that_was_seen_counts_more_than_a_part_that_was_not_read() {
    let checked = after(|f, _| {
        f.certificates.as_mut().unwrap().truncate(1);
        f.certificates.as_mut().unwrap()[0].until = None;
    });
    assert_eq!(of(&checked, Check::Certificates).state, State::Look);
}

#[test]
fn a_check_without_anything_to_check_does_not_count() {
    let checked = after(|f, n| {
        f.sites = Some(Vec::new());
        f.certificates = Some(Vec::new());
        f.listeners
            .as_mut()
            .unwrap()
            .retain(|listener| !matches!(listener.port, 5432 | 3306));
        n.sites.clear();
        n.backups.clear();
    });
    let without: Vec<_> = checked
        .iter()
        .filter(|one| one.state == State::DoesNotApply)
        .map(|one| one.check)
        .collect();
    assert_eq!(
        without,
        [
            Check::Databases,
            Check::SiteFiles,
            Check::ErrorPages,
            Check::Certificates,
            Check::Backups,
            Check::RestoreTests
        ]
    );
    let not_laravel = after(|_, n| n.sites.iter_mut().for_each(|site| site.laravel = false));
    assert_eq!(of(&not_laravel, Check::ErrorPages).state, State::DoesNotApply);
}

#[test]
fn a_database_server_of_sokmo_is_fine() {
    let checked = after(|f, n| {
        n.web = false;
        n.sites.clear();
        f.listeners = Some(vec![
            listener("0.0.0.0", 22, "sshd", "root"),
            listener("10.0.0.5", 5432, "postgres", "postgres"),
            // Without a private network it listens on the server's own address, for named servers.
            listener("203.0.113.9", 5432, "postgres", "postgres"),
        ]);
        f.firewall.as_mut().unwrap().rules = vec![
            allow(22, "tcp", None),
            allow(5432, "tcp", Some("203.0.113.20")),
            allow(5432, "tcp", Some("10.0.0.7")),
        ];
    });
    assert_eq!(of(&checked, Check::Ports).fact.as_ref().unwrap().text, "22");
    assert_eq!(
        of(&checked, Check::Databases).fact.as_ref().unwrap().text,
        "PostgreSQL listens for chosen servers only"
    );
    // Visitors have nothing to do on it.
    let web = after(|_, n| n.web = false);
    let found: Vec<_> = of(&web, Check::Ports).findings.iter().map(|f| &*f.subject).collect();
    assert_eq!(found, ["80/tcp", "443/tcp", "443/udp"]);
}

#[test]
fn the_first_rule_of_the_firewall_that_fits_decides() {
    let at = |address: &str, rules: Vec<FirewallRule>| {
        Firewall {
            active: true,
            closed: true,
            rules,
        }
        .reach(&listener(address, 8080, "node", "root"))
    };
    let deny = |mut rule: FirewallRule| {
        rule.allow = false;
        rule
    };
    let v6 = |mut rule: FirewallRule| {
        rule.v6 = true;
        rule
    };
    let open = || allow(8080, "tcp", None);
    let range = FirewallRule {
        ports: Some((8000, 8100)),
        ..open()
    };
    let everything = FirewallRule {
        ports: None,
        protocol: None,
        ..open()
    };
    let card = FirewallRule {
        only_on: Some("tailscale0".into()),
        ..everything.clone()
    };
    let named = allow(8080, "tcp", Some("198.51.100.7"));
    let cases = [
        ("0.0.0.0", vec![], Reach::Closed),
        ("0.0.0.0", vec![open()], Reach::Everyone),
        ("0.0.0.0", vec![deny(open()), open()], Reach::Closed),
        ("0.0.0.0", vec![open(), deny(open())], Reach::Everyone),
        ("0.0.0.0", vec![range], Reach::Everyone),
        ("0.0.0.0", vec![everything], Reach::Everyone),
        ("0.0.0.0", vec![card], Reach::Named(vec!["tailscale0".into()])),
        ("0.0.0.0", vec![named], Reach::Named(vec!["198.51.100.7".into()])),
        ("0.0.0.0", vec![allow(8080, "udp", None)], Reach::Closed),
        // Closed on IPv4 and forgotten on IPv6.
        ("*", vec![deny(open()), v6(open())], Reach::Everyone),
        ("0.0.0.0", vec![v6(open())], Reach::Closed),
        ("127.0.0.1", vec![open()], Reach::Inside),
        ("::1", vec![v6(open())], Reach::Inside),
        ("10.0.0.5", vec![open()], Reach::Inside),
        ("100.100.3.4", vec![open()], Reach::Inside),
        ("fd12::1", vec![v6(open())], Reach::Inside),
        ("2001:db8::9", vec![v6(open())], Reach::Everyone),
    ];
    for (address, rules, reach) in cases {
        assert_eq!(at(address, rules.clone()), reach, "{address} {rules:?}");
    }
}

#[test]
fn a_port_closes_with_the_rule_that_opened_it() {
    let command = |rule: FirewallRule| {
        let (mut facts, needs) = healthy();
        let open = listener("0.0.0.0", 8080, "node", "root");
        facts.listeners.as_mut().unwrap().push(open);
        facts.firewall.as_mut().unwrap().rules.push(rule);
        let checked = judge(&facts, &needs);
        match &of(&checked, Check::Ports).findings[0].step {
            Step::Run { command, .. } => command.clone(),
            step => panic!("{step:?}"),
        }
    };
    assert_eq!(command(allow(8080, "tcp", None)), "sudo ufw delete allow 8080/tcp");
    let both = FirewallRule {
        protocol: None,
        ..allow(8080, "tcp", None)
    };
    assert_eq!(command(both), "sudo ufw delete allow 8080");
    let range = FirewallRule {
        ports: Some((8000, 8100)),
        ..allow(8080, "tcp", None)
    };
    assert_eq!(command(range), "sudo ufw prepend deny 8080/tcp");
}

/// Runs the command for an open `.env` with a `sudo` and a `chown` that only write down what they are asked.
#[cfg(unix)]
#[test]
fn the_command_for_an_open_file_stays_in_the_folder_of_the_site() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::{fs, process};

    let root = std::env::temp_dir().join(format!("sokmo-close-file-{}", process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("programs")).unwrap();
    let root = root.canonicalize().unwrap();
    let log = root.join("log");
    for (name, script) in [
        (
            "sudo",
            "if [ \"$1\" = -u ]; then echo \"as $2: $3 $4 $5\" >> \"$LOG\"; else exec \"$@\"; fi",
        ),
        ("chown", "echo \"$(pwd -P): chown $*\" >> \"$LOG\""),
    ] {
        let path = root.join("programs").join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let asked = |folder: &std::path::Path| {
        let (mut facts, needs) = healthy();
        let env = facts.sites.as_mut().unwrap()[1].env.as_mut().unwrap();
        (env.mode, env.path) = (0o644, folder.join(".env").display().to_string());
        let checked = judge(&facts, &needs);
        let Step::Run { command, .. } = &of(&checked, Check::SiteFiles).findings[0].step else {
            panic!("a command");
        };
        let _ = fs::remove_file(&log);
        let path = format!("{}:{}", root.join("programs").display(), std::env::var("PATH").unwrap());
        process::Command::new("sh")
            .args(["-c", command])
            .env("PATH", path)
            .env("LOG", &log)
            .status()
            .unwrap();
        fs::read_to_string(&log).unwrap_or_default()
    };

    let real = root.join("my shared");
    fs::create_dir(&real).unwrap();
    fs::write(real.join(".env"), "A=1").unwrap();
    let real_path = real.display();
    assert_eq!(
        asked(&real),
        format!("{real_path}: chown -h site_2:site_2 ./.env\nas site_2: chmod 600 {real_path}/.env\n")
    );
    // A folder on the way that leads somewhere else.
    let link = root.join("link");
    symlink(&real, &link).unwrap();
    assert_eq!(asked(&link), "");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_firewall_command_keeps_every_ssh_port_open() {
    let checked = after(|f, n| {
        f.firewall.as_mut().unwrap().active = false;
        f.sign_in.as_mut().unwrap().ports = vec![2222];
        n.ssh_port = 22;
    });
    let Step::Run { command, .. } = &of(&checked, Check::Ports).findings[0].step else {
        panic!()
    };
    assert_eq!(
        command,
        "sudo ufw allow 22/tcp && sudo ufw allow 2222/tcp && sudo ufw allow 80,443/tcp && sudo ufw allow 443/udp \
         && sudo ufw default deny incoming && sudo ufw enable"
    );
}

#[test]
fn a_password_that_is_only_asked_after_a_key_is_fine() {
    let state = |methods: &str, permit: &str| {
        let (mut facts, needs) = healthy();
        facts.sign_in.as_mut().unwrap().users = vec![UserSignIn {
            user: "root".into(),
            password: true,
            keyboard: true,
            root: Some(permit.into()),
            methods: Some(methods.into()),
        }];
        of(&judge(&facts, &needs), Check::KeysOnly).state
    };
    assert_eq!(state("publickey,password", "yes"), State::Fine);
    assert_eq!(state("publickey,password password", "yes"), State::Look);
    for permit in ["no", "without-password", "prohibit-password", "forced-commands-only"] {
        assert_eq!(state("password", permit), State::Fine, "{permit}");
    }
}

#[test]
fn a_newer_ssh_blocks_wrong_sign_ins_without_fail2ban() {
    let checked = after(|f, _| {
        f.blocking = Some(Blocking::default());
        f.sign_in.as_mut().unwrap().penalties = true;
    });
    assert_eq!(of(&checked, Check::WrongSignIns).state, State::Fine);
}

#[test]
fn waiting_has_a_time_before_it_is_a_problem() {
    let checked = after(|f, n| {
        n.updates.waiting_since = Some(NOW - DAY);
        n.versions[0].until = (2027, 5, 1);
        f.restart = Some(Restart {
            waits: true,
            since: Some(NOW - 6 * DAY),
        });
    });
    assert!(checked.iter().all(|one| one.state == State::Fine));
    let fact = |check| of(&checked, check).fact.clone().unwrap();
    assert_eq!(fact(Check::Restart).text, "One is due, since");
    assert_eq!(fact(Check::Versions).text, "PHP 8.5 only until May 2027");
}

#[test]
fn a_site_that_is_not_set_up_yet_is_not_looked_for() {
    let checked = after(|f, _| {
        f.sites.as_mut().unwrap().push(SiteFacts {
            id: 99,
            debug: Some(true),
            ..SiteFacts::default()
        });
        f.certificates.as_mut().unwrap().push(Certificate {
            site: 99,
            name: "new.example.com".into(),
            ..Certificate::default()
        });
    });
    assert!(checked.iter().all(|one| one.state == State::Fine));
}

#[test]
fn the_command_names_the_time_and_asks_for_certificates_only_when_told() {
    assert_eq!(
        look(1_798_000_000, false).script,
        "sudo -n /usr/sbin/sokmo-agent security look 1798000000"
    );
    assert!(look(1, true).script.ends_with(" look 1 certificates"));
}

#[test]
fn every_check_has_its_words() {
    let mut keys: Vec<_> = Check::ALL.iter().map(|check| check.key()).collect();
    for check in Check::ALL {
        assert_eq!(serde_json::to_value(check).unwrap(), check.key());
        assert!(!check.sources().is_empty());
        assert!(check.sources().iter().all(|source| source.url.starts_with("https://")));
        assert!(check.why().ends_with('.') && !check.title().ends_with('.'));
    }
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 14);
}

#[test]
fn only_the_word_after_app_debug_counts() {
    for (text, on) in [
        ("APP_DEBUG=true\n", Some(true)),
        ("APP_DEBUG=\"true\"\n", Some(true)),
        ("APP_DEBUG=(true)\n", Some(true)),
        ("APP_DEBUG=1\n", Some(true)),
        ("APP_DEBUG=false\n", Some(false)),
        ("APP_DEBUG=\n", Some(false)),
        ("APP_DEBUG=(null)\n", Some(false)),
        ("# APP_DEBUG=true\nAPP_ENV=production\n", None),
        ("APP_DEBUG=false\nAPP_DEBUG=true\n", Some(true)),
        ("XAPP_DEBUG=true\n", None),
    ] {
        assert_eq!(debug_mode(text, Some(crate::Runtime::Php)), on, "{text}");
    }
}

#[test]
fn a_comment_after_app_debug_does_not_turn_debug_on() {
    use crate::Runtime;
    for runtime in [Some(Runtime::Php), Some(Runtime::Go), Some(Runtime::Rust), None] {
        assert_eq!(debug_mode("APP_DEBUG=false # only locally", runtime), Some(false));
    }
}

#[test]
fn only_rust_reads_off_and_no_as_false() {
    use crate::Runtime;
    for word in ["off", "no", "OFF", "No"] {
        let file = format!("APP_DEBUG={word}");
        assert_eq!(debug_mode(&file, Some(Runtime::Rust)), Some(false));
        for runtime in [Some(Runtime::Php), Some(Runtime::Go), None] {
            assert_eq!(debug_mode(&file, runtime), Some(true));
        }
    }
}

/// PHP leaves such a name as it stands, and a text that is not empty turns debug on.
#[test]
fn a_name_that_php_does_not_find_leaves_debug_on() {
    use crate::Runtime;
    for file in [
        "APP_DEBUG=${MISSING}",
        "APP_DEBUG=${MISSING} # note",
        "APP_DEBUG=false\u{a0}# note",
    ] {
        assert_eq!(debug_mode(file, Some(Runtime::Php)), Some(true), "{file}");
        assert_eq!(debug_mode(file, Some(Runtime::Go)), Some(false), "{file}");
        assert_eq!(debug_mode(file, Some(Runtime::Rust)), Some(false), "{file}");
    }
}

#[test]
fn only_the_debug_of_the_app_counts_in_the_settings_of_laravel() {
    let config = |app: &str| {
        format!(
            "<?php return array (\n  'ai' => \n  array (\n    'debug' => true,\n  ),\n  'app' => \n  array (\n    \
             'name' => 'Shop',\n{app}  ),\n  'broadcasting' => \n  array (\n    'debug' => true,\n  ),\n);\n"
        )
    };
    assert_eq!(cached_debug(&config("    'debug' => true,\n")), Some(true));
    assert_eq!(cached_debug(&config("    'debug' => false,\n")), Some(false));
    assert_eq!(cached_debug(&config("")), None);
    assert_eq!(cached_debug("<?php return array (\n);\n"), None);
}
