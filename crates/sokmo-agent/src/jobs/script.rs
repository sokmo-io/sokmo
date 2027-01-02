//! What `mysqldump` and `mariadb-dump` write, looked at line by line on its way.
//!
//! They write one row or one statement on a line and escapes line breaks in data. Only the bodies of
//! triggers, routines and events have lines of their own, and those stand between `DELIMITER ;;` and
//! `DELIMITER ;`. So the start of a line tells what it is, and a row is never taken for a statement.

use std::io::{self, Write};

use sokmo_engine::database::DatabaseKind;

pub use beside::Found;

mod beside;

/// Longer than anything that this looks for. The rest of a line passes without being held.
const START: usize = 1024;

/// Where a block's CREATE can name an account.
const CREATE: [&[u8]; 4] = [
    b"CREATE ",
    b"/*!50003 CREATE*/ /*!50017 ",
    // `mysqldump` writes a trigger like this when `SHOW CREATE TRIGGER` fails.
    b"/*!50003 CREATE */ /*!50017 ",
    b"/*!50106 CREATE*/ /*!50117 ",
];

/// The same for a view, which has no block. `mariadb-dump` leaves the view of a role on one line.
const VIEW: [&[u8]; 4] = [
    b"/*!50013 ",
    b"/*!50001 CREATE ALGORITHM=UNDEFINED ",
    b"/*!50001 CREATE ALGORITHM=MERGE ",
    b"/*!50001 CREATE ALGORITHM=TEMPTABLE ",
];

const DATABASE: &[u8] = b"ALTER DATABASE `";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    Outside,
    Header,
    Body,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Keep,
    Try,
    Beside,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// The start of this line is not complete.
    Unknown,
    Pass,
    Skip,
}

pub struct Script<W> {
    out: W,
    what_for: Use,
    start: Vec<u8>,
    rest: Rest,
    /// The last two bytes of this line, or of the last one that had any.
    tail: [u8; 2],
    block: Block,
    /// In an event, which a test leaves out.
    event: bool,
    /// From `mysqldump`. Its bodies never hold the `;;` that ends a statement, those of MariaDB can.
    mysql: bool,
    /// The line in front of the block drops an event, so events stand in it.
    events: bool,
    whole: bool,
    tables: usize,
    /// The bytes of this line so far.
    length: usize,
    found: Found,
}

impl<W: Write> Script<W> {
    /// For a backup. An account can be missing where the backup is read, so nothing names one: what a
    /// view, a trigger or a routine may do then follows from who reads it. And the name of the database
    /// goes, so that it can have another one there.
    pub fn keep(out: W) -> Self {
        Self::new(out, Use::Keep)
    }

    /// For a test. Events are left out: they would begin to run in the copy.
    pub fn try_out(out: W) -> Self {
        Self::new(out, Use::Try)
    }

    /// For a copy that stays. Its events come in switched off. What [`Script::keep`] takes away goes here too.
    pub fn beside(out: W) -> Self {
        Self::new(out, Use::Beside)
    }

    fn new(out: W, what_for: Use) -> Self {
        Self {
            out,
            what_for,
            start: Vec::new(),
            rest: Rest::Unknown,
            tail: [0; 2],
            block: Block::Outside,
            event: false,
            mysql: false,
            events: false,
            whole: false,
            tables: 0,
            length: 0,
            found: Found::default(),
        }
    }

    /// Whether the last line is the one that a dump ends with.
    pub fn whole(&self) -> bool {
        let last = self.rest == Rest::Unknown && is_end(&self.start);
        self.block == Block::Outside && (last || (self.whole && self.start.is_empty()))
    }

    /// How many tables it made so far.
    pub fn tables(&self) -> usize {
        self.tables
    }

    /// What came by so far, for a copy that stays.
    pub fn found(self) -> Found {
        self.found
    }

    /// Passes on a last line without an end.
    pub fn finish(&mut self) -> io::Result<()> {
        if !self.start.is_empty() {
            self.begin()?;
        }
        self.out.flush()
    }

