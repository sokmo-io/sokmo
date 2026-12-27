use std::io::Write;
use std::process::{Command, Stdio};

use super::*;

const OURS: &str = "203.0.113.7";
const CLOUDFLARES: &str = "104.16.0.9";

fn failed(problem: &str, said: &str) -> NoCertificate {
    NoCertificate {
        name: "shop.example.com".into(),
        tried: Some(1),
        problem: self::problem(problem),
        said: Some(safe_text(said)),
        ..NoCertificate::default()
    }
}

fn obstacle(problem: &str, said: &str) -> Obstacle {
    failed(problem, said).obstacle(
        |address| address.to_string() == OURS,
        |address| address.to_string() == CLOUDFLARES,
    )
}

/// The sentences are those of Boulder, the program behind Let's Encrypt.
#[test]
fn each_sentence_of_lets_encrypt_has_its_reason() {
    let page = "http://shop.example.com/.well-known/acme-challenge/kX_9-a";
    let until = || Some("2026-12-28T14:05:00Z".to_owned());
    for (problem, said, expected) in [
        (
            "caa",
            "While processing CAA for shop.example.com: CAA record for example.com prevents issuance",
            Obstacle::Caa {
                at: Some("example.com".into()),
            },
        ),
        (
            // At the end of an order certbot prints no word.
            "",
            "Error finalizing order :: While processing CAA for shop.example.com: CAA record for shop.example.com \
             prevents issuance",
            Obstacle::Caa {
                at: Some("shop.example.com".into()),
            },
        ),
        (
            "",
            "too many certificates (50) already issued for \"example.com\" in the last 168h0m0s, retry after \
             2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/#new-certificates",
            Obstacle::TooManyCertificates {
                domain: Some("example.com".into()),
                until: until(),
            },
        ),
        (
            "rateLimited",
            "too many certificates (5) already issued for this exact set of identifiers in the last 168h0m0s, retry \
             after 2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/#new-certificates",
            Obstacle::TooManyCertificates {
                domain: None,
                until: until(),
            },
        ),
        (
            "rateLimited",
            "too many failed authorizations (5) for \"shop.example.com\" in the last 1h0m0s, retry after \
             2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/",
            Obstacle::TooManyFailures { until: until() },
        ),
        (
            "rateLimited",
            "too many new orders (300) from this account in the last 3h0m0s, retry after soon",
            Obstacle::TooManyOrders { until: None },
        ),
        ("rateLimited", "Service busy; retry later.", Obstacle::Away),
        (
            "rateLimited",
            "Your account is temporarily prevented from requesting certificates for shop.example.com and possibly \
             others. Please visit: https://portal.letsencrypt.org/sfe/v1/unpause?jwt=ey.ey.x",
            Obstacle::Unknown,
        ),
        (
            "connection",
            &format!("{OURS}: Fetching {page}: Timeout during connect (likely firewall problem)"),
            Obstacle::NoAnswer {
                port: 80,
                address: OURS.parse().ok(),
            },
        ),
        (
            "connection",
            &format!("During secondary validation: {OURS}: Fetching {page}: Connection refused"),
            Obstacle::NoAnswer {
                port: 80,
                address: OURS.parse().ok(),
            },
        ),
        (
            "connection",
            &format!("{OURS}: Fetching https://shop.example.com/x: Connection refused"),
            Obstacle::NoAnswer {
                port: 443,
                address: OURS.parse().ok(),
            },
        ),
        (
            "connection",
            &format!("{OURS}: Timeout during connect (likely firewall problem)"),
            Obstacle::NoAnswer {
                port: 443,
                address: OURS.parse().ok(),
            },
        ),
        (
            "connection",
            &format!("{OURS}: Fetching {page}: redirect loop detected"),
            Obstacle::WrongAnswer { status: None },
        ),
        (
            "connection",
            &format!("2001:db8::9: Fetching {page}: Connection refused"),
            Obstacle::Elsewhere {
                address: "2001:db8::9".parse().unwrap(),
            },
        ),
        (
            "unauthorized",
            &format!("198.51.100.4: Invalid response from {page}: 404"),
            Obstacle::Elsewhere {
                address: "198.51.100.4".parse().unwrap(),
            },
        ),
        (
            "unauthorized",
            &format!("{CLOUDFLARES}: Invalid response from {page}: 526"),
            Obstacle::Cloudflare { status: Some(526) },
        ),
        (
            "unauthorized",
            &format!("{CLOUDFLARES}: Cannot negotiate ALPN protocol \"acme-tls/1\" for tls-alpn-01 challenge"),
            Obstacle::Cloudflare { status: None },
        ),
        (
            "unauthorized",
            &format!("{OURS}: Invalid response from {page}: 404"),
            Obstacle::WrongAnswer { status: Some(404) },
        ),
        (
            "unauthorized",
            "The key authorization file from the server did not match this challenge. Expected \"a.b\" (got \"<html>\")",
            Obstacle::WrongAnswer { status: None },
        ),
        (
            "unauthorized",
            "Cannot negotiate ALPN protocol \"acme-tls/1\" for tls-alpn-01 challenge",
            Obstacle::WrongAnswer { status: None },
        ),
        (
            "unauthorized",
            "Account is not valid, has status \"deactivated\"",
            Obstacle::Unknown,
        ),
        (
            "tls",
            &format!("{OURS}: remote error: tls: internal error"),
            Obstacle::WrongAnswer { status: None },
        ),
        (
            "dns",
            "DNS problem: NXDOMAIN looking up A for shop.example.com - check that a DNS record exists for this domain",
            Obstacle::NoRecord,
        ),
        (
            "dns",
            "no valid A records found for shop.example.com; no valid AAAA records found for shop.example.com",
            Obstacle::NoRecord,
        ),
        (
            "dns",
            "While processing CAA for shop.example.com: DNS problem: SERVFAIL looking up CAA for example.com - the \
             domain's nameservers may be malfunctioning",
            Obstacle::DnsTrouble,
        ),
        ("serverInternal", "Error creating new order", Obstacle::Away),
        (
            "",
            "requests.exceptions.ConnectionError: HTTPSConnectionPool(host='acme-v02.api.letsencrypt.org', port=443)",
            Obstacle::Away,
        ),
        (
            "",
            "[shop.example.com] creating new order: attempt 3: https://acme-v02.api.letsencrypt.org/acme/new-order: \
             performing request: Post \"https://acme-v02.api.letsencrypt.org/acme/new-order\": dial tcp: i/o timeout",
            Obstacle::Away,
        ),
        (
            "rejectedIdentifier",
            "The ACME server refuses to issue a certificate for this domain name, because it is forbidden by policy",
            Obstacle::Unknown,
        ),
        ("somethingNew", "A sentence that nobody knows yet", Obstacle::Unknown),
    ] {
        assert_eq!(obstacle(problem, said), expected, "{said}");
    }
}

