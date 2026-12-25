use std::io::Write as _;

use super::*;

const NOW: u64 = 1_798_190_460;

fn line(site: u64, at: u64, check: &str, path: &str, address: &str) -> String {
    format!(r#"{{"at":{at}.250,"site":"{site}","check":"{check}","path":"{path}","address":"{address}"}}"#)
}

fn requests(text: &[u8]) -> Vec<Request> {
    let lines = text.split(|b| *b == b'\n');
    lines
        .filter_map(|line| request(line, WebServer::Nginx, &HashMap::new()))
        .collect()
}

#[test]
fn a_line_of_a_stranger_neither_breaks_the_count_nor_reaches_the_panel_raw() {
    let mut text = Vec::new();
    text.extend(b"\n\xff\xfe\x00 no line at all\n{\"at\":1}\n");
    // Nginx writes what is no UTF-8 as it is, and a control character as \u00XX.
    text.extend(br#"{"at":1798190400.1,"site":"7","check":"wordpress","path":"/wp-admin/"#);
    text.extend(b"\xff\xc3(");
    text.extend(b"\",\"address\":\"203.0.113.9\"}\n");
    text.extend(line(7, NOW, "secret_files", "/.env\\u000a{\\u001b[31m", "2001:db8:1:2:3::4").as_bytes());
    text.push(b'\n');
    text.extend(
        line(
            7,
            NOW,
            "secret_files",
            &format!("/.git/{}", "a ".repeat(200)),
            "203.0.113.9",
        )
        .as_bytes(),
    );
    text.push(b'\n');
    text.extend(
        line(
            7,
            NOW,
            "site",
            "/reset/8f14e45fceea167a5a36dedd4bea2543?email=a",
            "203.0.113.9",
        )
        .as_bytes(),
    );
    // The last one was cut off.
    text.extend(b"\n{\"at\":1798190400.1,\"site\":\"7\",\"check\":\"word");

    let requests = requests(&text);
    let paths: Vec<_> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths.len(), 4, "{paths:?}");
    assert_eq!(paths[1], "/.env{[31m");
    assert_eq!(paths[3], "/reset/…");
    for path in paths {
        assert!(
            path.chars().count() <= 120 && !path.chars().any(char::is_control),
            "{path:?}"
        );
        assert!(!path.contains('?'));
    }
}

#[test]
fn rows_join_what_one_visitor_did_and_the_hours_keep_the_sum() {
    let mut kept = Kept::default();
    let minute = NOW / 300 * 300;
    let mut text = String::new();
    for (at, address) in [
        (minute, "2001:db8:1:2::a"),
        (minute + 1, "2001:db8:1:2::b"),
        (minute + 60, "2001:db8:1:2:ffff::c"),
        (minute + 61, "2001:db8:1:3::a"),
    ] {
        text.push_str(&line(7, at, "wordpress", "/wp-login.php", address));
        text.push('\n');
    }
    kept.add(requests(text.as_bytes()), minute + 120);
    assert_eq!(kept.rows.len(), 2);
    let row = &kept.rows[0];
    assert_eq!((row.count, row.most, row.at), (3, 2, minute));
    assert_eq!(row.address.to_string(), "2001:db8:1:2::/64");
    // The next count adds to the same rows.
    kept.add(requests(text.as_bytes()), minute + 180);
    assert_eq!((kept.rows.len(), kept.rows[0].count), (2, 6));
    let hour = &kept.hours[&(minute / HOUR * HOUR)];
    assert_eq!(hour.refused[&Check::Wordpress], 8);
    assert_eq!(hour.visitors[&Check::Wordpress], 2);
    assert_eq!(kept.cut, None);
}

#[test]
fn a_flood_keeps_a_thousand_rows_and_who_comes_most() {
    let mut kept = Kept::default();
    let mut text = String::new();
    for _ in 0..50 {
        text.push_str(&line(7, NOW, "sign_in", "/login", "198.51.100.7"));
        text.push('\n');
    }
    for n in 0..5_000 {
        text.push_str(&line(
            7,
            NOW,
            "secret_files",
            "/.env",
            &format!("10.0.{}.{}", n / 250, n % 250),
        ));
        text.push('\n');
    }
    kept.add(requests(text.as_bytes()), NOW);
    assert_eq!(kept.rows.len(), MOST_ROWS);
    assert_eq!(kept.cut, Some(NOW));
    assert!(
        kept.rows
            .iter()
            .any(|row| row.check == Check::SignIn && row.count == 50)
    );
    let hour = kept.hours.values().next().unwrap();
    assert_eq!(hour.refused[&Check::SecretFiles], 5_000);
    assert_eq!(hour.visitors[&Check::SecretFiles], 5_000);
}

#[test]
fn everything_goes_after_two_weeks() {
    let mut kept = Kept::default();
    kept.add(requests(line(7, NOW, "site", "/", "198.51.100.7").as_bytes()), NOW);
    kept.cut = Some(NOW);
    let before = kept.clone();
    kept.forget_old(NOW + SEEN_DAYS * DAY - HOUR);
    assert_eq!(kept, before);
    kept.forget_old(NOW + SEEN_DAYS * DAY + HOUR);
    assert_eq!(kept, Kept::default());
}

#[test]
fn a_line_with_another_time_counts_as_now() {
    let mut kept = Kept::default();
    let text = [0, NOW + 9 * DAY]
        .map(|at| line(7, at, "site", "/", "198.51.100.7"))
        .join("\n");
    kept.add(requests(text.as_bytes()), NOW);
    assert_eq!(kept.hours.keys().copied().collect::<Vec<_>>(), [NOW / HOUR * HOUR]);
}

#[test]
fn caddys_lines_find_their_site_by_name() {
    let names = HashMap::from([("app1.example.com".to_owned(), 1)]);
    let line = |host: &str, uri: &str| {
        format!(
            r#"{{"level":"info","ts":1798190400.5,"logger":"http.log.access.log0","request":{{"remote_ip":"10.0.0.1","client_ip":"203.0.113.9","proto":"HTTP/2.0","method":"GET","host":"{host}","uri":"{uri}"}},"status":404}}"#
        )
    };
    let read = |host: &str, uri: &str| request(line(host, uri).as_bytes(), WebServer::Caddy, &names);
    let found = read("App1.example.com:443", "/wp-login.php").unwrap();
    assert_eq!(
        (found.site, found.at, found.check),
        (1, 1_798_190_400, Check::Wordpress)
    );
    assert_eq!(found.address.to_string(), "203.0.113.9");
    assert!(read("other.example.com", "/wp-login.php").is_none());
    assert!(read("app1.example.com", "/invoices").is_none());
}

fn begin(path: &Path, append: bool) -> File {
    let mut options = OpenOptions::new();
    options.create(true).truncate(!append);
    if append {
        options.append(true)
    } else {
        options.write(true)
    }
    .open(path)
    .unwrap()
}

#[test]
fn nginxs_file_is_empty_after_the_count_and_a_link_is_never_followed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("requests.log");
    assert!(nginx_lines(&log)?.text.is_empty());
    let mut nginx = begin(&log, true);
    nginx.write_all(b"one\n")?;
    let lines = nginx_lines(&log)?;
    assert_eq!(lines.text, b"one\n");
    // Until the numbers are saved nothing is gone.
    assert_eq!(nginx_lines(&log)?.text, b"one\n");
    lines.forget()?;
    assert_eq!(fs::read(&log)?, b"");
    // It goes on at the new end, without a hole.
    nginx.write_all(b"two\n")?;
    assert_eq!(fs::read(&log)?, b"two\n");

    // One that comes between the count and the emptying is there the next time.
    let lines = nginx_lines(&log)?;
    nginx.write_all(b"three\nfo")?;
    lines.forget()?;
    let lines = nginx_lines(&log)?;
    assert_eq!((lines.text.as_slice(), lines.cut), (&b"three\n"[..], false));
    nginx.write_all(b"ur\n")?;
    lines.forget()?;
    let lines = nginx_lines(&log)?;
    assert_eq!(lines.text, b"four\n");
    lines.forget()?;
    assert_eq!(fs::metadata(&log)?.len(), 0);

    // The memory was full, and the last line is only half there.
    nginx.write_all(&[b'x'; 100])?;
    nginx.set_len(MOST_READ - 4096)?;
    let lines = nginx_lines(&log)?;
    assert!(lines.cut);
    lines.forget()?;
    assert_eq!(fs::metadata(&log)?.len(), 0, "there is room again");

    fs::remove_file(&log)?;
    let secret = dir.path().join("secret");
    fs::write(&secret, "keep\n")?;
    std::os::unix::fs::symlink(&secret, &log)?;
    let lines = nginx_lines(&log)?;
    assert!(lines.text.is_empty());
    lines.forget()?;
    assert_eq!(fs::read(&secret)?, b"keep\n");
    fs::remove_file(&log)?;
    std::os::unix::fs::symlink("/dev/null", &log)?;
    assert!(nginx_lines(&log)?.text.is_empty());
    Ok(())
}