    fn piece(&mut self, mut bytes: &[u8], ends: bool) -> io::Result<()> {
        self.length += bytes.len();
        self.found.longest = self.found.longest.max(self.length);
        if ends {
            self.length = 0;
        }
        if self.rest == Rest::Unknown {
            let (first, more) = bytes.split_at(bytes.len().min(START - self.start.len()));
            self.start.extend_from_slice(first);
            bytes = more;
            if !ends && self.start.len() < START {
                return Ok(());
            }
            self.begin()?;
        }
        self.pass(bytes)?;
        if ends {
            self.pass_end()?;
        }
        Ok(())
    }

    fn pass(&mut self, bytes: &[u8]) -> io::Result<()> {
        match bytes {
            [] => return Ok(()),
            [one] => self.tail = [self.tail[1], *one],
            [.., one, two] => self.tail = [*one, *two],
        }
        match self.rest {
            Rest::Skip => Ok(()),
            _ => self.out.write_all(bytes),
        }
    }

    fn pass_end(&mut self) -> io::Result<()> {
        let skipped = self.rest == Rest::Skip;
        self.rest = Rest::Unknown;
        if skipped { Ok(()) } else { self.out.write_all(b"\n") }
    }

    /// Decides what a line is.
    fn begin(&mut self) -> io::Result<()> {
        let mut line = std::mem::take(&mut self.start);
        if !line.is_empty() {
            self.whole = is_end(&line);
        }
        // In a block, a statement ends with this, and so does the line that begins the block.
        let new = self.tail == *b";;";
        if !line.is_empty() {
            self.tail = [0; 2];
        }
        let test = self.what_for == Use::Try;
        let drops = line.starts_with(b"/*!50106 DROP EVENT ");
        let event =
            self.what_for == Use::Beside && new && self.block == Block::Header && line.starts_with(b"/*!50106 CREATE");
        if self.block != Block::Outside {
            if new {
                self.event = test && (drops || line.starts_with(b"/*!50106 CREATE"));
                if line == b"DELIMITER ;" {
                    self.block = Block::Outside;
                } else if drops {
                    // `mysqldump` writes all events into one block.
                    self.block = Block::Header;
                } else if !test
                    && self.block == Block::Header
                    && let Some(start) = CREATE.iter().find(|start| line.starts_with(start))
                {
                    // What follows is the body, and a line of a string in it can end in ;; too.
                    self.block = Block::Body;
                    without_account(&mut line, start.len());
                } else if !test && self.mysql && self.events && line.starts_with(DATABASE) {
                    // `mysqldump` puts it around an event, but in front of the block of a routine.
                    without_database(&mut line);
                }
            }
        } else if line == b"DELIMITER ;;" {
            self.block = Block::Header;
            self.event = false;
        } else if test {
            self.event = drops;
        } else if line.starts_with(b"-- MySQL dump ") {
            self.mysql = true;
        } else if let Some(start) = VIEW.iter().find(|start| line.starts_with(start)) {
            without_account(&mut line, start.len());
        } else if line.starts_with(DATABASE) {
            without_database(&mut line);
        }
        if self.block == Block::Outside {
            self.events = drops;
            self.tables += usize::from(line.starts_with(b"CREATE TABLE "));
            self.found.look(&line);
        }
        if event {
            self.found.switch_off(&mut line);
        }
        self.rest = if self.event { Rest::Skip } else { Rest::Pass };
        self.pass(&line)
    }
}