/// Whoever answers under the name writes what stands in quotes.
#[test]
fn words_of_a_quoted_answer_decide_nothing() {
    for words in [
        "Service busy; retry later.",
        "too many certificates (50) already issued for example.com",
        "too many failed authorizations",
        "too many new orders",
        "CAA record for example.com prevents issuance",
    ] {
        let mismatch = format!(
            "The key authorization file from the server did not match this challenge. Expected \"a.b\" (got \"{words}\")"
        );
        assert_eq!(
            obstacle("unauthorized", &mismatch),
            Obstacle::WrongAnswer { status: None },
            "{words}"
        );
        let refused = format!("The name is forbidden by policy (got \"{words}\")");
        for problem in ["rejectedIdentifier", "rateLimited", ""] {
            assert_eq!(obstacle(problem, &refused), Obstacle::Unknown, "{problem} {words}");
        }
    }
    let status = format!("{OURS}: Invalid response from http://shop.example.com/x: \"a page: 503");
    assert_eq!(
        obstacle("unauthorized", &status),
        Obstacle::WrongAnswer { status: None }
    );
    let closed = format!("{OURS}: Fetching http://shop.example.com/x: Connection refused \"redirect\"");
    assert!(matches!(
        obstacle("connection", &closed),
        Obstacle::NoAnswer { port: 80, .. }
    ));
}

