//! An app whose database connection ends at the worst moment: PostgreSQL has saved the write, and the
//! answer never arrives. Its writes are really committed, so it has a database of its own.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use laravel::Application;
use laravel::config::database::Source;
use laravel::testing::prelude::*;
use url::Url;

/// Stands between the app and PostgreSQL.
#[derive(Clone)]
pub struct Proxy(Arc<State>);

struct State {
    /// The server's `host:port`.
    server: String,
    /// What the next statement to cut at starts with and contains.
    next: Mutex<Option<(&'static str, &'static str)>>,
}

impl Proxy {
    /// Ends the connection right after the commit of the next statement that starts with `start` and
    /// contains `part`: its own commit, or that of the transaction it runs in.
    pub fn lose_answer_of(&self, start: &'static str, part: &'static str) {
        *self.0.next.lock().unwrap() = Some((start, part));
    }

    /// The statement came by, so the connection really ended.
    pub fn assert_lost(&self) {
        assert_eq!(*self.0.next.lock().unwrap(), None, "no such statement was sent");
    }

    fn start(server: String) -> (Self, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let proxy = Self(Arc::new(State {
            server,
            next: Mutex::default(),
        }));
        let state = Arc::clone(&proxy.0);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let server = TcpStream::connect(&state.server).unwrap();
                // Messages go on one by one. Without this Linux holds each one back for up to 40 ms.
                client.set_nodelay(true).unwrap();
                server.set_nodelay(true).unwrap();
                let lose = Arc::new(AtomicBool::new(false));
                let to_server = (client.try_clone().unwrap(), server.try_clone().unwrap());
                let (state, armed) = (Arc::clone(&state), Arc::clone(&lose));
                std::thread::spawn(move || forward_queries(to_server, &state, &armed));
                std::thread::spawn(move || forward_answers((server, client), &lose));
            }
        });
        (proxy, port)
    }

    fn takes(state: &State, sql: &str) -> bool {
        let mut next = state.next.lock().unwrap();
        let taken = next.is_some_and(|(start, part)| sql.starts_with(start) && sql.contains(part));
        if taken {
            *next = None;
        }
        taken
    }
}

/// One message of the PostgreSQL protocol: its type, its length and its body.
fn message(from: &mut TcpStream, has_type: bool) -> Option<Vec<u8>> {
    let head = if has_type { 5 } else { 4 };
    let mut message = vec![0; head];
    from.read_exact(&mut message).ok()?;
    let length = u32::from_be_bytes(message[head - 4..].try_into().unwrap()) as usize;
    message.resize(head - 4 + length, 0);
    from.read_exact(&mut message[head..]).ok()?;
    Some(message)
}

fn text(bytes: &[u8]) -> (String, &[u8]) {
    let end = bytes.iter().position(|byte| *byte == 0).unwrap();
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), &bytes[end + 1..])
}

fn forward_queries((mut client, mut server): (TcpStream, TcpStream), state: &State, lose: &AtomicBool) {
    let mut statements = HashMap::new();
    let mut has_type = false;
    while let Some(message) = message(&mut client, has_type) {
        if has_type {
            match message[0] {
                b'P' => {
                    let (name, rest) = text(&message[5..]);
                    statements.insert(name, text(rest).0);
                }
                // Only now does it run: preparing it has an answer of its own.
                b'B' => {
                    let (_, rest) = text(&message[5..]);
                    if statements
                        .get(&text(rest).0)
                        .is_some_and(|sql| Proxy::takes(state, sql))
                    {
                        lose.store(true, Ordering::SeqCst);
                    }
                }
                _ => {}
            }
        }
        has_type = true;
        if server.write_all(&message).is_err() {
            break;
        }
    }
    let _ = server.shutdown(Shutdown::Both);
}

fn forward_answers((mut server, mut client): (TcpStream, TcpStream), lose: &AtomicBool) {
    while let Some(message) = message(&mut server, true) {
        // "Ready for the next query", outside a transaction: what ran before is committed.
        if message[0] == b'Z' && message[5] == b'I' && lose.load(Ordering::SeqCst) {
            break;
        }
        if client.write_all(&message).is_err() {
            break;
        }
    }
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
}

/// Every test has its own proxy and its own team in the one database.
pub fn app_that_loses_answers() -> Application {
    losing_answers(&[])
}

/// The same, and no job can be queued.
pub fn app_without_a_queue() -> Application {
    losing_answers(&[("QUEUE_CONNECTION", "database"), ("DB_QUEUE_CONNECTION", "missing")])
}

fn losing_answers(more: &[(&str, &str)]) -> Application {
    let usual = app::testing::configure().create();
    let database = &usual.config().database;
    let Source::Url(url) = &database.connections[&database.default].source else {
        panic!("the test database has no URL");
    };
    let mut url = Url::parse(url).unwrap();
    let server = format!(
        "{}:{}",
        url.host_str().unwrap_or("127.0.0.1"),
        url.port().unwrap_or(5432)
    );
    let (proxy, port) = Proxy::start(server);
    let name = format!("{}_lost", url.path());
    url.set_path(&name);
    url.set_host(Some("127.0.0.1")).unwrap();
    url.set_port(Some(port)).unwrap();
    url.set_query(Some("sslmode=disable"));

    let app = app::testing::configure_without_transaction()
        .with_envs([
            ("DATABASE_URL", url.as_str()),
            ("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true"),
            // Where a panel has its locks.
            ("CACHE_STORE", "database"),
        ])
        .with_envs(more.iter().copied())
        .create();
    app.swap(proxy);
    app
}

/// Builds the database once for all tests of the file.
pub async fn ready(app: &Application) -> Inject<Proxy> {
    static BUILT: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
    BUILT
        .get_or_init(async || {
            app.command("migrate:fresh --force").await.assert_successful();
        })
        .await;
    app.resolve::<Proxy>().await
}
