//! What a restore beside the live database can rely on, asked of each version before the switch is built
//! (#1004). A backup is loaded with the account and the filter of the weekly test. But here the copy stays,
//! and its account is locked: it is the owner of every view, routine, trigger and event in the copy.

use super::*;

mod equal;
mod escape;
mod events;
mod keep;
mod names;
mod rights;
mod speed;

/// Stands for the login of the app.
const APP: &str = "sokmo_test_app";
/// The mark of an account whose copy stays.
const KEPT: &str = "sokmo:kept";

struct Beside(Fixture);

impl Beside {
    /// The source of the other tests and `more`.
    fn new(more: &str) -> Self {
        let beside = Self(Fixture::new());
        beside.remove();
        let identity = if beside.mariadb() {
            "VIA unix_socket AS 'root'"
        } else {
            "WITH auth_socket AS 'root'"
        };
        beside.sql(&format!(
            "CREATE USER '{APP}'@'localhost' IDENTIFIED {identity};
             GRANT ALL ON {} TO '{APP}'@'localhost';
             USE {SHOP};
             {more}",
            all_tables(SHOP)
        ));
        beside
    }

    fn remove(&self) {
        self.remove_copy();
        self.sql(&format!("DROP USER IF EXISTS '{APP}'@'localhost';"));
    }

    fn remove_copy(&self) {
        let (copy, account) = (temporary(ID), account(ID));
        self.sql(&format!(
            "DROP DATABASE IF EXISTS `{copy}`; DROP USER IF EXISTS '{account}'@'localhost';"
        ));
    }

    fn mariadb(&self) -> bool {
        self.0.site.kind == DatabaseKind::Mariadb
    }

    /// As root, and with the words of the program when it fails.
    fn sql(&self, sql: &str) -> String {
        run(self.client("root", "mysql"), sql).unwrap_or_else(|error| panic!("{error}"))
    }

    /// A backup as text, one character for each byte.
    fn back_up(&self) -> String {
        text(&self.0.back_up())
    }

    /// Loads a backup into a copy that stays. With `events` they are loaded too, or else left out.
    fn load(&self, dump: &str, events: bool) -> Result<(), String> {
        self.load_with(dump, events, &[])
    }

    fn load_with(&self, dump: &str, events: bool, options: &[&str]) -> Result<(), String> {
        self.remove_copy();
        let mysql = self.0.mysql();
        mysql.make_copy().unwrap();
        if events {
            let copy = all_tables(&temporary(ID));
            self.sql(&format!("GRANT EVENT ON {copy} TO '{}'@'localhost';", account(ID)));
        }
        let mut client = mysql.client(&temporary(ID)).unwrap();
        let mut child = client
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut script = if events {
            Script::keep(stdin)
        } else {
            Script::try_out(stdin)
        };
        // A client that meets a mistake ends before it has read everything.
        let _ = script.write_all(&bytes(dump)).and_then(|()| script.finish());
        drop(script);
        answer(child.wait_with_output().unwrap()).map(|_| ())
    }

    /// What the restore does when the copy is complete: nobody comes in as its account any more, and the
    /// next job does not take it for a leftover.
    fn lock(&self) {
        let account = account(ID);
        let mark = if self.mariadb() {
            format!("IDENTIFIED VIA unix_socket AS '{KEPT}' ACCOUNT LOCK")
        } else {
            format!("ACCOUNT LOCK COMMENT '{KEPT}'")
        };
        self.sql(&format!("ALTER USER '{account}'@'localhost' {mark};"));
        self.disconnect(&account);
        self.sql(&format!(
            "GRANT ALL ON {} TO '{APP}'@'localhost';",
            all_tables(&temporary(ID))
        ));
    }

    fn load_and_lock(&self, dump: &str) {
        self.load(dump, false).unwrap();
        self.lock();
    }

    fn disconnect(&self, account: &str) {
        let open = format!("SELECT id FROM information_schema.processlist WHERE user = '{account}';");
        sites::disconnect(&self.0.host, self.0.site.kind, &open).unwrap();
    }

    fn client(&self, user: &str, database: &str) -> Command {
        let kind = self.0.site.kind;
        let mut client = Command::new(format!("{}/{}", self.0.host.0, kind.key()));
        client
            .args(["--no-defaults", "--protocol=socket", "--batch", "--skip-column-names"])
            .args([
                "--unbuffered",
                "--skip-reconnect",
                "--comments",
                "--default-character-set=utf8mb4",
            ])
            .args(Program::of(kind).unwrap().socket_options)
            .args([format!("--user={user}"), format!("--database={database}")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        client
    }

    /// The answer in the copy, or what the program said about it.
    fn ask(&self, user: &str, sql: &str) -> Result<String, String> {
        self.ask_in(&temporary(ID), user, sql)
    }

    fn ask_in(&self, database: &str, user: &str, sql: &str) -> Result<String, String> {
        run(self.client(user, database), sql)
    }

    fn pid(&self) -> Result<String> {
        let file = ask(&self.0.host, "SELECT @@pid_file;")?;
        Ok(fs::read_to_string(file.trim())?.trim().to_owned())
    }

    /// The script starts the server again. `cut` is the end without a warning, as after a loss of power.
    fn restart(&self, cut: bool) {
        let before = self.pid().unwrap();
        if cut {
            assert!(Command::new("kill").args(["-9", &before]).status().unwrap().success());
        } else {
            self.sql("SHUTDOWN;");
        }
        until("the server is back", || {
            self.pid().is_ok_and(|now| !now.is_empty() && now != before)
        });
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        self.remove();
    }
}

fn run(mut client: Command, sql: &str) -> Result<String, String> {
    let mut child = client.spawn().unwrap();
    // An account that may not come in reads nothing.
    let _ = child.stdin.take().unwrap().write_all(sql.as_bytes());
    answer(child.wait_with_output().unwrap())
}

fn answer(out: std::process::Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8(out.stdout).unwrap().trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// The number of an error, such as 1142. The client has none for its own refusals.
fn code(error: &str) -> u16 {
    error
        .lines()
        .find_map(|line| line.strip_prefix("ERROR ")?.split(' ').next()?.parse().ok())
        .unwrap_or(0)
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        pause(100);
    }
    panic!("a minute passed before {what}");
}

fn pause(milliseconds: u64) {
    std::thread::sleep(std::time::Duration::from_millis(milliseconds));
}
