//! `visitors apply`: what visitors get who come to this server but not to a site. The web server's own
//! check runs first, and then this visits the server like a stranger. When one of the two fails, the
//! files of before are back, and the web server has loaded them.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use sokmo_engine::visitors::{self, Answer, Question, SiteAnswer, Visitors};
use sokmo_engine::{SiteTarget, WebServer};

use crate::host::Host;
use crate::registry::{self, Record};
use crate::system;

/// The request as it was applied last.
pub const STATE: &str = "/var/lib/sokmo/visitors.json";
/// The panel's own file for Caddy, and the line with which it takes ours in.
const PANEL_SITE: &str = "/etc/caddy/sites/sokmo-panel.caddy";
const PANEL_IMPORT: &str = "import /etc/caddy/visitors/*.caddy";
const ANSWER: Duration = Duration::from_secs(3);
/// The old processes of a web server may take a visitor for a moment after a reload.
const TRIES: u32 = 20;
/// Nobody can have these: they are for documentation, and `invalid` is no domain.
const STRANGERS: [(Question, &str); 2] = [
    (Question::Address, "192.0.2.1"),
    (Question::Domain, "visitor.sokmo-check.invalid"),
];

pub fn apply(host: &impl Host, visitors: &Visitors, records: &[Record], panel: Option<u16>) -> Result<()> {
    let mut loaded = false;
    write(host, visitors, records, panel, || {
        loaded = true;
        visit(host, visitors).map_err(|error| anyhow!("{error} The answers of before are back."))?;
        save(host, visitors)
    })?;
    // Matching files skip the reload, but the note may still be missing. Then nobody has seen these answers work.
    if !loaded {
        if state(host).ok().flatten().unwrap_or_default() != *visitors {
            visit(host, visitors)?;
        }
        save(host, visitors)?;
    }
    Ok(())
}

fn save(host: &impl Host, visitors: &Visitors) -> Result<()> {
    let note = if *visitors == Visitors::default() {
        None
    } else {
        Some(serde_json::to_vec(visitors)?)
    };
    let before = host.config(STATE)?.map(String::into_bytes);
    let put = |note: Option<&[u8]>| match note {
        Some(note) => host.save(STATE, note),
        None => host.install(STATE, None),
    };
    put(note.as_deref()).inspect_err(|_| {
        // The new note can be in place although its save failed, and `refresh` would follow it.
        if let Err(error) = put(before.as_deref()) {
            eprintln!("Could not put {STATE} back: {error:#}");
        }
    })
}

fn state(host: &impl Host) -> Result<Option<Visitors>> {
    host.config(STATE)?
        .map(|text| serde_json::from_str(&text).context("Damaged answers for visitors without a site"))
        .transpose()
}

/// After a change of this site's file, or of the agent with `None`.
pub fn refresh(host: &impl Host, records: &[Record], panel: Option<u16>, site: Option<u64>) -> Result<()> {
    match state(host)? {
        Some(visitors) if site.is_none_or(|id| visitors.shows(id)) => write(host, &visitors, records, panel, || Ok(())),
        _ => Ok(()),
    }
}

/// After a change of this site is saved. That is done, whatever happens here.
pub fn follow(host: &impl Host, site: u64) {
    let refreshed = || {
        if let Some(visitors) = state(host)?.filter(|v| v.shows(site)) {
            let records = shown(host, &visitors)?;
            write(host, &visitors, &records, registry::panel_port()?, || Ok(()))?;
        }
        Ok::<_, anyhow::Error>(())
    };
    if let Err(error) = refreshed() {
        eprintln!("Cannot renew what visitors without a site get: {error:#}");
    }
}

/// Check the sites that still answer before stopping anything on the site that goes.
pub struct Replacement {
    visitors: Visitors,
    records: Vec<Record>,
}

pub fn after_removal(host: &impl Host, site: u64) -> Result<Option<Replacement>> {
    let Some(current) = state(host)?.filter(|v| v.shows(site)) else {
        return Ok(None);
    };
    let visitors = current.without(site);
    let records = shown(host, &visitors)?;
    // Writing the page refuses such a site. That has to be known before anything stops.
    for id in records.iter().map(|record| record.site.id) {
        ensure!(!host.exists(&registry::removing(id))?, "Site {id} is being removed");
    }
    Ok(Some(Replacement { visitors, records }))
}