#[test]
fn a_file_of_the_server_is_read_as_data_from_outside() {
    let file = "here=yes\nnext=1700000900\ntried=1700000000\nby=https://acme-v02.api.letsencrypt.org/directory\n\
                type=connection\nsaid=203.0.113.7: Fetching http://shop.example.com/x: Connection refused\n";
    let known = NoCertificate::from_state("shop.example.com", file).unwrap();
    assert_eq!(
        known,
        NoCertificate {
            name: "shop.example.com".into(),
            not_here: false,
            cloudflare: None,
            expired: false,
            tried: Some(1_700_000_000),
            next: Some(1_700_000_900),
            gave_up: false,
            problem: Some("connection".into()),
            said: Some("203.0.113.7: Fetching http://…: Connection refused".into()),
            authority: None,
        }
    );
    let other = file.replace(
        "acme-v02.api.letsencrypt.org/",
        "acme-v02.api.letsencrypt.org.evil.example/",
    );
    let other = NoCertificate::from_state("shop.example.com", &other).unwrap();
    assert_eq!(other.authority.as_deref(), Some("The certificate authority"));

    let hostile = "here=no\nnext=-5\ntried=99999999999999999999999\ntype=../x\nsaid=planted";
    let known = NoCertificate::from_state("shop.example.com", hostile).unwrap();
    assert_eq!(
        (known.tried, known.next, &known.problem, &known.said),
        (None, None, &None, &None)
    );
    assert_eq!(known.obstacle(|_| true, |_| false), Obstacle::NotHere);

    assert_eq!(NoCertificate::from_state("shop.example.com", ""), None);
    assert_eq!(NoCertificate::from_state("shop.example.com", "said=x"), None);
    let long = format!("here=yes\nsaid={}", "x".repeat(STATE_LIMIT));
    assert_eq!(NoCertificate::from_state("shop.example.com", &long), None);
}

/// The server asked for itself and Cloudflare answered. That is newer than what the authority said hours ago.
#[test]
fn an_answer_of_cloudflare_in_place_of_the_server_is_a_reason_of_its_own() {
    let read = |file: &str| NoCertificate::from_state("shop.example.com", file).unwrap();
    let why = |file: &str| read(file).obstacle(|_| false, |_| false);
    let known = read("here=no\ncloudflare=526\nexpired=yes\nnext=1700000900\n");
    assert!(known.not_here && known.expired);
    assert_eq!(known.cloudflare, Some(526));
    assert_eq!(
        why("here=no\ncloudflare=526\n"),
        Obstacle::Cloudflare { status: Some(526) }
    );
    let tried = |said: &str| format!("here=no\ncloudflare=525\ntried=1700000000\n{said}\n");
    let through = Obstacle::Cloudflare { status: Some(525) };
    assert_eq!(
        why(&tried("type=connection\nsaid=198.51.100.4: Fetching http://x: Timeout")),
        through
    );
    assert_eq!(why(&tried("type=")), through);
    assert!(matches!(
        why(&tried("type=caa\nsaid=CAA record for example.com prevents issuance")),
        Obstacle::Caa { .. }
    ));

    for odd in ["", "x", "-1", "99", "600", "70000"] {
        let known = read(&format!("here=no\ncloudflare={odd}\nexpired=maybe\n"));
        assert_eq!((known.cloudflare, known.expired), (None, false), "{odd}");
    }
    let sent = NoCertificate {
        cloudflare: Some(7),
        ..NoCertificate::default()
    };
    assert_eq!(sent.cleaned().cloudflare, None);
}

#[test]
fn text_from_outside_is_one_short_line_without_links() {
    for (text, safe) in [
        ("a\u{1b}[31mb\u{202e}c\n\nd\te", "ab?c d e"),
        ("See (HTTPS://evil.example/a?b=c), then", "See (https://…), then"),
        ("\"http://evil.example\": no", "\"http://…\": no"),
        ("ws://a://b javascript://x", "ws://… javascript://…"),
        ("é://x", "é://…"),
        ("://", "://…"),
        ("  ", ""),
    ] {
        assert_eq!(safe_text(text), safe, "{text:?}");
        assert_eq!(safe_text(safe), safe, "a second time");
    }
    let word = |length: usize| "x".repeat(length);
    for long in [
        "word ".repeat(5_000),
        "é".repeat(5_000),
        format!("{} y", word(TEXT_LIMIT - 1)),
        format!("{} y", word(TEXT_LIMIT - 4)) + "yyyy",
        format!("{} y", word(TEXT_LIMIT - 5)) + "yyyy",
    ] {
        let safe = safe_text(&long);
        assert!(safe.len() <= TEXT_LIMIT && safe.ends_with('…'), "{}", safe.len());
        assert_eq!(safe_text(&safe), safe, "a second time");
    }
    let full = format!("{} y", word(TEXT_LIMIT - 2));
    assert_eq!(safe_text(&full), full, "all of it fits");
}

