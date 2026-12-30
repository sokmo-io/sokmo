//! Compares `docs/agent-commands.md` with the commands of this agent. The commands come from the patterns that `main`
//! and the functions it hands over to match on, and the operations and kinds of jobs from what serde accepts.

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use sokmo_engine::agent::RemoteDatabase;
use sokmo_engine::job::JobWork;

const PAGE: &str = include_str!("../../../docs/agent-commands.md");

/// A part of a pattern.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// One of these words.
    Word(Vec<String>),
    /// A name or `_`.
    Any,
    /// `..`
    Rest,
}

/// The end of the string literal that begins at `from`.
fn string_end(code: &str, from: usize) -> usize {
    let bytes = code.as_bytes();
    let mut at = from + 1;
    while bytes[at] != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    at
}

fn without_comments(code: &str) -> String {
    let bytes = code.as_bytes();
    let (mut kept, mut from, mut at) = (String::new(), 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => at = string_end(code, at),
            // A character such as '"' or '{'.
            b'\'' if bytes.get(at + 2) == Some(&b'\'') => {
                kept += &code[from..at];
                at += 2;
                from = at + 1;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                kept += &code[from..at];
                at += code[at..].find('\n').unwrap_or(code.len() - at);
                from = at;
            }
            _ => {}
        }
        at += 1;
    }
    kept + &code[from..]
}

/// Where the bracket that opens at `from` closes.
fn closing(code: &str, from: usize) -> usize {
    let (mut depth, mut at) = (0, from);
    loop {
        match code.as_bytes()[at] {
            b'"' => at = string_end(code, at),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return at;
        }
        at += 1;
    }
}

/// Splits at `mark` where no string or bracket is open.
fn split<'a>(code: &'a str, mark: &str) -> Vec<&'a str> {
    let (mut parts, mut from, mut at) = (Vec::new(), 0, 0);
    while at < code.len() {
        match code.as_bytes()[at] {
            b'"' => at = string_end(code, at),
            b'(' | b'[' | b'{' => at = closing(code, at),
            _ if code.as_bytes()[at..].starts_with(mark.as_bytes()) => {
                parts.push(&code[from..at]);
                at += mark.len();
                from = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&code[from..]);
    parts
}

fn words(code: &str) -> Vec<String> {
    code.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

/// What is between the brackets of `["site", "release" | "try", id, ..]`.
fn pattern(inside: &str) -> Vec<Part> {
    split(inside, ",")
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| match words(part) {
            words if !words.is_empty() => Part::Word(words),
            _ if part.ends_with("..") => Part::Rest,
            _ => Part::Any,
        })
        .collect()
}

/// The body of a function.
fn body<'a>(code: &'a str, name: &str) -> &'a str {
    let start = code
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("No function {name}"));
    let open = start + code[start..].find('{').unwrap();
    &code[open + 1..closing(code, open)]
}

/// The arms of each `match <what> {` in a function: the pattern with its guard, and what it does.
fn arms<'a>(code: &'a str, what: &str) -> Vec<(&'a str, &'a str)> {
    let start = format!("match {what} {{");
    let mut arms = Vec::new();
    for (at, _) in code.match_indices(&start) {
        // How much a command may read does not say that it is there.
        if ["let limit = ", "let data = "]
            .iter()
            .any(|size| code[..at].ends_with(size))
        {
            continue;
        }
        let open = at + start.len() - 1;
        let mut rest = &code[open + 1..closing(code, open)];
        loop {
            let head = split(rest, "=>")[0];
            if head.len() == rest.len() {
                break;
            }
            let does = rest[head.len() + 2..].trim_start();
            let end = if does.starts_with('{') {
                closing(does, 0) + 1
            } else {
                split(does, ",")[0].len()
            };
            arms.push((head.trim(), &does[..end]));
            rest = does[end..].trim_start().trim_start_matches(',').trim_start();
        }
    }
    arms
}

/// What `more @ ..` at the end of a pattern can be, when `scope` compares `more` itself.
fn with_rest(inside: &str, scope: &str) -> Vec<Vec<Part>> {
    let whole = pattern(inside);
    let Some((_, name)) = inside
        .trim_end()
        .strip_suffix("@ ..")
        .and_then(|start| start.trim_end().rsplit_once([' ', ',']))
    else {
        return vec![whole];
    };
    let start = &whole[..whole.len() - 1];
    let mut found = Vec::new();
    for (head, _) in arms(scope, name) {
        if let Some(rest) = head.strip_prefix('[') {
            found.push([start, &pattern(rest.strip_suffix(']').unwrap())].concat());
        }
    }
    // `match (*verb, more)`, with the verb as the first word.
    for (head, _) in arms(scope, &format!("(*verb, {name})")) {
        if let Some((verb, rest)) = head.strip_prefix('(').and_then(|pair| pair.split_once(", [")) {
            let verb = [Part::Word(words(verb))];
            found.push([&verb, &start[1..], &pattern(rest.strip_suffix("])").unwrap())].concat());
        }
    }
    if found.is_empty() { vec![whole] } else { found }
}