impl Replacement {
    pub fn install(self, host: &impl Host, panel: Option<u16>) -> Result<()> {
        write(host, &self.visitors, &self.records, panel, || Ok(()))?;
        save(host, &self.visitors)
    }
}

pub fn shown(host: &impl Host, visitors: &Visitors) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    for question in Question::ALL {
        if let Some(Answer::Site { id }) = visitors.answer(question)
            && !records.iter().any(|r: &Record| r.site.id == *id)
        {
            records.push(registry::one(host, *id)?.context(visitors::VisitorsError::Site)?);
        }
    }
    Ok(records)
}

fn write(
    host: &impl Host,
    visitors: &Visitors,
    records: &[Record],
    panel: Option<u16>,
    after_load: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let web_server = system::web_server(host)?;
    if panel.is_some() && web_server == WebServer::Caddy {
        let panel_site = host.config(PANEL_SITE)?.unwrap_or_default();
        ensure!(
            panel_site.lines().any(|line| line.trim() == PANEL_IMPORT),
            "Sokmo itself runs on this server, and its files are older than this. Update Sokmo first."
        );
    }
    let shown: Vec<(SiteTarget, String)> = records
        .iter()
        .filter(|record| visitors.shows(record.site.id))
        .map(|record| {
            let id = record.site.id;
            ensure!(!host.exists(&registry::removing(id))?, "Site {id} is being removed");
            let site = record.site.target()?;
            let file = registry::render(host, &site)?.site.contents;
            Ok((site, file))
        })
        .collect::<Result<_>>()?;
    let answer = |id| {
        let (site, file) = shown.iter().find(|(site, _)| site.id == id)?;
        Some(SiteAnswer { site, file })
    };
    let files = visitors::files(web_server, visitors, answer, panel)?;
    for (path, content) in &files {
        let (folder, _) = path.rsplit_once('/').context("missing folder")?;
        if content.is_some() {
            host.folder(folder)?;
        }
    }

    let files = files.iter().map(|(path, content)| (path.as_str(), content.as_deref()));
    system::change_web_server(host, web_server, files, after_load)
}