/// Caddy opens an old file at its end, and a new one without that.
#[test]
fn caddy_keeps_its_place_and_no_line_stays_after_the_count() -> Result<()> {
    for append in [true, false] {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("sokmo-refused.log");
        let count = |held: Vec<File>| -> Result<(String, bool)> {
            let lines = caddy_lines(&log, held)?;
            lines.forget()?;
            Ok((String::from_utf8(lines.text)?, lines.cut))
        };
        let zeros = |path: &Path| fs::read(path).unwrap().iter().all(|b| *b == 0);
        assert_eq!(count(vec![])?, (String::new(), false));
        let mut caddy = begin(&log, append);
        caddy.write_all(b"one\ntw")?;
        assert_eq!(count(vec![])?, ("one\n".into(), false));
        caddy.write_all(b"o\n")?;
        assert_eq!(count(vec![])?, ("two\n".into(), false));
        assert_eq!(
            (fs::metadata(&log)?.len(), zeros(&log)),
            (8, true),
            "no address stays on the disk"
        );
        assert_eq!(count(vec![])?, (String::new(), false));

        // It begins a new file, and the rest of the full one counts too. Then that one goes.
        caddy.write_all(b"three\n")?;
        let full = dir.path().join("sokmo-refused-2026-12-24T22-05-09.087-size.log");
        fs::rename(&log, &full)?;
        let other = dir.path().join("sokmo-refused.txt");
        fs::write(&other, "not a log")?;
        let mut caddy = begin(&log, false);
        caddy.write_all(b"four\n")?;
        assert_eq!(count(vec![])?, ("four\nthree\n".into(), false));
        assert!(!full.exists() && other.exists());
        // All of a full one is new: another can have come and gone in between.
        fs::write(&full, "five\n")?;
        assert_eq!(count(vec![])?, ("five\n".into(), true));

        // Somebody deletes the file. Caddy goes on, and a check of its files makes an empty one with that name.
        let open = || OpenOptions::new().read(true).write(true).open(&log);
        let gone = open()?;
        fs::remove_file(&log)?;
        fs::write(&log, "")?;
        caddy.write_all(b"six\n")?;
        assert_eq!(count(vec![gone])?, ("six\n".into(), false));
        // The same file twice counts once.
        fs::write(&log, "seven\n")?;
        assert_eq!(count(vec![open()?])?, ("seven\n".into(), false));
    }
    Ok(())
}

#[test]
fn a_file_that_caddy_holds_without_a_name_is_found_in_its_process() -> Result<()> {
    struct Server(PathBuf);
    impl Host for Server {
        fn run(&self, _: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            assert_eq!(args.last(), Some(&"caddy"));
            Ok("412\n".into())
        }
        fn proc(&self) -> PathBuf {
            self.0.clone()
        }
    }
    let dir = tempfile::tempdir()?;
    let host = Server(dir.path().join("proc"));
    let log = dir.path().join("sokmo-refused.log");
    let path = log.to_str().unwrap();
    assert!(held(&host, path)?.is_empty(), "Caddy does not run");
    let fds = host.0.join("412/fd");
    fs::create_dir_all(&fds)?;
    // The kernel gives a link this name.
    let gone = dir.path().join("sokmo-refused.log (deleted)");
    fs::write(&gone, "one\n")?;
    fs::write(&log, "")?;
    for (number, to) in [(3, &log), (4, &gone), (5, &dir.path().join("closed"))] {
        std::os::unix::fs::symlink(to, fds.join(number.to_string()))?;
    }
    let files = held(&host, path)?;
    assert_eq!(files.len(), 1);
    assert_eq!(caddy_lines(&log, files)?.text, b"one\n");
    Ok(())
}