#[test]
fn what_a_server_sends_is_cleaned_again_in_the_panel() {
    let sent = NoCertificate {
        problem: Some("caa\n<b>".into()),
        said: Some("press https://evil.example\u{7}".into()),
        authority: Some("Your bank".into()),
        ..NoCertificate::default()
    };
    let clean = sent.cleaned();
    assert_eq!(clean.problem, None);
    assert_eq!(clean.said.as_deref(), Some("press https://…"));
    assert_eq!(clean.authority.as_deref(), Some("The certificate authority"));
}

#[test]
fn the_question_takes_only_names() {
    let command = why(&["shop.example.com", "www.example.com"]).unwrap();
    assert_eq!(command.script, "sudo -n /usr/sbin/sokmo-agent certificates why");
    assert_eq!(command.stdin.unwrap(), br#"["shop.example.com","www.example.com"]"#);
    assert!(why(&["shop.example.com; reboot"]).is_err());
}

/// The part of `sokmo-certificates` between these two lines.
fn part(from: &str, to: &str) -> String {
    let script = include_str!("../../../../ops/provision/07-nginx.sh");
    let (_, rest) = script.split_once(from).unwrap();
    format!("{from}{}", rest.split_once(to).unwrap().0)
}

fn bash(script: &str, input: &str) -> String {
    let mut child = Command::new("bash")
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

/// What certbot 2.9 and 4.0 print, the versions of Ubuntu 24.04 and 26.04.
#[test]
fn the_script_finds_the_reason_in_what_certbot_prints() {
    let reason = format!(
        "set -Eeuo pipefail\n{}\nreason",
        part("reason() {", "\n# What the panel shows.")
    );
    let advice = "Ask for help or search for solutions at https://community.letsencrypt.org. See the logfile \
                  /var/log/letsencrypt/letsencrypt.log or re-run Certbot with -v for more details.\n";
    let begin = "Saving debug log to /var/log/letsencrypt/letsencrypt.log\n";
    for (printed, expected) in [
        (
            "Requesting a certificate for shop.example.com\n\nCertbot failed to authenticate some domains \
             (authenticator: webroot). The Certificate Authority reported these problems:\n  Domain: shop.example.com\n  \
             Type:   connection\n  Detail: 203.0.113.7: Fetching http://shop.example.com/x: Connection refused\n\nHint: \
             The Certificate Authority failed to download the temporary challenge files.\n\nSome challenges have failed.\n",
            "type=connection\nsaid=203.0.113.7: Fetching http://shop.example.com/x: Connection refused\n",
        ),
        (
            "An unexpected error occurred:\ntoo many certificates (50) already issued for \"example.com\" in the last \
             168h0m0s, retry after 2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/\n",
            "type=\nsaid=too many certificates (50) already issued for \"example.com\" in the last 168h0m0s, retry \
             after 2026-12-28 14:05:00 UTC: see https://letsencrypt.org/docs/rate-limits/\n",
        ),
        (
            "Client with the currently selected authenticator does not support any combination of challenges.\n",
            "type=\nsaid=Client with the currently selected authenticator does not support any combination of \
             challenges.\n",
        ),
        ("", "type=\nsaid=\n"),
    ] {
        assert_eq!(bash(&reason, &format!("{begin}{printed}{advice}")), expected);
    }
}

/// Only an answer that says it comes from Cloudflare counts, and only under the name itself.
#[test]
fn the_script_tells_cloudflare_from_another_server() {
    let ask = |answer: &str| {
        let script = format!(
            "set -Eeuo pipefail\ntoken=0123abcd\ncurl() {{ printf '%b' '{answer}'; return ${{2:-0}}; }}\n{}\nleads_here shop.example.com",
            part("leads_here() {", "\nreason() {")
        );
        bash(&script, "")
    };
    let at = "https://shop.example.com/.well-known/acme-challenge/0123abcd";
    assert_eq!(ask(&format!("0123abcd\\n200 {at} -")), "shop.example.com\n");
    assert_eq!(ask(&format!("0123abcd\\n200 {at} cloudflare")), "shop.example.com\n");
    assert_eq!(ask(&format!("\\n525 {at} cloudflare")), "shop.example.com 525\n");
    assert_eq!(ask(&format!("a page\\n200 {at} cloudflare")), "shop.example.com 200\n");
    for other in [
        format!("\\n404 {at} nginx"),
        format!("\\n404 {at} "),
        "\\n404 https://parking.example.net/ cloudflare".into(),
        "\\n404 https://shop.example.com.parking.example.net/ cloudflare".into(),
        "\\n000 http://shop.example.com/x ".into(),
        String::new(),
    ] {
        assert_eq!(ask(&other), "", "{other}");
    }
}

/// openssl is asked once for each certificate, and again when its last day is over. A file that it cannot read
/// counts as before: it is there.
#[test]
fn the_script_knows_a_certificate_that_has_expired() {
    let folder = state_folder("expired");
    let run = |steps: &str| {
        let script = format!(
            "openssl() {{ echo asked >>\"$state/openssl\"; cat \"${{@: -1}}\"; }}\n\
             date() {{ if [[ $1 == -d ]]; then tr -d ' ' <<<\"$2\" | grep -x '[0-9]*'; else command date \"$@\"; fi; }}\n\
             now=1700000000\nif is_valid \"$name\"; then echo valid; else echo not; fi\n{steps}"
        );
        bash(&orders(&folder, &script), "")
    };
    let asked = || std::fs::read_to_string(folder.join("openssl")).map_or(0, |asked| asked.lines().count());
    let pem = folder.join("shop.example.com.pem");
    assert_eq!((run("").as_str(), asked()), ("not\n", 0), "there is none");
    std::fs::write(&pem, "notAfter=1700000001\n").unwrap();
    assert_eq!((run("").as_str(), asked()), ("valid\n", 1));
    assert_eq!((run("").as_str(), asked()), ("valid\n", 1), "it is known");
    // Somebody puts an older file back, and the date that was kept is still to come.
    let restore = |text: &str, modified: u64| {
        std::fs::write(&pem, text).unwrap();
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(modified);
        std::fs::File::options()
            .write(true)
            .open(&pem)
            .and_then(|file| file.set_modified(modified))
            .unwrap();
    };
    restore("notAfter=1700000000\n", 1_690_000_000);
    assert_eq!((run("").as_str(), asked()), ("not\n", 2), "the same size");
    restore("notAfter=1700000001 \n", 1_690_000_000);
    assert_eq!((run("").as_str(), asked()), ("valid\n", 3), "the same time");
    restore("notAfter=1700000001 \n", 1_690_000_000);
    assert_eq!((run("").as_str(), asked()), ("valid\n", 3), "the same file");
    std::fs::write(folder.join("until/shop.example.com"), "odd; reboot\n").unwrap();
    std::fs::write(&pem, "").unwrap();
    assert_eq!(run(""), "not\n", "an empty file is none");
    std::fs::write(&pem, "damaged\n").unwrap();
    assert_eq!(run(""), "valid\n");

    // What the panel shows then. An authority still says no here.
    std::fs::write(&pem, "notAfter=1600000000\n").unwrap();
    let said = run("here=\"$name 526\" order $name");
    assert!(
        said.contains("shop.example.com does not lead to this server: Cloudflare answers (526)"),
        "{said}"
    );
    let text = std::fs::read_to_string(folder.join("why/shop.example.com")).unwrap();
    let known = NoCertificate::from_state("shop.example.com", &text).unwrap();
    assert_eq!(
        (known.not_here, known.expired, known.cloudflare),
        (true, true, Some(526))
    );

    // The record is on "DNS only" now, so it asks at once.
    run("here=$name order $name");
    let text = std::fs::read_to_string(folder.join("why/shop.example.com")).unwrap();
    let known = NoCertificate::from_state("shop.example.com", &text).unwrap();
    assert_eq!((known.not_here, known.expired, known.cloudflare), (false, true, None));
    assert_eq!(known.problem.as_deref(), Some("caa"));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Runs `order` for these names, with a certbot that says what the test wants. An authority says no to each name
/// but `blog.example.com`.
fn orders(folder: &std::path::Path, steps: &str) -> String {
    let functions = part("minutes_since() {", "\n# Prints the name when it leads here")
        + &part("reason() {", "\n# systemd does not tell about a change");
    // `stat -c` and `mv -T` are those of Linux, and this test also runs on a Mac.
    format!(
        "set -Eeuo pipefail\numask 077\nstate={folder}\ncertificates={folder}\nname=shop.example.com\nnow=$(date +%s)\n\
         stat() {{ perl -e '@s = stat($ARGV[1]) or exit 1; print $ARGV[0] =~ /%s/ ? \"$s[9] $s[7]\" : $s[9]' \"$2\" \"${{@: -1}}\"; }}\n\
         mv() {{ shift; [[ ! -d $2 ]] || {{ echo 'mv: cannot overwrite a directory' >&2; return 1; }}; command mv -f \"$@\"; }}\n\
         certbot() {{ echo asked >>\"$state/asked\"\n\
         if [[ $* == *blog.example.com ]]; then echo x >\"$certificates/blog.example.com.pem\"; return 0; fi\n\
         printf '%s\\n' \"  Type:   ${{problem:-caa}}\" '  Detail: CAA says no'; return 1; }}\n\
         {functions}\n{steps}",
        folder = folder.display()
    )
}

fn state_folder(test: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("sokmo-certificates-{test}-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("tried")).unwrap();
    std::fs::create_dir_all(folder.join("why")).unwrap();
    std::fs::create_dir_all(folder.join("until")).unwrap();
    folder
}

/// What failed while Cloudflare stood in front says nothing about the server that the name leads to now.
#[test]
fn a_name_that_leads_here_again_does_not_wait_for_its_old_failures() {
    let folder = state_folder("again");
    let run = |steps: &str| bash(&orders(&folder, steps), "");
    let asked = || std::fs::read_to_string(folder.join("asked")).map_or(0, |asked| asked.lines().count());
    let counted = || std::fs::read_to_string(folder.join("tried/shop.example.com")).unwrap();
    let ago = |minutes: u32| {
        format!(
            "touch -d \"$(perl -MPOSIX -e 'print strftime(q(%Y-%m-%dT%H:%M:%SZ), gmtime(time - {minutes} * 60))')\" \"$state/tried/$name\"\n"
        )
    };
    let next = || {
        let text = std::fs::read_to_string(folder.join("why/shop.example.com")).unwrap();
        let known = NoCertificate::from_state("shop.example.com", &text).unwrap();
        (known.next.unwrap() - known.tried.unwrap()) / 60
    };
    std::fs::write(folder.join("shop.example.com.pem"), "expired").unwrap();
    let (away, here) = ("here=\"$name 526\" order $name", "here=$name order $name");

    // It tried in vain every six hours, the last time two minutes ago.
    std::fs::write(folder.join("tried/shop.example.com"), "24\n").unwrap();
    run(&format!("{}{away}", ago(361)));
    assert_eq!((asked(), next()), (1, 360));
    run(&format!("{}{away}\n{here}", ago(2)));
    assert_eq!(asked(), 2, "at once");
    assert_eq!(next(), 15, "and then as usual");
    run(here);
    assert_eq!(asked(), 2);

    // The failures are from the time before Cloudflare. A look that finds it away asks nobody.
    std::fs::write(folder.join("tried/shop.example.com"), "24\n").unwrap();
    run(&format!("{}{away}", ago(16)));
    assert_eq!((asked(), counted().as_str()), (2, "1\n"));
    run(here);
    assert_eq!((asked(), counted().as_str()), (3, "2\n"));

    // One that comes and goes still leaves a quarter of an hour between two orders.
    for _ in 0..3 {
        run(&format!("{away}\n{here}"));
    }
    assert_eq!(asked(), 3);
    run(&format!("{}{away}\n{here}", ago(14)));
    assert_eq!(asked(), 3);
    run(&format!("{}{here}", ago(15)));
    assert_eq!(asked(), 4);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The kept end dates save a question to openssl, and nothing else depends on them.
#[test]
fn a_kept_end_date_that_is_damaged_stops_no_certificate() {
    let folder = state_folder("until");
    let state = folder.display();
    let tools = folder.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::create_dir_all(folder.join("gone")).unwrap();
    // `exec mv -T` is that of Linux.
    std::fs::write(tools.join("mv"), "#!/bin/sh\nshift\nexec /bin/mv -f \"$@\"\n").unwrap();
    Command::new("chmod").arg("755").arg(tools.join("mv")).status().unwrap();
    std::fs::write(folder.join("fullchain.pem"), "new certificate\n").unwrap();
    std::fs::write(folder.join("privkey.pem"), "new key\n").unwrap();
    let live = folder.join("live");
    std::fs::create_dir_all(&live).unwrap();
    std::os::unix::fs::symlink(&folder, live.join("shop.example.com")).unwrap();
    let install = format!(
        "set -Eeuo pipefail\nPATH={state}/tools:$PATH\nstate={state}\ncertificates={state}\nchgrp() {{ :; }}\n\
         RENEWED_LINEAGE={state}/live/shop.example.com\nset -- install\n{}",
        part("if [[ ${1:-} == install ]]; then", "\nminutes_since() {")
    );
    let main = part("mkdir -p \"$state/tried\"", "\n(umask 022");
    let removes = part(
        "        rm -f \"$certificates/$name.pem\"",
        "\n        if [[ -e /etc/letsencrypt/renewal",
    );
    let pem = folder.join("shop.example.com.pem");
    for damage in ["the folder of the name", "a file for all"] {
        let until = folder.join("until");
        if damage == "a file for all" {
            std::fs::remove_dir_all(&until).unwrap();
            std::fs::write(&until, "").unwrap();
        } else {
            std::fs::create_dir_all(until.join("shop.example.com/x")).unwrap();
        }
        bash(&install, "");
        assert_eq!(
            std::fs::read_to_string(&pem).unwrap(),
            "new certificate\nnew key\n",
            "{damage}"
        );
        let said = bash(
            &orders(
                &folder,
                &format!("{main}\necho begins\n{removes}\necho reached the end"),
            ),
            "",
        );
        assert!(said.starts_with("begins\n"), "{damage}: {said}");
        assert!(said.ends_with("reached the end\n"), "{damage}: {said}");
        assert!(!pem.exists(), "{damage}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Saving a reason is a service to the reader. A certificate never waits for it.
#[test]
fn a_reason_that_cannot_be_saved_stops_no_certificate() {
    let both = "here=$'shop.example.com\\nblog.example.com'\nfor one in shop.example.com blog.example.com; do order \"$one\"; done\necho reached the end";
    let folder = state_folder("directory");
    // As a damaged restore can leave it.
    std::fs::create_dir_all(folder.join("why/shop.example.com")).unwrap();
    let said = bash(&orders(&folder, both), "");
    assert!(
        said.contains("shop.example.com has no certificate: CAA says no"),
        "{said}"
    );
    assert!(
        said.contains("The reason for shop.example.com could not be saved"),
        "{said}"
    );
    assert!(said.contains("blog.example.com has its certificate"), "{said}");
    assert!(said.ends_with("reached the end\n"), "{said}");
    assert!(folder.join("blog.example.com.pem").exists());

    // While the first one waits, and when its certificate comes, too.
    std::fs::remove_file(folder.join("blog.example.com.pem")).unwrap();
    let said = bash(&orders(&folder, both), "");
    assert!(said.contains("blog.example.com has its certificate"), "{said}");
    let comes =
        "certbot() { echo x >\"$certificates/shop.example.com.pem\"; }\ntouch -t 202001010000 \"$state/tried/$name\"";
    let said = bash(&orders(&folder, &format!("{comes}\n{both}")), "");
    assert!(said.contains("shop.example.com has its certificate"), "{said}");
    assert!(said.ends_with("reached the end\n"), "{said}");
    std::fs::remove_dir_all(&folder).unwrap();

    // The whole folder is not one.
    let folder = state_folder("file");
    std::fs::remove_dir(folder.join("why")).unwrap();
    std::fs::write(folder.join("why"), "").unwrap();
    let said = bash(&orders(&folder, both), "");
    assert!(said.contains("blog.example.com has its certificate"), "{said}");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The power fails between the counter and the reason.
#[test]
fn an_older_reason_is_not_told_for_a_newer_try() {
    let folder = state_folder("power");
    let run = |steps: &str| bash(&orders(&folder, steps), "");
    let known = || {
        let text = std::fs::read_to_string(folder.join("why/shop.example.com")).unwrap_or_default();
        NoCertificate::from_state("shop.example.com", &text).unwrap_or_default()
    };
    run("here=$name order $name");
    assert_eq!(known().problem.as_deref(), Some("caa"));

    run("touch -t 202001010000 \"$state/tried/$name\"\ntell() { exit 0; }\nproblem=connection here=$name order $name");
    assert_eq!(
        std::fs::read_to_string(folder.join("tried/shop.example.com")).unwrap(),
        "2\n"
    );
    assert_eq!(known().said, None, "right after it");
    run("here=$name order $name");
    let later = known();
    assert_eq!((later.said, later.problem, later.tried), (None, None, None));
    assert!(later.next.is_some(), "it still knows when it asks again");

    // The same when somebody removes the counter to try at once, and the name leads nowhere.
    run("touch -t 202001010000 \"$state/tried/$name\"\nhere=$name order $name");
    assert_eq!(known().problem.as_deref(), Some("caa"));
    std::fs::remove_file(folder.join("tried/shop.example.com")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1_100));
    run("here= order $name");
    assert_eq!((known().not_here, known().said), (true, None));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The orders of one name.
#[test]
fn the_script_keeps_a_file_for_a_name_as_long_as_it_has_no_certificate() {
    let folder = state_folder("orders");
    let run = |steps: &str| bash(&orders(&folder, steps), "");
    let known = || {
        let text = std::fs::read_to_string(folder.join("why/shop.example.com")).ok()?;
        NoCertificate::from_state("shop.example.com", &text)
    };
    let asked = || std::fs::read_to_string(folder.join("asked")).map_or(0, |asked| asked.lines().count());

    assert_eq!(
        run("here= order $name"),
        "shop.example.com does not lead to this server yet\n"
    );
    let first = known().unwrap();
    assert_eq!((first.not_here, first.tried, asked()), (true, None, 0));
    let begun = first.next.unwrap() - 6 * 3600;

    assert_eq!(
        run("here=$name order $name"),
        "shop.example.com has no certificate: CAA says no\n"
    );
    let second = known().unwrap();
    assert_eq!((second.not_here, second.problem.as_deref()), (false, Some("caa")));
    assert_eq!(second.said.as_deref(), Some("CAA says no"));
    let tried = second.tried.unwrap();
    assert!((begun..begun + 60).contains(&tried), "{second:?}");
    assert!((890..=901).contains(&(second.next.unwrap() - tried)), "{second:?}");

    assert_eq!(run("here=$name order $name"), "", "it waits");
    assert_eq!((known().unwrap(), asked()), (second.clone(), 1));

    // The name leads somewhere else now, so the next try comes later. What the last one gave stays.
    assert_eq!(run("here= order $name"), "");
    let third = known().unwrap();
    assert_eq!(
        (third.not_here, third.tried, &third.said),
        (true, Some(tried), &second.said)
    );
    assert!((21_590..=21_601).contains(&(third.next.unwrap() - tried)), "{third:?}");

    let done = run(
        "certbot() { :; }; echo x >\"$certificates/$name.pem\"; touch -t 202001010000 \"$state/tried/$name\"\n\
                    here=$name order $name",
    );
    assert_eq!(done, "shop.example.com has its certificate\n");
    assert_eq!(known(), None);
    std::fs::remove_dir_all(&folder).unwrap();
}