impl<W: Write> Write for Script<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            match line.split_last() {
                Some((b'\n', line)) => self.piece(line, true)?,
                _ => self.piece(line, false)?,
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn is_end(line: &[u8]) -> bool {
    line.starts_with(b"-- Dump completed")
}

/// The length of a quoted name. Its own quote is written twice inside it.
fn quoted(text: &[u8]) -> Option<usize> {
    let quote = text.first()?;
    if !matches!(quote, b'`' | b'"') {
        return None;
    }
    let mut at = 1;
    loop {
        at += text.get(at..)?.iter().position(|byte| byte == quote)? + 1;
        if text.get(at) != Some(quote) {
            return Some(at);
        }
        at += 1;
    }
}

/// At this point in a statement only an account or a MariaDB role can follow `DEFINER=`,
/// even when double quotes elsewhere in the dump mean a string.
fn without_account(line: &mut Vec<u8>, at: usize) {
    const WORD: &[u8] = b"DEFINER=";
    let Some(account) = line[at..].strip_prefix(WORD) else {
        return;
    };
    let Some(mut end) = quoted(account) else {
        return;
    };
    if let Some(host) = account[end..].strip_prefix(b"@") {
        let Some(length) = quoted(host) else {
            return;
        };
        end += 1 + length;
    }
    if matches!(&account[end..], [b' ', ..] | [b'*', b'/', ..]) {
        line.drain(at..at + WORD.len() + end);
    }
}

/// Without a name, `ALTER DATABASE` is about the one that is read into.
fn without_database(line: &mut Vec<u8>) {
    const WORDS: usize = b"ALTER DATABASE ".len();
    if let Some(name) = quoted(&line[WORDS..]) {
        line.drain(WORDS..WORDS + name);
    }
}

/// The version of the program that a dump comes from, from its first lines. `None` for one of another
/// program, and for anything else.
pub fn release(program: DatabaseKind, start: &[u8]) -> Option<String> {
    let start = String::from_utf8_lossy(&start[..start.len().min(4096)]);
    let first = if program == DatabaseKind::Mariadb {
        // MariaDB's own client allows no commands of the server's shell after this line.
        start.strip_prefix("/*M!999999\\- enable the sandbox mode */ \n")
    } else {
        Some(&*start)
    };
    if !first?.starts_with(&format!("-- {} dump ", program.name())) {
        return None;
    }
    let said = start
        .lines()
        .find_map(|line| line.strip_prefix("-- Server version\t"))?;
    version(program, said)
}

/// `9.7.4` from `9.7.4-log`, and `12.3.4` from `12.3.4-MariaDB-ubu2404`.
pub fn version(program: DatabaseKind, said: &str) -> Option<String> {
    let end = said
        .find(|letter: char| !letter.is_ascii_digit() && letter != '.')
        .unwrap_or(said.len());
    let version = &said[..end];
    let (says_mariadb, is_mariadb) = (said.contains("MariaDB"), program == DatabaseKind::Mariadb);
    let numbers: Vec<_> = version.split('.').map(str::parse::<u16>).collect();
    ((2..=3).contains(&numbers.len()) && numbers.iter().all(Result::is_ok) && says_mariadb == is_mariadb)
        .then(|| version.to_owned())
}

#[cfg(test)]
pub use tests::DUMP;

#[cfg(test)]
mod tests {
    use sokmo_engine::mysql::main_version;

    use super::*;