/// Every pattern that a function compares its arguments with, and what an arm does with it.
fn patterns(code: &str) -> Vec<(Vec<Part>, &str, &str)> {
    let mut found = Vec::new();
    for (head, does) in arms(code, "args") {
        for one in split(split(head, " if ")[0], "|") {
            if let Some(inside) = one.trim().strip_prefix('[') {
                for whole in with_rest(inside.strip_suffix(']').unwrap(), does) {
                    found.push((whole, head, does));
                }
            }
        }
    }
    for (before, after) in [("let [", " = args"), ("args == [", ""), (".eq([", "")] {
        for (at, _) in code.match_indices(before) {
            let open = at + before.len() - 1;
            let close = closing(code, open);
            if code[close + 1..].starts_with(after) {
                for whole in with_rest(&code[open + 1..close], &code[close..]) {
                    found.push((whole, "", ""));
                }
            }
        }
    }
    found
}

/// All that `main` knows, with what it hands over to the function of a module.
fn known(read: impl Fn(&str) -> String) -> Vec<Vec<Part>> {
    let mut known = Vec::new();
    let main = without_comments(&read("main"));
    // Those that do not run as root stand in a function of their own.
    let mut commands = patterns(body(&main, "as_a_user"));
    for function in [
        "main",
        "site_command<'a>",
        "server_command",
        "locked_command",
        "registry_command",
    ] {
        commands.extend(patterns(body(&main, function)));
    }
    for (command, _, does) in commands {
        let [Part::Word(first), Part::Rest] = &command[..] else {
            // `main` lists the forms of `journal` before it reads one.
            if command.last() != Some(&Part::Rest) || command[0] != Part::Word(vec!["journal".to_owned()]) {
                known.push(command);
            }
            continue;
        };
        // `return jobs::execute(rest, &data)`
        let call = does.trim_start_matches("return ").split('(').next().unwrap();
        let (module, function) = call
            .split_once("::")
            .unwrap_or_else(|| panic!("Who does {first:?}? {does}"));
        let code = without_comments(&read(module));
        let mut inner = patterns(body(&code, function));
        if body(&code, function).contains("execute_in(") {
            inner.extend(patterns(body(&code, "execute_in")));
        }
        assert!(!inner.is_empty(), "No command found in {call}");
        for (rest, head, _) in inner {
            // `clear` is for jobs alone.
            if first[0] == "build" && head.contains("Lane::Jobs") {
                continue;
            }
            known.push([vec![Part::Word(first.clone())], rest].concat());
        }
    }
    let open: Vec<_> = known.iter().filter(|one| one.last() == Some(&Part::Rest)).collect();
    assert!(open.is_empty(), "What can come at the end of these? {open:?}");
    // One entry for each word that is possible.
    let mut single = Vec::new();
    for command in known {
        let mut all = vec![Vec::new()];
        for part in command {
            let choices = match part {
                Part::Word(words) => words.into_iter().map(|word| Part::Word(vec![word])).collect(),
                other => vec![other],
            };
            all = all
                .iter()
                .flat_map(|start: &Vec<Part>| {
                    choices
                        .iter()
                        .map(|one| [&start[..], std::slice::from_ref(one)].concat())
                })
                .collect();
        }
        for one in all {
            if !single.contains(&one) {
                single.push(one);
            }
        }
    }
    single
}

