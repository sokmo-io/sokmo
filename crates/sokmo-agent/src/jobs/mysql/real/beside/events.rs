//! Events of a backup come in switched off, and only the database in use runs its own.

use super::*;

/// How an event begins in a backup, after the filter took its account away.
const EVENT: &str = "/*!50106 CREATE*/ /*!50117 */ /*!50106 EVENT ";
/// The longer one first.
const STATES: [&str; 4] = ["ENABLE", "DISABLE ON SLAVE", "DISABLE ON REPLICA", "DISABLE"];

/// One that runs every second, and one that is off and has the word of the other state in its name.
const EVENTS: &str = r"
CREATE TABLE log (what VARCHAR(40), who VARCHAR(100));
CREATE DEFINER = sokmo_test_app@localhost EVENT beat ON SCHEDULE EVERY 1 SECOND STARTS '2026-01-01 00:00:00'
    COMMENT 'not DISABLE' DO INSERT INTO log VALUES ('beat', CURRENT_USER());
CREATE DEFINER = sokmo_test_app@localhost EVENT `odd `` ON COMPLETION PRESERVE ENABLE` ON SCHEDULE EVERY 1 SECOND
    DISABLE DO INSERT INTO log VALUES ('odd', CURRENT_USER());
";

/// The name of each event in the backup and its state there.
type States = Vec<(String, String)>;

/// Writes `DISABLE` in the place of each event's state. The server writes the part before the body itself,
/// always in the same order, so the state is the first thing after `ON COMPLETION`.
fn switched_off(dump: &str) -> (String, States) {
    let (mut text, mut states) = (String::new(), States::new());
    for line in dump.split_inclusive('\n') {
        let Some(event) = line.strip_prefix(EVENT) else {
            text.push_str(line);
            continue;
        };
        let end = name_end(event);
        let at = end + event[end..].find(" ON COMPLETION ").unwrap() + " ON COMPLETION ".len();
        let at = at + if event[at..].starts_with("NOT ") { 4 } else { 0 } + "PRESERVE ".len();
        let state = STATES.iter().find(|state| event[at..].starts_with(**state)).unwrap();
        text.extend([EVENT, &event[..at], "DISABLE", &event[at + state.len()..]]);
        let name = event[1..end - 1].replace("``", "`");
        states.push((String::from_utf8(bytes(&name)).unwrap(), state.to_string()));
    }
    (text, states)
}

/// Where the name in front ends. A quote inside it is written twice.
fn name_end(event: &str) -> usize {
    let mut at = 1;
    loop {
        at += event[at..].find('`').unwrap() + 1;
        if !event[at..].starts_with('`') {
            return at;
        }
        at += 1;
    }
}

fn on(states: &States) -> Vec<&str> {
    let on = states.iter().filter(|(_, state)| state == "ENABLE");
    on.map(|(name, _)| name.as_str()).collect()
}

impl Beside {
    fn with_events(more: &str) -> Self {
        let beside = Self::new(&format!("{EVENTS}{more}"));
        beside.sql("SET GLOBAL event_scheduler = ON;");
        beside
    }

    /// Loads the events too, all of them switched off.
    fn load_events(&self, dump: &str) -> States {
        let (dump, states) = switched_off(dump);
        self.load(&dump, true).unwrap();
        self.lock();
        states
    }

    pub(super) fn events(&self, database: &str, column: &str) -> String {
        self.sql(&format!(
            "SELECT event_name, {column} FROM information_schema.events WHERE event_schema = '{database}'
             ORDER BY event_name;"
        ))
    }

    /// The statements that turn these events on or off. Each one names the account that the event has:
    /// without that, the event goes over to who turns it on.
    fn turn(&self, database: &str, names: &[&str], state: &str) -> Vec<String> {
        let definers = self.events(database, "definer");
        names
            .iter()
            .map(|name| {
                let of = |line: &str| line.strip_prefix(*name)?.strip_prefix('\t').map(str::to_owned);
                let definer = definers.lines().find_map(of).unwrap();
                let (user, host) = definer.rsplit_once('@').unwrap();
                let name = name.replace('`', "``");
                format!("ALTER DEFINER = `{user}`@`{host}` EVENT `{database}`.`{name}` {state};")
            })
            .collect()
    }

