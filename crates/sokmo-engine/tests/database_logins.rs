//! Makes, uses and removes logins for people in a real PostgreSQL. `DATABASE_URL` names a superuser.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

use sokmo_engine::database::{
    LoginAccess, MAX_LOGINS, add_login_sql, close_logins_sql, database_sql, drop_logins_sql, is_login,
    login_rights_sql, release_logins_sql,
};

const OWNER: &str = "0193f2a1-7c4d";
const PASSWORD: &str = "OnlyAnExample0123456789abcdefgh";

fn try_psql(url: &str, sql: &str) -> Result<String, String> {
    let mut child = Command::new("psql")
        .args(["-XAtqw", "-v", "ON_ERROR_STOP=1", "-d", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("psql runs");
    child.stdin.take().unwrap().write_all(sql.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    if output.status.success() {
        Ok(String::from_utf8(output.stdout).unwrap().trim().to_owned())
    } else {
        Err(String::from_utf8(output.stderr).unwrap())
    }
}

/// Two sites on one server, which go when the test ends.
struct Sites {
    admin: url::Url,
    shop: String,
    blog: String,
    /// Tests share one server, so each has a mark of its own.
    owner: String,
}

impl Sites {
    fn new(name: &str) -> Self {
        let admin = std::env::var("DATABASE_URL").expect("DATABASE_URL is set");
        let sites = Self {
            admin: admin.parse().unwrap(),
            shop: format!("sokmo_417l_{name}_{}", std::process::id()),
            blog: format!("sokmo_417b_{name}_{}", std::process::id()),
            owner: format!("{name}-{}", std::process::id()),
        };
        for (site, owner) in [(&sites.shop, sites.owner.as_str()), (&sites.blog, "another-owner")] {
            sites.root("postgres", &database_sql(site, PASSWORD, owner).unwrap());
        }
        sites
    }

    fn url(&self, user: Option<&str>, database: &str) -> String {
        let mut url = self.admin.clone();
        url.set_path(database);
        if let Some(user) = user {
            url.set_username(user).unwrap();
            url.set_password(Some(PASSWORD)).unwrap();
        }
        url.into()
    }

    fn root(&self, database: &str, sql: &str) -> String {
        try_psql(&self.url(None, database), sql).unwrap()
    }

    fn as_user(&self, user: &str, database: &str, sql: &str) -> Result<String, String> {
        try_psql(&self.url(Some(user), database), sql)
    }

    /// The app itself.
    fn app(&self, sql: &str) -> String {
        self.as_user(&self.shop, &self.shop, sql).unwrap()
    }

    fn login(&self, own: &str) -> String {
        format!("{}_{own}", self.shop)
    }

    fn add(&self, own: &str, access: LoginAccess) -> Result<String, String> {
        let sql = add_login_sql(&self.shop, &self.owner, &self.login(own), access, PASSWORD).unwrap();
        try_psql(&self.url(None, &self.shop), &sql)
    }

    /// Returns the databases that knew the logins.
    fn remove(&self, login: Option<&str>) -> Vec<String> {
        let known = self.root("postgres", &close_logins_sql(&self.shop, &self.owner, login).unwrap());
        let mut known: Vec<_> = known.lines().map(str::to_owned).collect();
        known.sort();
        for database in &known {
            self.root(database, &release_logins_sql(&self.shop, &self.owner, login).unwrap());
        }
        self.root("postgres", &drop_logins_sql(&self.shop, &self.owner, login).unwrap());
        known
    }

    fn roles(&self) -> String {
        self.root(
            "postgres",
            &format!(
                "SELECT string_agg(rolname, ' ' ORDER BY rolname) FROM pg_roles WHERE starts_with(rolname, '{}')",
                self.shop
            ),
        )
    }
}

impl Drop for Sites {
    fn drop(&mut self) {
        for site in [&self.shop, &self.blog] {
            let sql = format!(
                "SELECT format('DROP DATABASE %I WITH (FORCE)', datname) FROM pg_database WHERE starts_with(datname, '{site}') \\gexec
                 SELECT format('DROP ROLE %I', rolname) FROM pg_roles WHERE starts_with(rolname, '{site}') ORDER BY rolname DESC \\gexec"
            );
            let _ = try_psql(&self.url(None, "postgres"), &sql);
        }
    }
}

#[test]
fn a_reader_sees_every_table_of_its_site_and_changes_nothing() {
    let sites = Sites::new("read");
    sites.app(
        "CREATE TABLE orders (id serial PRIMARY KEY, n int); INSERT INTO orders (n) VALUES (7);
        CREATE SCHEMA reporting; CREATE TABLE reporting.months (n int);",
    );
    sites.root(&sites.shop, "CREATE TABLE of_root (n int);");
    sites.add("report", LoginAccess::Read).unwrap();
    // A migration that comes later, also one that begins again from nothing.
    sites.app(
        "CREATE TABLE \"Later\" (id serial PRIMARY KEY); CREATE SCHEMA billing;
        CREATE TABLE billing.invoices (n int); CREATE VIEW billing.open AS SELECT * FROM billing.invoices;
        CREATE MATERIALIZED VIEW billing.sums AS SELECT 1 AS n;",
    );
    let login = sites.login("report");
    let read = |sql: &str| sites.as_user(&login, &sites.shop, sql);
    for table in [
        "orders",
        "reporting.months",
        "\"Later\"",
        "billing.invoices",
        "billing.open",
        "billing.sums",
    ] {
        read(&format!("SELECT count(*) FROM {table}")).unwrap();
    }
    assert_eq!(read("SELECT n FROM orders").unwrap(), "7");
    assert_eq!(read("SELECT last_value FROM orders_id_seq").unwrap(), "1");
    for refused in [
        "INSERT INTO orders (n) VALUES (1)",
        "SET default_transaction_read_only = off; UPDATE orders SET n = 1",
        "DELETE FROM billing.invoices",
        "TRUNCATE orders",
        "DROP TABLE orders",
        "SELECT nextval('orders_id_seq')",
        "CREATE TABLE mine (n int)",
        "CREATE TEMP TABLE mine (n int)",
        "CREATE SCHEMA mine",
        "SELECT count(*) FROM of_root",
        "SELECT count(*) FROM pg_authid",
        &format!("SET ROLE \"{}\"", sites.shop),
        &format!("ALTER ROLE \"{}\" PASSWORD 'x'", sites.shop),
    ] {
        let error = read(refused).unwrap_err();
        assert!(
            error.contains("permission denied") || error.contains("must be owner"),
            "{refused}: {error}"
        );
    }
    let error = sites.as_user(&login, &sites.blog, "SELECT 1").unwrap_err();
    assert!(error.contains("permission denied for database"), "{error}");

    sites.app("DROP SCHEMA public CASCADE; CREATE SCHEMA public; CREATE TABLE again (n int);");
    assert_eq!(read("SELECT count(*) FROM again").unwrap(), "0");
}

#[test]
fn a_writer_changes_rows_and_leaves_no_table_behind() {
    let sites = Sites::new("write");
    sites.app("CREATE TABLE orders (id serial PRIMARY KEY, n int);");
    sites.add("alex", LoginAccess::Write).unwrap();
    sites.app("CREATE TABLE later (id serial PRIMARY KEY, order_id int REFERENCES orders (id) ON DELETE CASCADE);");
    let login = sites.login("alex");
    let write = |sql: &str| sites.as_user(&login, &sites.shop, sql);
    write(
        "INSERT INTO orders (n) VALUES (1), (2); INSERT INTO later (order_id) VALUES (1);
        UPDATE orders SET n = 3 WHERE id = 2; DELETE FROM orders WHERE id = 1;",
    )
    .unwrap();
    assert_eq!(sites.app("SELECT count(*) FROM later; SELECT n FROM orders"), "0\n3");
    for refused in [
        "CREATE TABLE mine (n int)",
        "CREATE TEMP TABLE mine (n int)",
        "CREATE SCHEMA mine",
        "ALTER TABLE orders ADD mine int",
        "DROP TABLE orders",
        "TRUNCATE orders",
        &format!("ALTER ROLE \"{}\" PASSWORD 'x'", sites.shop),
        &format!("DROP DATABASE \"{}\"", sites.shop),
    ] {
        let error = write(refused).unwrap_err();
        assert!(
            error.contains("permission denied") || error.contains("must be owner"),
            "{refused}: {error}"
        );
    }
}

#[test]
fn limits_keep_connections_for_the_app() {
    let sites = Sites::new("limit");
    for n in 0..MAX_LOGINS {
        sites.add(&format!("p{n}"), LoginAccess::Read).unwrap();
    }
    let error = sites.add("more", LoginAccess::Read).unwrap_err();
    assert!(error.contains("5 database logins already"), "{error}");
    let error = sites.add("p0", LoginAccess::Write).unwrap_err();
    assert!(error.contains("already exists"), "{error}");
    // Nothing of what was refused stays.
    assert!(!sites.roles().contains("_more"));
    let facts = "SHOW statement_timeout; SHOW idle_in_transaction_session_timeout; SHOW idle_session_timeout;
        SELECT rolconnlimit FROM pg_roles WHERE rolname = current_user;";
    let facts = sites.as_user(&sites.login("p0"), &sites.shop, facts).unwrap();
    assert_eq!(facts, "5min\n1min\n1h\n3");
}

#[test]
fn a_login_goes_while_the_app_works_and_its_site_goes_with_all_of_them() {
    let sites = Sites::new("drop");
    sites.app("CREATE TABLE orders (id serial PRIMARY KEY, n int);");
    sites.add("alex", LoginAccess::Write).unwrap();
    sites.add("jo", LoginAccess::Read).unwrap();
    let alex = sites.login("alex");
    // The app gave everybody the right to make tables. What a person made there stays with the site.
    sites.app("GRANT CREATE ON SCHEMA public TO PUBLIC;");
    sites.as_user(&alex, &sites.shop, "CREATE TABLE mine (n int)").unwrap();

    // The app has a lock on its table, and the person a connection that does nothing.
    let hold = |url: String, sql: &str| {
        let mut child = Command::new("psql")
            .args(["-XAtqw", "-d", &url])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.as_mut().unwrap().write_all(sql.as_bytes()).unwrap();
        let mut ready = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(child.stdout.as_mut().unwrap()), &mut ready).unwrap();
        child
    };
    let mut app = hold(
        sites.url(Some(&sites.shop), &sites.shop),
        "BEGIN; LOCK TABLE orders IN ACCESS EXCLUSIVE MODE; SELECT 'ready';\n",
    );
    let mut person = hold(sites.url(Some(&alex), &sites.shop), "SELECT 'ready';\n");
    assert_eq!(sites.remove(Some(&alex)), [sites.shop.as_str()]);
    person.stdin.take().unwrap().write_all(b"SELECT 1;\n").unwrap();
    assert!(!person.wait().unwrap().success(), "the connection was still open");
    app.stdin
        .take()
        .unwrap()
        .write_all(b"INSERT INTO orders (n) VALUES (1); COMMIT;\n")
        .unwrap();
    assert!(app.wait().unwrap().success());
    assert_eq!(
        sites.app("SELECT count(*) FROM orders; SELECT tableowner FROM pg_tables WHERE tablename = 'mine'"),
        format!("1\n{}", sites.shop)
    );
    assert!(sites.as_user(&alex, &sites.shop, "SELECT 1").is_err());
    assert_eq!(sites.roles(), format!("{} {}", sites.shop, sites.login("jo")));
    // Once more changes nothing.
    assert_eq!(sites.remove(Some(&alex)), Vec::<String>::new());

    // A copy from a restore gets the rights before the switch, and keeps nothing alive after it.
    let copy = format!("{}_restored", sites.shop);
    sites.root(
        "postgres",
        &format!(
            "CREATE DATABASE \"{copy}\" OWNER \"{}\"; REVOKE ALL ON DATABASE \"{copy}\" FROM PUBLIC;",
            sites.shop
        ),
    );
    sites
        .as_user(&sites.shop, &copy, "CREATE TABLE orders (n int);")
        .unwrap();
    let jo = sites.login("jo");
    assert!(sites.as_user(&jo, &copy, "SELECT 1").is_err());
    sites.root(&copy, &login_rights_sql(&sites.shop, &sites.owner).unwrap());
    sites.as_user(&jo, &copy, "SELECT count(*) FROM orders").unwrap();

    // Another role of the same name pattern is not Sokmo's.
    let stranger = sites.login("stranger");
    sites.root("postgres", &format!("CREATE ROLE \"{stranger}\""));
    assert_eq!(sites.remove(None), [sites.shop.clone(), copy]);
    assert_eq!(sites.roles(), format!("{} {stranger}", sites.shop));
    let drop = format!(
        "DROP DATABASE \"{0}\"; DROP DATABASE \"{0}_restored\"; DROP ROLE \"{0}\";",
        sites.shop
    );
    sites.root("postgres", &drop);
}

#[test]
fn only_names_of_the_site_are_accepted() {
    let long = format!("shop_{}", "a".repeat(58));
    for name in ["shop_alex", "shop_monthly_report", "shop_a2", &long] {
        assert!(is_login("shop", name), "{name}");
    }
    let too_long = format!("{long}a");
    for name in [
        "shop",
        "shop_",
        "shop_2",
        "shop__a",
        "blog_alex",
        "shop_A",
        "shop_a\"",
        "shop_a'b",
        "shop-alex",
        &too_long,
    ] {
        assert!(!is_login("shop", name), "{name}");
        assert!(
            add_login_sql("shop", OWNER, name, LoginAccess::Read, PASSWORD).is_err(),
            "{name}"
        );
        assert!(close_logins_sql("shop", OWNER, Some(name)).is_err(), "{name}");
    }
    assert!(add_login_sql("shop", "x'; --", "shop_a", LoginAccess::Read, PASSWORD).is_err());
    for password in ["short", "Pw123abc'; DROP ROLE postgres; --"] {
        let error = add_login_sql("shop", OWNER, "shop_a", LoginAccess::Read, password).unwrap_err();
        assert!(!error.contains(password));
    }
}