fn source(module: &str) -> String {
    let path = format!("{}/src/{module}.rs", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The code in the first column of every table whose first column has this name.
fn column(page: &str, name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in page.lines() {
        let first = line.strip_prefix("| ").and_then(|line| line.split(" | ").next());
        match first {
            Some(first) if first == name => inside = true,
            Some(first) if inside => found.extend(first.split('`').skip(1).step_by(2).map(str::to_owned)),
            None if !line.starts_with('|') => inside = false,
            _ => {}
        }
    }
    found
}

/// `a [b]` is `a` and `a b`.
fn forms(command: &str) -> Vec<Vec<String>> {
    let Some(open) = command.find('[') else {
        return vec![command.split_whitespace().map(str::to_owned).collect()];
    };
    let close = closing(command, open);
    let (before, inside, after) = (&command[..open], &command[open + 1..close], &command[close + 1..]);
    let mut all = forms(&format!("{before}{after}"));
    all.extend(forms(&format!("{before}{inside}{after}")));
    all
}

fn fits(known: &[Part], command: &[String]) -> bool {
    match (known, command) {
        ([Part::Rest, ..], _) | ([], []) => true,
        ([Part::Word(words), known @ ..], [word, command @ ..]) => words.contains(word) && fits(known, command),
        ([Part::Any, known @ ..], [_, command @ ..]) => fits(known, command),
        _ => false,
    }
}

/// What is wrong with a page.
fn differences(known: &[Vec<Part>], page: &str) -> Vec<String> {
    let listed: Vec<_> = column(page, "Command").iter().flat_map(|one| forms(one)).collect();
    let missing = known
        .iter()
        .filter(|one| !listed.iter().any(|command| fits(one, command)))
        .map(|one| format!("not in the page: {one:?}"));
    let gone = listed
        .iter()
        .filter(|command| !known.iter().any(|one| fits(one, command)))
        .map(|command| format!("not in the code: {}", command.join(" ")));
    missing.chain(gone).collect()
}

/// The names that serde takes for a field, from what it says about another one.
fn names<T: DeserializeOwned>(field: &str) -> BTreeSet<String> {
    let error = serde_json::from_value::<T>(serde_json::json!({ field: "?" }))
        .err()
        .unwrap();
    let error = error.to_string();
    let (_, names) = error.split_once("expected one of ").expect(&error);
    names.split('`').skip(1).step_by(2).map(str::to_owned).collect()
}

fn listed(name: &str) -> BTreeSet<String> {
    let all = column(PAGE, name);
    let set: BTreeSet<_> = all.iter().cloned().collect();
    assert_eq!(all.len(), set.len(), "One is there twice: {all:?}");
    set
}

const ADVICE: &str = "docs/agent-commands.md has a row for each command. Read there what a row says.";

#[test]
fn the_page_has_every_command_and_no_other() {
    let differences = differences(&known(source), PAGE);
    assert!(differences.is_empty(), "{ADVICE}\n{}", differences.join("\n"));
}

#[test]
fn the_page_has_every_verb_for_a_unit() {
    let main = without_comments(&source("main"));
    let unit = body(&main, "unit");
    let mut verbs: BTreeSet<_> = arms(unit, "verb").iter().flat_map(|(head, _)| words(head)).collect();
    for (head, _) in arms(unit, "(verb, kind)") {
        for pair in split(split(head, " if ")[0], "|") {
            verbs.extend(words(split(pair.trim().trim_matches(['(', ')']), ",")[0]));
        }
    }
    let commands = column(PAGE, "Command");
    let named = commands
        .iter()
        .filter_map(|one| one.strip_prefix("unit <id> ")?.split(' ').next());
    assert_eq!(named.map(str::to_owned).collect::<BTreeSet<_>>(), verbs, "{ADVICE}");
}

#[test]
fn the_page_has_every_operation_and_every_kind_of_job() {
    assert_eq!(listed("Operation"), names::<RemoteDatabase>("operation"), "{ADVICE}");
    assert_eq!(listed("Kind"), names::<JobWork>("kind"), "{ADVICE}");
}

/// Otherwise a pattern in a new form could be left out without a word.
#[test]
fn a_change_of_either_side_is_seen() {
    let known_now = known(source);
    for command in [
        "site apply",
        "db expire",
        "build fetch",
        "php refresh",
        "job clear",
        "worker ended",
        "log",
        "log <name> <lines> json",
        "journal <id> <kind> <lines> follow",
        "build take",
    ] {
        let page: Vec<_> = PAGE
            .lines()
            .filter(|line| !line.starts_with(&format!("| `{command}")))
            .collect();
        assert!(!differences(&known_now, &page.join("\n")).is_empty(), "{command}");
    }
    for command in [
        "site forget <id>",
        "log <name> <lines> archive",
        "build take <id> <from>",
    ] {
        let page = format!("{PAGE}\n| Command | Called by |\n|---|---|\n| `{command}` | Panel |\n");
        assert_eq!(differences(&known_now, &page), [format!("not in the code: {command}")]);
    }
    // The limit for what it reads still names this one.
    let without = known(|name| {
        let code = source(name);
        let gone = code.replace("if args == [\"visitors\", \"apply\"]", "if false");
        assert!(name != "main" || gone != code);
        gone
    });
    assert_eq!(differences(&without, PAGE), ["not in the code: visitors apply"]);

    for (module, old, new) in [
        ("main", "[\"version\"] if", "[\"hello\"] => {}\n[\"version\"] if"),
        (
            "main",
            "| [\"site\", \"owner\" | \"keys\", id]",
            "| [\"site\", \"owner\" | \"keys\" | \"hello\", id]",
        ),
        (
            "main",
            "if args == [\"site\", \"apply\"]",
            "if args == [\"hello\"] {}\nif args == [\"site\", \"apply\"]",
        ),
        ("php", "[\"usage\"] =>", "[\"hello\", id] => {}\n[\"usage\"] =>"),
        (
            "jobs",
            "[\"finish\", id, result] if",
            "[\"hello\"] => {}\n[\"finish\", id, result] if",
        ),
    ] {
        let changed = known(|name| {
            let code = source(name);
            if name != module {
                return code;
            }
            assert!(code.contains(old), "{module}: {old}");
            code.replacen(old, new, 1)
        });
        let seen = differences(&changed, PAGE);
        assert!(
            !seen.is_empty() && seen.iter().all(|one| one.contains("hello")),
            "{new}: {seen:?}"
        );
    }
}