    /// From `old` to `new`. The old one stops first, so no event is ever on in both.
    fn switch_events(&self, old: &str, new: &str, states: &States) -> Vec<String> {
        let mut all = self.turn(old, &on(states), "DISABLE");
        all.extend(self.turn(new, &on(states), "ENABLE"));
        all
    }

    /// Who wrote into each log in the next seconds.
    fn beats(&self) -> [String; 2] {
        let databases = [SHOP.to_owned(), temporary(ID)];
        for database in &databases {
            // An event that began before this can still write.
            pause(200);
            self.sql(&format!("DELETE FROM `{database}`.log;"));
        }
        pause(2500);
        databases.map(|database| {
            self.sql(&format!(
                "SELECT COALESCE(GROUP_CONCAT(DISTINCT what, ' ', who), 'nothing') FROM `{database}`.log;"
            ))
        })
    }
}

fn beat_of(account: &str) -> String {
    format!("beat {account}@localhost")
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn events_come_in_switched_off_and_none_runs() {
    let beside = Beside::with_events("");
    let dump = beside.back_up();
    let states = beside.load_events(&dump);
    let expected = [
        ("beat", "ENABLE"),
        ("odd ` ON COMPLETION PRESERVE ENABLE", "DISABLE"),
        ("tick", "ENABLE"),
    ];
    assert_eq!(states, expected.map(|(name, state)| (name.into(), state.into())));

    let copy = temporary(ID);
    assert_eq!(beside.beats(), [beat_of(APP), "nothing".into()]);
    let ran = beside.events(&copy, "CONCAT(status, ' ', COALESCE(last_executed, 'never'))");
    assert!(ran.lines().all(|line| line.ends_with("\tDISABLED never")), "{ran}");
    // All that is not its state or its account is the same.
    let rest = "SHA2(CONCAT_WS('|', event_definition, event_type, interval_value, interval_field, starts, sql_mode,
        time_zone, on_completion, event_comment, character_set_client, collation_connection, database_collation), 256)";
    assert_eq!(beside.events(&copy, rest), beside.events(SHOP, rest));
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn events_move_to_the_copy_and_back() {
    let beside = Beside::with_events("");
    let states = beside.load_events(&beside.back_up());
    let (copy, owner) = (temporary(ID), account(ID));
    let definers = || (beside.events(SHOP, "definer"), beside.events(&copy, "definer"));
    let before = definers();

    beside.sql(&beside.switch_events(SHOP, &copy, &states).join("\n"));
    // Its account is locked, and the event runs with the rights of it all the same.
    assert_eq!(beside.beats(), ["nothing".into(), beat_of(&owner)]);
    beside.sql(&beside.switch_events(&copy, SHOP, &states).join("\n"));
    assert_eq!(beside.beats(), [beat_of(APP), "nothing".into()]);
    assert_eq!(definers(), before);

    // Without the account in the statement, the code of the site runs as root of the database.
    beside.sql(&format!("ALTER EVENT `{copy}`.beat ENABLE;"));
    assert_eq!(beside.beats()[1], beat_of("root"));
    // The right is asked for each time that an event begins.
    beside.sql(&beside.turn(&copy, &["beat"], "ENABLE")[0].replace("`root`", &format!("`{owner}`")));
    assert_eq!(beside.beats()[1], beat_of(&owner));
    beside.sql(&format!(
        "REVOKE EVENT ON {} FROM '{owner}'@'localhost';",
        all_tables(&copy)
    ));
    assert_eq!(beside.beats()[1], "nothing");
}