/// Asks this server the way a stranger does, and compares.
fn visit(host: &impl Host, visitors: &Visitors) -> Result<()> {
    for (question, name) in STRANGERS {
        let Some(answer) = visitors.answer(question) else {
            continue;
        };
        let mut last = String::new();
        let mut right = false;
        for _ in 0..TRIES {
            let status = host.web_page(80, name, "/", ANSWER).ok();
            right = match answer {
                Answer::Page { .. } => status == Some(404),
                Answer::Send { .. } => status == Some(302),
                Answer::Nothing => status.is_none(),
                // Whether the app works is another matter.
                Answer::Site { .. } => true,
            };
            if right {
                break;
            }
            last = status.map_or_else(|| "no answer".into(), |status| format!("HTTP {status}"));
            std::thread::sleep(host.session_poll_interval());
        }
        if !right {
            bail!("A test visitor got {last} for the question {:?}.", question.as_str());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use sokmo_engine::visitors::OwnPage;

    use super::*;
    use crate::tests::spec;

    /// Files, the calls, and a web server that gives every stranger the same status.
    #[derive(Default)]
    struct Fake {
        files: RefCell<BTreeMap<String, String>>,
        calls: RefCell<Vec<String>>,
        reject: Cell<&'static str>,
        gives: Cell<Option<u16>>,
    }

    impl Host for Fake {
        fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
            let call = format!("{} {}", program.rsplit('/').next().unwrap(), args.join(" "));
            self.calls.borrow_mut().push(call.clone());
            ensure!(
                self.reject.get().is_empty() || !call.contains(self.reject.get()),
                "rejected"
            );
            Ok(String::new())
        }
        fn check_directory(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn exists(&self, path: &str) -> Result<bool> {
            Ok(self.files.borrow().contains_key(path))
        }
        fn config(&self, path: &str) -> Result<Option<String>> {
            Ok(self.files.borrow().get(path).cloned())
        }
        fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
            match content {
                Some(text) => self.files.borrow_mut().insert(path.into(), text.into()),
                None => self.files.borrow_mut().remove(path),
            };
            Ok(())
        }
        fn save(&self, path: &str, data: &[u8]) -> Result<()> {
            self.install(path, Some(std::str::from_utf8(data)?))?;
            ensure!(path != self.reject.get(), "could not sync the folder of {path}");
            Ok(())
        }
        fn web_page(&self, port: u16, _: &str, _: &str, _: Duration) -> Result<u16> {
            assert_eq!(port, 80);
            self.gives.get().context("closed")
        }
        fn session_poll_interval(&self) -> Duration {
            Duration::ZERO
        }
    }

    fn record(id: u64) -> Record {
        Record {
            site: spec(id),
            user: format!("site_{id}"),
            uid: 1234,
            installed: Default::default(),
            coming: Default::default(),
            asleep: false,
        }
    }

    fn page(title: &str) -> Visitors {
        Visitors {
            address: None,
            domain: Some(Answer::Page {
                own: Some(OwnPage {
                    title: title.into(),
                    text: String::new(),
                    logo: None,
                }),
            }),
        }
    }

    const CADDY: &str = "/etc/caddy/sites/_visitors.caddy";
    const PAGE: &str = "/var/lib/sokmo-visitors/domain.html";

    #[test]
    fn an_answer_is_checked_loaded_and_tried_before_it_counts() {
        let host = Fake::default();
        host.gives.set(Some(404));
        apply(&host, &page("First"), &[], None).unwrap();
        assert!(host.config(PAGE).unwrap().unwrap().contains("First"));
        assert!(host.config(CADDY).unwrap().is_some());
        assert_eq!(state(&host).unwrap(), Some(page("First")));
        assert_eq!(
            *host.calls.borrow(),
            [
                "install -d -m 0755 /var/lib/sokmo-visitors",
                "install -d -m 0755 /etc/caddy/sites",
                "caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile",
                "systemctl reload caddy",
            ]
        );

        // Nothing changes on the server, so nothing is loaded again.
        host.calls.borrow_mut().clear();
        refresh(&host, &[], None, None).unwrap();
        assert!(!host.calls.borrow().iter().any(|call| call.starts_with("systemctl")));

        // Today's answer again, as before Sokmo asked.
        apply(&host, &Visitors::default(), &[], None).unwrap();
        assert!(host.files.borrow().is_empty(), "{:?}", host.files.borrow().keys());
    }

    #[test]
    fn a_failure_brings_the_answers_of_before_back() {
        for (reject, gives, reloads) in [
            ("validate", Some(404), 0),
            ("reload", Some(404), 1),
            ("", Some(308), 2),
            (STATE, Some(404), 2),
        ] {
            let host = Fake::default();
            host.gives.set(Some(404));
            apply(&host, &page("Before"), &[], None).unwrap();
            let before = host.files.borrow().clone();
            host.calls.borrow_mut().clear();
            host.reject.set(reject);
            host.gives.set(gives);
            assert!(apply(&host, &page("After"), &[], None).is_err());
            assert_eq!(*host.files.borrow(), before, "{reject}");
            let calls = host.calls.borrow();
            let count = calls.iter().filter(|call| call.starts_with("systemctl reload")).count();
            assert_eq!(count, reloads, "{reject}: the web server has what the files say");
        }
    }

    #[test]
    fn matching_files_still_get_their_missing_note_without_a_reload() {
        let host = Fake::default();
        host.gives.set(Some(404));
        let visitors = page("Before");
        apply(&host, &visitors, &[], None).unwrap();
        host.install(STATE, None).unwrap();
        host.calls.borrow_mut().clear();

        apply(&host, &visitors, &[], None).unwrap();
        assert_eq!(state(&host).unwrap(), Some(visitors));
        assert!(!host.calls.borrow().iter().any(|call| call.starts_with("systemctl")));
    }

    #[test]
    fn files_that_nobody_saw_work_are_visited_again_at_every_try() {
        let host = Fake::default();
        host.gives.set(Some(404));
        apply(&host, &page("Shown"), &[], None).unwrap();
        // As after a cut-off before the visit: the files are here, and the note is not.
        host.install(STATE, None).unwrap();
        host.install("/var/lib/sokmo/web-server-loading", Some("")).unwrap();
        host.gives.set(Some(308));
        for _ in 0..3 {
            assert!(apply(&host, &page("Shown"), &[], None).is_err());
            assert_eq!(state(&host).unwrap(), None);
        }
        host.gives.set(Some(404));
        apply(&host, &page("Shown"), &[], None).unwrap();
        assert_eq!(state(&host).unwrap(), Some(page("Shown")));
    }

    #[test]
    fn no_answer_must_really_be_none() {
        let host = Fake::default();
        let nothing = Visitors {
            address: Some(Answer::Nothing),
            domain: None,
        };
        host.gives.set(Some(200));
        assert!(apply(&host, &nothing, &[], None).is_err());
        host.gives.set(None);
        apply(&host, &nothing, &[], None).unwrap();
    }

    #[test]
    fn a_site_answers_follows_its_changes_and_leaves_the_standard_page() {
        for (web_server, file) in [
            (WebServer::Caddy, CADDY),
            (WebServer::Nginx, "/etc/nginx/sites/_visitors.conf"),
        ] {
            let host = Fake::default();
            host.save(
                "/var/lib/sokmo/web_server.json",
                &serde_json::to_vec(&web_server).unwrap(),
            )
            .unwrap();
            let site = |id| Visitors {
                address: None,
                domain: Some(Answer::Site { id }),
            };
            let mut records = [record(1), record(2)];
            assert!(apply(&host, &site(3), &records, None).is_err(), "not on this server");
            apply(&host, &site(1), &records, None).unwrap();
            let text = || host.config(file).unwrap().unwrap();
            assert!(text().contains("Host app1.example.com"));

            records[0].site.domain = "new.example.com".into();
            refresh(&host, &records, None, Some(2)).unwrap();
            assert!(text().contains("Host app1.example.com"), "another site changed");
            refresh(&host, &records, None, Some(1)).unwrap();
            assert!(text().contains("Host new.example.com"));

            let both = Visitors {
                address: Some(Answer::Site { id: 2 }),
                ..site(1)
            };
            apply(&host, &both, &records, None).unwrap();
            records[1].site.domain = "second.example.com".into();
            for record in &records {
                record.save(&host).unwrap();
            }
            follow(&host, 2);
            assert!(text().contains("Host new.example.com") && text().contains("Host second.example.com"));

            after_removal(&host, 1).unwrap().unwrap().install(&host, None).unwrap();
            assert!(!text().contains("app-1") && !text().contains("8101"), "{}", text());
            let left = state(&host).unwrap().unwrap();
            assert_eq!(left.domain, Some(Answer::Page { own: None }));
            assert_eq!(left.address, Some(Answer::Site { id: 2 }));
        }
    }

    #[test]
    fn beside_an_older_panel_nothing_is_written() {
        let host = Fake::default();
        host.gives.set(Some(404));
        host.install(PANEL_SITE, Some("http:// {\n}\n")).unwrap();
        let error = apply(&host, &page("a"), &[], Some(8000)).unwrap_err();
        assert!(error.to_string().contains("Update Sokmo first"), "{error}");
        assert_eq!(host.files.borrow().len(), 1);

        host.install(PANEL_SITE, Some("http:// {\n\timport /etc/caddy/visitors/*.caddy\n}\n"))
            .unwrap();
        apply(&host, &page("a"), &[], Some(8000)).unwrap();
        assert!(
            host.config(CADDY).unwrap().is_none(),
            "Caddy takes one block for http://"
        );
        assert!(host.config("/etc/caddy/visitors/answers.caddy").unwrap().is_some());
        // The installer writes the line that this looks for.
        assert!(include_str!("../../../ops/install.sh").contains(&format!("\t{PANEL_IMPORT}\n")));
    }
}