    /// The parts of a dump that matter here, as MySQL 9.7 writes them.
    pub const DUMP: &str = r"-- MySQL dump 10.13  Distrib 9.7.4, for Linux (x86_64)
--
-- Host: localhost    Database: shop
-- ------------------------------------------------------
-- Server version	9.7.4

/*!50503 SET NAMES utf8mb4 */;
DROP TABLE IF EXISTS `orders`;
CREATE TABLE `orders` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
INSERT INTO `orders` VALUES (1,'CREATE TABLE `x`\n-- Dump completed\nCREATE DEFINER=`a`@`b` FUNCTION');
/*!50003 SET sql_mode              = 'STRICT_TRANS_TABLES' */ ;
DELIMITER ;;
/*!50003 CREATE*/ /*!50017 DEFINER=`shop`@`127.0.0.1`*/ /*!50003 TRIGGER `orders_ai` AFTER INSERT ON `orders` FOR EACH ROW update counters set orders = orders + 1 */;;
DELIMITER ;
/*!50106 SET @save_time_zone= @@TIME_ZONE */ ;
/*!50106 DROP EVENT IF EXISTS `tick` */;
DELIMITER ;;
/*!50003 SET time_zone             = 'SYSTEM' */ ;;
/*!50106 CREATE*/ /*!50117 DEFINER=`shop`@`127.0.0.1`*/ /*!50106 EVENT `tick` ON SCHEDULE EVERY 1 SECOND STARTS '2026-12-24 05:00:00' ON COMPLETION NOT PRESERVE ENABLE DO begin
  insert into log values ('tick');

end */ ;;
/*!50003 SET time_zone             = @saved_time_zone */ ;;
DELIMITER ;
/*!50106 SET TIME_ZONE= @save_time_zone */ ;
ALTER DATABASE `shop` CHARACTER SET latin1 COLLATE latin1_swedish_ci ;
DELIMITER ;;
CREATE DEFINER=`sh``op`@`%` PROCEDURE `hello`()
begin
CREATE DEFINER=`kept`@`text` is a line of the body
end ;;
DELIMITER ;
DELIMITER ;;
CREATE DEFINER=`shop`@`127.0.0.1` PROCEDURE `note`()
begin
  -- old way ;;
  set @text = 'DEFINER=`shop`@`localhost` made this';
end ;;
DELIMITER ;
/*!50001 CREATE ALGORITHM=UNDEFINED */
/*!50013 DEFINER=`shop`@`127.0.0.1` SQL SECURITY DEFINER */
/*!50001 VIEW `rich` AS select `orders`.`id` AS `id` from `orders` */;

-- Dump completed on 2026-12-24  5:00:01
";

    /// In pieces of every kind of size, because a line can be cut anywhere.
    fn through(new: fn(Vec<u8>) -> Script<Vec<u8>>, text: &str) -> (String, bool, usize) {
        let mut results = [1, 7, 100, text.len().max(1)].map(|size| {
            let mut script = new(Vec::new());
            for piece in text.as_bytes().chunks(size) {
                script.write_all(piece).unwrap();
            }
            let whole = script.whole();
            script.finish().unwrap();
            assert_eq!(script.whole(), whole);
            (String::from_utf8(script.out).unwrap(), whole, script.tables)
        });
        assert!(results.windows(2).all(|two| two[0] == two[1]));
        std::mem::take(&mut results[0])
    }

    #[test]
    fn a_backup_names_no_account_and_no_database() {
        let (kept, whole, _) = through(Script::keep, DUMP);
        assert!(whole);
        let expected = DUMP
            .replace("DEFINER=`shop`@`127.0.0.1`", "")
            .replace("DEFINER=`sh``op`@`%`", "")
            .replace("ALTER DATABASE `shop` ", "ALTER DATABASE  ");
        assert_eq!(kept, expected);
        // What only looks like it, in a row and in a body, stays.
        assert!(kept.contains("CREATE DEFINER=`a`@`b` FUNCTION"));
        assert!(kept.contains("CREATE DEFINER=`kept`@`text`"));
        assert!(kept.contains("\n  set @text = 'DEFINER=`shop`@`localhost` made this';\n"));
    }