/// Each statement counts by itself, so the server can stop between any two of them.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn a_cut_switch_of_events_is_finished_by_doing_all_of_it_again() {
    let beside = Beside::with_events("");
    let states = beside.load_events(&beside.back_up());
    let copy = temporary(ID);
    let steps = beside.switch_events(SHOP, &copy, &states);
    assert_eq!(steps.len(), 4);
    for done in 0..=steps.len() {
        beside.sql(&beside.switch_events(&copy, SHOP, &states).join("\n"));
        beside.sql(&steps[..done].join("\n"));
        beside.restart(true);
        beside.sql("SET GLOBAL event_scheduler = ON;");
        let both: Vec<_> = on(&states)
            .into_iter()
            .filter(|name| {
                let enabled = format!("{name}\tENABLED");
                [SHOP, &copy]
                    .iter()
                    .all(|of| beside.events(of, "status").contains(&enabled))
            })
            .collect();
        assert_eq!(both, [""; 0], "after {done} steps");
        if done == 2 {
            // What the server says now is not what it said before: the list has to be kept elsewhere.
            assert!(!beside.events(SHOP, "status").contains("ENABLED"));
            assert_eq!(beside.beats(), ["nothing", "nothing"]);
        }
        beside.sql(&steps.join("\n"));
        assert_eq!(
            beside.beats(),
            ["nothing".into(), beat_of(&account(ID))],
            "after {done} steps"
        );
    }
}

/// Turning an event off does not end what it is doing.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn an_event_that_has_begun_goes_on_until_its_session_is_closed() {
    let slow = |name: &str| {
        format!(
            "CREATE DEFINER = {APP}@localhost EVENT {name} ON SCHEDULE EVERY 1 DAY DISABLE DO BEGIN
                 INSERT INTO log VALUES ('{name} begins', '');
                 DO SLEEP(3);
                 INSERT INTO log VALUES ('{name} ends', '');
             END ;;"
        )
    };
    let beside = Beside::with_events(&format!(
        "DELIMITER ;;\n{}\n{}\nDELIMITER ;",
        slow("left_alone"),
        slow("closed")
    ));
    beside.sql(&beside.turn(SHOP, &["beat"], "DISABLE")[0]);
    let seen = |what: &str| beside.sql(&format!("SELECT COUNT(*) FROM {SHOP}.log WHERE what = '{what}';")) == "1";
    for name in ["left_alone", "closed"] {
        let soon = "ON SCHEDULE EVERY 1 DAY STARTS CURRENT_TIMESTAMP + INTERVAL 1 SECOND ENABLE";
        beside.sql(&beside.turn(SHOP, &[name], soon)[0]);
        until("the event begins", || seen(&format!("{name} begins")));
        beside.sql(&beside.turn(SHOP, &[name], "DISABLE")[0]);
        if name == "closed" {
            beside.disconnect(APP);
        }
        pause(3500);
        assert_eq!(seen(&format!("{name} ends")), name == "left_alone");
    }
}

/// An event for one moment is the exception: the moment can pass before the restore or before the way back.
#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn an_event_for_one_moment_is_lost_or_runs_late() {
    let beside = Beside::with_events(
        "CREATE EVENT once ON SCHEDULE AT '2036-05-05 05:05:05' DO INSERT INTO log VALUES ('once', '');
         CREATE EVENT stays ON SCHEDULE AT '2036-05-05 05:05:05' ON COMPLETION PRESERVE
             DO INSERT INTO log VALUES ('stays', '');",
    );
    // As if the backup were older than the moment.
    let dump = beside
        .back_up()
        .replace("AT '2036-05-05 05:05:05'", "AT '2026-05-05 05:05:05'");
    let states = beside.load_events(&dump);
    let there = beside.events(&temporary(ID), "status");
    let missing: Vec<_> = on(&states)
        .into_iter()
        .filter(|name| !there.contains(&format!("{name}\t")))
        .collect();
    assert_eq!(missing, ["once"]);

    // One that was off when its moment passed runs as soon as it is on again.
    beside.sql(&format!(
        "ALTER EVENT {SHOP}.once ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 2 SECOND DISABLE;
         DO SLEEP(3);
         ALTER EVENT {SHOP}.once ENABLE;"
    ));
    let count = format!("SELECT COUNT(*) FROM {SHOP}.log WHERE what = 'once';");
    until("the late event runs", || beside.sql(&count) == "1");
}
