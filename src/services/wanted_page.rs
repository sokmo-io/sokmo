//! The page that somebody asked for before the panel wanted a second factor from them.

use laravel::http::Request;
use laravel::prelude::*;

/// The person and the page. Another person can sign in to the same browser afterwards.
const WANTED: &str = "second_factor_wanted";

/// Where the step goes when nobody asked for a page, as right after the first account.
const START: &str = "/";

/// An app that asks to be connected sends its own address along, which alone can have 2,048 characters.
const LONGEST: usize = 8000;

/// Only a page that a person opened: a form that was sent is not sent again, and what a page loads by itself
/// is no page.
pub fn remember(request: &Request, user: u64) -> laravel::Result<()> {
    let shows_a_page = request
        .header("accept")
        .is_some_and(|kinds| kinds.contains("text/html"));
    if *request.method() != http::Method::GET || !shows_a_page || request.prefetch() {
        return Ok(());
    }
    let page = request.uri().path_and_query().map_or(START, |page| page.as_str());
    // The logo leads to the start, and must not replace the page they came for.
    if page != START && stays_here(page) {
        request.session()?.put(WANTED, (user, page));
    }
    Ok(())
}

fn look(session: &Session, user: u64) -> String {
    session
        .get::<(u64, String)>(WANTED)
        .filter(|(who, page)| *who == user && stays_here(page))
        .map_or_else(|| START.to_owned(), |(_, page)| page)
}

/// Notes that the step is open, so that whoever finishes it goes on from there.
pub fn wait(session: &Session, user: u64) -> String {
    let page = look(session, user);
    session.put(WANTED, (user, &page));
    page
}

/// The page to go on to, once.
pub fn take(session: &Session, user: u64) -> Option<String> {
    let (who, page) = session.pull::<(u64, String)>(WANTED)?;
    (who == user && stays_here(&page)).then_some(page)
}

/// Browsers read `//name` and `/\\name` as another site.
fn stays_here(page: &str) -> bool {
    page.len() <= LONGEST && page.starts_with('/') && !page.starts_with("//") && !page.contains('\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_of_the_panel_stay_here() {
        for page in ["/", "/github?organization=acme", "/sites/1/backups"] {
            assert!(stays_here(page), "{page}");
        }
        let long = format!("/{}", "a".repeat(LONGEST));
        for page in [
            "",
            "//example.com",
            "/\\example.com",
            "https://example.com",
            "sites",
            long.as_str(),
        ] {
            assert!(!stays_here(page), "{page}");
        }
    }
}