    /// As `client/mysqldump.cc` of MySQL 8.4.13 and 9.7.4 and of MariaDB 11.8.10 and 12.3.4 writes them
    /// around what the server says.
    fn statements() -> [&'static str; 8] {
        [
            "/*!50003 CREATE*/ /*!50017 DEFINER=`shop`@`%`*/ /*!50003 TRIGGER `a` BEFORE INSERT ON `b` FOR EACH ROW set @a = 1 */;;",
            // MySQL's, when the server does not say how the trigger was made.
            "/*!50003 SET SESSION SQL_MODE=\"\" */;;\n/*!50003 CREATE */ /*!50017 DEFINER=`shop`@`%` */ /*!50003 TRIGGER `a` BEFORE INSERT ON `b` FOR EACH ROW set @a = 1 */;;",
            "/*!50003 SET time_zone             = 'SYSTEM' */ ;;\n/*!50106 CREATE*/ /*!50117 DEFINER=`shop`@`%`*/ /*!50106 EVENT `a` ON SCHEDULE EVERY 1 DAY DO set @a = 1 */ ;;",
            "CREATE DEFINER=`shop`@`%` PROCEDURE `a`()\nset @a = 1 ;;",
            "CREATE DEFINER=`shop`@`%` FUNCTION `a`() RETURNS int\n    DETERMINISTIC\nreturn 1 ;;",
            // MariaDB ends them on a line of its own.
            "/*!50003 CREATE*/ /*!50017 DEFINER=`shop`@`%`*/ /*!50003 trigger a before insert on b for each row set @a = 1 \n*/;;",
            "/*!50106 CREATE*/ /*!50117 DEFINER=`shop`@`%`*/ /*!50106 EVENT `a` ON SCHEDULE EVERY 1 DAY DO set @a = 1 \n*/ ;;",
            "CREATE DEFINER=`shop`@`%` AGGREGATE FUNCTION `a`(x int) RETURNS int\nreturn 1\n;;",
        ]
    }

    #[test]
    fn every_kind_of_statement_loses_its_account() {
        for statement in statements() {
            let dump = format!("DELIMITER ;;\n{statement}\nDELIMITER ;\n");
            let expected = dump.replace("DEFINER=`shop`@`%`", "");
            assert_ne!(dump, expected);
            assert_eq!(through(Script::keep, &dump).0, expected);
        }
    }

    fn check_at_every_cut(dump: &str, expected: &str) {
        for cut in 0..=dump.len() {
            let mut script = Script::keep(Vec::new());
            let (first, last) = dump.as_bytes().split_at(cut);
            script.write_all(first).unwrap();
            script.write_all(last).unwrap();
            script.finish().unwrap();
            assert_eq!(String::from_utf8(script.out).unwrap(), expected, "cut at {cut}");
        }
    }

    fn check_definer(name: &str) {
        let check = |dump: &str| {
            let input = dump.replace("`shop`@`%`", name);
            check_at_every_cut(&input, &dump.replace("DEFINER=`shop`@`%`", ""));
        };
        for statement in statements() {
            check(&format!("DELIMITER ;;\n{statement}\nDELIMITER ;\n"));
        }
        check("/*!50013 DEFINER=`shop`@`%` SQL SECURITY DEFINER */\n");
    }

