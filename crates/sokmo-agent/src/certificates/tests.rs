use std::cell::RefCell;
use std::collections::HashMap;

use sokmo_engine::certificate::Obstacle;

use super::*;
use crate::kept_answers::keep;

#[derive(Default)]
struct Server {
    nginx: bool,
    files: HashMap<String, String>,
    journal: String,
    calls: RefCell<Vec<String>>,
}

impl Host for Server {
    fn config(&self, path: &str) -> Result<Option<String>> {
        assert_eq!(path, "/var/lib/sokmo/web_server.json");
        Ok(self.nginx.then(|| "\"nginx\"".to_owned()))
    }

    fn config_start(&self, path: &str, most: u64) -> Result<Option<String>> {
        assert_eq!(most, 4 * 1024 + 1);
        ensure!(!path.contains("unsafe"), "Unsafe file {path}");
        Ok(self.files.get(path).cloned())
    }

    fn check_directory(&self, _: &str) -> Result<()> {
        Ok(())
    }

    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
        Ok(self.journal.clone())
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn entry(at: i64, message: &serde_json::Value) -> String {
    serde_json::json!({ "__REALTIME_TIMESTAMP": (at * 1_000_000).to_string(), "MESSAGE": message.to_string() })
        .to_string()
}

const LETS_ENCRYPT: &str = "acme-v02.api.letsencrypt.org-directory";
const ZERO_SSL: &str = "acme.zerossl.com-v2-dv90";

fn failed(at: i64, name: &str, issuer: &str, error: &str) -> String {
    entry(
        at,
        &serde_json::json!({
            "level": "error", "ts": at, "logger": "tls.obtain", "msg": "could not get certificate from issuer",
            "identifier": name, "issuer": issuer, "error": error,
        }),
    )
}

fn waits(at: i64, name: &str, seconds: u32) -> String {
    entry(
        at,
        &serde_json::json!({
            "level": "error", "ts": at, "logger": "tls.obtain", "msg": "will retry",
            "error": format!("[{name}] Obtain: [{name}] solving challenges"), "attempt": 3, "retrying_in": seconds,
        }),
    )
}

/// The newest first, as journalctl gives them with a pattern.
fn caddy(mut lines: Vec<String>) -> Server {
    lines.reverse();
    Server {
        journal: lines.join("\n"),
        ..Server::default()
    }
}

const CAA: &str = "HTTP 403 urn:ietf:params:acme:error:caa - While processing CAA for shop.example.com: CAA record \
                   for example.com prevents issuance, url: https://acme-v02.api.letsencrypt.org/acme/authz/1/2";

#[test]
fn nginx_answers_from_the_files_of_the_names_and_nothing_else() {
    let file = |name: &str| format!("/var/lib/sokmo-certificates/why/{name}");
    let server = Server {
        nginx: true,
        files: HashMap::from([
            (
                file("shop.example.com"),
                "here=yes\nnext=1700000900\ntried=1700000000\nby=https://acme-v02.api.letsencrypt.org/directory\n\
                 type=caa\nsaid=CAA record for example.com prevents issuance\n"
                    .to_owned(),
            ),
            (file("new.example.com"), "here=no\nnext=1700021600\n".to_owned()),
            (
                file("old.example.com"),
                "here=no\ncloudflare=526\nexpired=yes\nnext=1700021600\n".to_owned(),
            ),
            (file("odd.example.com"), "\u{fffd}\0".to_owned()),
        ]),
        ..Server::default()
    };
    let asked = names(&[
        "shop.example.com",
        "new.example.com",
        "old.example.com",
        "odd.example.com",
        "unsafe.example.com",
        "none.example.com",
    ]);
    let known = why(&server, &asked).unwrap();
    assert_eq!(known.len(), 3, "{known:?}");
    keep("certificates-why", &known);
    assert_eq!(
        (known[0].tried, known[0].next),
        (Some(1_700_000_000), Some(1_700_000_900))
    );
    assert_eq!(
        known[0].obstacle(|_| true, |_| false),
        Obstacle::Caa {
            at: Some("example.com".into())
        }
    );
    assert_eq!(known[1].obstacle(|_| true, |_| false), Obstacle::NotHere);
    assert_eq!(
        known[2].obstacle(|_| true, |_| false),
        Obstacle::Cloudflare { status: Some(526) }
    );
    assert!(known[2].expired);
    assert!(server.calls.borrow().is_empty(), "no program and no log");
}

#[test]
fn a_question_can_only_have_names() {
    let server = Server::default();
    for name in [
        "../../etc/shadow",
        "shop.example.com/..",
        "a b.example.com",
        "shop.example.com|x",
        "",
        "localhost",
    ] {
        assert!(why(&server, &names(&[name])).is_err(), "{name}");
    }
    assert!(why(&server, &vec!["shop.example.com".to_owned(); MOST_NAMES + 1]).is_err());
    assert!(execute(&server, &["why"], b"{}").is_err());
    assert!(execute(&server, &["why", "shop.example.com"], b"[]").is_err());
    assert!(execute(&server, &[], b"[]").is_err());
    assert!(server.calls.borrow().is_empty(), "nothing ran");
}

#[test]
fn caddy_answers_from_the_newest_try_in_its_log() {
    let server = caddy(vec![
        failed(
            1_000,
            "shop.example.com",
            LETS_ENCRYPT,
            "HTTP 400 urn:ietf:params:acme:error:dns - old",
        ),
        waits(1_001, "shop.example.com", 60),
        failed(1_100, "shop.example.com", LETS_ENCRYPT, CAA),
        failed(
            1_101,
            "shop.example.com",
            ZERO_SSL,
            "HTTP 400 urn:ietf:params:acme:error:malformed - other",
        ),
        waits(1_101, "shop.example.com", 600),
        failed(
            1_102,
            "myshop.example.com",
            LETS_ENCRYPT,
            "HTTP 400 urn:ietf:params:acme:error:dns - another site",
        ),
    ]);
    let known = why(&server, &names(&["shop.example.com", "blog.example.com"])).unwrap();
    keep("certificates-why.caddy", &known);
    assert_eq!(
        known,
        [NoCertificate {
            name: "shop.example.com".into(),
            tried: Some(1_100),
            next: Some(1_701),
            problem: Some("caa".into()),
            said: Some(
                "While processing CAA for shop.example.com: CAA record for example.com prevents issuance".into()
            ),
            ..NoCertificate::default()
        }]
    );
    assert_eq!(
        server.calls.borrow()[0],
        "/usr/bin/timeout 5 /usr/bin/journalctl --no-pager --quiet -o json --output-fields=MESSAGE -n 1000 \
         --since=-12h --grep=\"(could not get certificate from issuer|will retry|final attempt; giving up|certificate \
         obtained successfully)\".*(shop\\.example\\.com|blog\\.example\\.com) --case-sensitive=yes \
         _SYSTEMD_UNIT=caddy.service"
    );
}

/// Caddy stops after 30 days.
#[test]
fn a_caddy_that_gave_up_is_not_said_to_try_again() {
    let stopped = |at| {
        let error = "[shop.example.com] Obtain: [shop.example.com] solving challenges";
        let line = serde_json::json!({ "logger": "tls.obtain", "msg": "final attempt; giving up", "error": error });
        entry(at, &line)
    };
    let first = [failed(1_000, "shop.example.com", LETS_ENCRYPT, CAA), stopped(1_001)];
    let known = why(&caddy(first.to_vec()), &names(&["shop.example.com"])).unwrap();
    assert_eq!((known[0].gave_up, known[0].next), (true, None));
    assert_eq!(serde_json::to_value(&known).unwrap()[0]["gave_up"], true);

    // Somebody started Caddy again.
    let again = [
        failed(1_100, "shop.example.com", LETS_ENCRYPT, CAA),
        waits(1_101, "shop.example.com", 60),
    ];
    let known = why(&caddy([first, again].concat()), &names(&["shop.example.com"])).unwrap();
    assert_eq!((known[0].gave_up, known[0].next), (false, Some(1_161)));
    assert_eq!(serde_json::to_value(&known).unwrap()[0].get("gave_up"), None);
}

#[test]
fn another_authority_is_not_called_lets_encrypt() {
    let server = caddy(vec![
        failed(1_000, "shop.example.com", LETS_ENCRYPT, CAA),
        waits(1_001, "shop.example.com", 60),
        failed(
            1_100,
            "shop.example.com",
            ZERO_SSL,
            "HTTP 400 urn:ietf:params:acme:error:malformed - other",
        ),
        waits(1_101, "shop.example.com", 120),
    ]);
    let known = why(&server, &names(&["shop.example.com"])).unwrap();
    assert_eq!(known[0].said.as_deref(), Some("other"), "the older try is over");
    assert_eq!(known[0].authority.as_deref(), Some("The certificate authority"));
}

#[test]
fn after_a_certificate_the_older_failures_say_nothing() {
    let done = serde_json::json!({
        "logger": "tls.obtain", "msg": "certificate obtained successfully", "identifier": "shop.example.com",
    });
    let server = caddy(vec![
        failed(1_000, "shop.example.com", LETS_ENCRYPT, CAA),
        waits(1_001, "shop.example.com", 60),
        entry(1_100, &done),
    ]);
    assert_eq!(why(&server, &names(&["shop.example.com"])).unwrap(), []);
}

#[test]
fn hostile_lines_are_not_believed_and_hostile_text_is_harmless() {
    let access = serde_json::json!({
        "logger": "http.log.access.shop", "msg": "could not get certificate from issuer",
        "identifier": "shop.example.com", "issuer": LETS_ENCRYPT, "error": "planted",
    });
    let endless = serde_json::json!({
        "logger": "tls.obtain", "msg": "will retry", "error": "[shop.example.com] Obtain: x", "retrying_in": 1e300,
    });
    let text = format!(
        "HTTP 403 urn:ietf:params:acme:error:unauthorized - got \"\u{1b}[31mred\u{202e}\r\nsaid=x \
         https://evil.example/press?me=1\" {}",
        "long ".repeat(2_000)
    );
    let server = caddy(vec![
        "not json".to_owned(),
        r#"{"__REALTIME_TIMESTAMP":"1","MESSAGE":null}"#.to_owned(),
        failed(1_000, "shop.example.com", LETS_ENCRYPT, &text),
        entry(1_001, &endless),
        entry(1_002, &access),
        entry(1_003, &serde_json::json!("just words")),
    ]);
    let known = why(&server, &names(&["shop.example.com"])).unwrap();
    let said = known[0].said.as_deref().unwrap();
    assert!(said.starts_with("got \"red? said=x https://…\" long long"), "{said}");
    assert!(said.len() <= 600 && said.ends_with('…'), "{said}");
    assert!(!said.contains("evil") && !said.chars().any(char::is_control), "{said}");
    assert_eq!(known[0].next, Some(1_001 + 86_400));
}