    #[test]
    fn every_kind_of_statement_loses_its_double_quoted_account() {
        check_definer(r#""sh""öp`"@"例""房""#);
    }

    #[test]
    fn every_kind_of_statement_loses_its_mariadb_role() {
        check_definer("`report``ing`");
        check_definer(r#""報""告""#);
        for algorithm in ["UNDEFINED", "MERGE", "TEMPTABLE"] {
            let dump = format!(
                "/*!50001 CREATE ALGORITHM={algorithm} DEFINER=`reporting` SQL SECURITY DEFINER VIEW `a` AS select 1 AS `1` */;\n"
            );
            check_at_every_cut(&dump, &dump.replace("DEFINER=`reporting`", ""));
        }
    }

    #[test]
    fn every_event_in_one_block_loses_its_account() {
        let event = |name: &str, end: &str| {
            format!(
                "/*!50106 DROP EVENT IF EXISTS `{name}` */;{end}\nDELIMITER ;;\n/*!50003 SET time_zone = 'SYSTEM' */ ;;\n\
                 /*!50106 CREATE*/ /*!50117 DEFINER=`shop`@`%`*/ /*!50106 EVENT `{name}` ON SCHEDULE EVERY 1 DAY DO set @a = 1 */ ;;\n\
                 /*!50003 SET time_zone = @saved_time_zone */ ;;\n"
            )
        };
        let dump = format!("{}{}{}DELIMITER ;\n", event("a", ""), event("b", ";"), event("c", ";"));
        check_at_every_cut(&dump, &dump.replace("DEFINER=`shop`@`%`", ""));

        // The account of a test may touch no event.
        let tried = through(Script::try_out, &dump).0;
        assert!(!tried.contains(" EVENT "), "{tried}");
        assert_eq!(tried.matches("SET time_zone").count(), 6);
    }

    #[test]
    fn the_database_around_an_event_has_no_name() {
        let alter =
            |set: &str, end: &str| format!("ALTER DATABASE `shop` CHARACTER SET {set} COLLATE {set}_bin {end}\n");
        let event = |name: &str, end: &str| {
            format!(
                "/*!50106 DROP EVENT IF EXISTS `{name}` */;{end}\nDELIMITER ;;\n{}/*!50106 CREATE*/ /*!50106 EVENT `{name}` \
                 ON SCHEDULE EVERY 1 DAY DO set @a = 'x\n{}' */ ;;\n{}",
                alter("latin1", ";;"),
                alter("body", ";"),
                alter("utf8mb4", ";;")
            )
        };
        // The body of a routine can hold any line.
        let routine = format!(
            "DELIMITER ;;\nCREATE PROCEDURE p() set @a = 'x;;\n{}' ;;\nDELIMITER ;\n",
            alter("body", ";;")
        );
        let events = format!("{}{}DELIMITER ;\n", event("a", ""), event("b", ";"));
        // A name can hold any line too.
        let table = "CREATE TABLE `t` (\n  `a\n/*!50106 DROP EVENT b` int\n);\n";
        let dump = format!("-- MySQL dump 10.13\n{events}{routine}{table}{routine}");
        let mut wanted = dump.clone();
        for set in ["latin1", "utf8mb4"] {
            wanted = wanted.replace(&alter(set, ";;"), &alter(set, ";;").replace("`shop`", ""));
        }
        check_at_every_cut(&dump, &wanted);

        // MariaDB writes it in front of the block, and ;; can stand in the body.
        let body = format!(
            "/*!50106 DROP EVENT IF EXISTS `a` */;\nDELIMITER ;;\n\
             /*!50106 CREATE*/ /*!50106 EVENT `a` ON SCHEDULE EVERY 1 DAY DO set @a = 'x;;\n{}' */ ;;\nDELIMITER ;\n",
            alter("body", ";;")
        );
        let dump = format!("-- MariaDB dump 10.19\n{}{body}", alter("latin1", ";"));
        check_at_every_cut(&dump, &dump.replacen("`shop`", "", 1));
    }

    #[test]
    fn something_else_after_definer_stays() {
        for name in ["`a`x", "`a`@b"] {
            let dump = format!("DELIMITER ;;\nCREATE DEFINER={name} PROCEDURE p() SELECT 1 ;;\nDELIMITER ;\n");
            check_at_every_cut(&dump, &dump);
        }
    }

    #[test]
    fn only_the_definer_of_the_routine_goes() {
        let dump = r#"INSERT INTO notes VALUES ("CREATE DEFINER=`reporting` PROCEDURE p()",'DEFINER="a"@"b"');
-- CREATE DEFINER="a"@"b" FUNCTION f()
/* CREATE DEFINER=`reporting` PROCEDURE p() */
/*!50003 SET sql_mode = 'ANSI_QUOTES' */ ;
DELIMITER ;;
CREATE DEFINER="a"@"b" PROCEDURE p()
BEGIN
  SET @note = 'a line ending in ;;
CREATE DEFINER=`reporting` PROCEDURE p()
and another line';
  SET @note = 'CREATE DEFINER="a"@"b" PROCEDURE p()';
END ;;
DELIMITER ;
"#;
        check_at_every_cut(dump, &dump.replace("\nCREATE DEFINER=\"a\"@\"b\"", "\nCREATE "));
    }

    #[test]
    fn a_test_counts_the_tables_and_runs_no_event() {
        let (tried, whole, tables) = through(Script::try_out, DUMP);
        assert!(whole);
        assert_eq!(tables, 1);
        assert!(!tried.contains("EVENT") && !tried.contains("tick'"));
        let event = DUMP.find("/*!50106 CREATE").unwrap()..DUMP.find("/*!50003 SET time_zone             = @").unwrap();
        let expected = DUMP
            .replace(&DUMP[event], "")
            .replace("/*!50106 DROP EVENT IF EXISTS `tick` */;\n", "");
        assert_eq!(tried, expected);
    }

    #[test]
    fn only_the_last_line_says_that_a_dump_is_whole() {
        let whole = |text: &str| through(Script::keep, text).1;
        assert!(whole("-- Dump completed on 2026-12-24  5:00:01"));
        assert!(whole("-- Dump completed\n\n"));
        for cut in [
            "",
            "\n",
            "-- Dump comp",
            "-- Dump completed\nINSERT",
            "x -- Dump completed\n",
        ] {
            assert!(!whole(cut), "{cut:?}");
        }
        assert!(!whole("DELIMITER ;;\nCREATE PROCEDURE a()\n-- Dump completed\n"));
        // The end can come at any byte.
        let end = DUMP.find("-- Dump completed on").unwrap() + "-- Dump completed".len();
        for cut in (0..DUMP.len()).step_by(3) {
            assert_eq!(whole(&DUMP[..cut]), cut >= end, "{cut}");
        }
    }

    #[test]
    fn a_very_long_row_passes_without_being_held() {
        let row = format!("INSERT INTO `a` VALUES ('{}');\n", "x".repeat(3_000_000));
        let mut script = Script::keep(Vec::new());
        for piece in row.as_bytes().chunks(64 * 1024) {
            script.write_all(piece).unwrap();
            assert!(script.start.capacity() <= 2 * START);
        }
        assert!(script.out == row.as_bytes());
    }

    #[test]
    fn a_dump_says_which_mysql_it_is_from() {
        use DatabaseKind::{Mariadb, Mysql};
        assert_eq!(release(Mysql, DUMP.as_bytes()).as_deref(), Some("9.7.4"));
        assert_eq!(
            release(Mysql, DUMP.replace("9.7.4\n", "8.4.13-log\n").as_bytes()).as_deref(),
            Some("8.4.13")
        );
        for other in [
            "",
            "PGDMP",
            "-- MySQL dump 10.13\n",
            &DUMP.replace("9.7.4\n", "12.3.1-MariaDB\n"),
            &DUMP[1..],
        ] {
            assert_eq!(release(Mysql, other.as_bytes()), None);
            assert_eq!(release(Mariadb, other.as_bytes()), None);
        }
        for bad in ["", "9", "9.7.4.1", "a.b", "9..7", "99999.1"] {
            assert_eq!(version(Mysql, bad), None, "{bad}");
            assert_eq!(version(Mariadb, &format!("{bad}-MariaDB")), None, "{bad}");
        }
        let mariadb = "/*M!999999\\- enable the sandbox mode */ \n-- MariaDB dump 10.20-12.3.4-MariaDB, for \
             debian-linux-gnu (x86_64)\n--\n-- Server version\t12.3.4-MariaDB-ubu2404\n";
        assert_eq!(release(Mariadb, mariadb.as_bytes()).as_deref(), Some("12.3.4"));
        assert_eq!(release(Mysql, mariadb.as_bytes()), None);
        assert_eq!(release(Mariadb, DUMP.as_bytes()), None);
        assert!(main_version("9.7.4") > main_version("8.4.13"));
        assert_eq!(main_version("8.4.13"), main_version("8.4.2"));
        assert!(main_version("8.10.0") > main_version("8.4.0"));
    }
}
