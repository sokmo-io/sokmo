//! What visitors get who come to a server but not to one of its sites: somebody opens the IP address,
//! or a domain points here that no site has. See `docs/decisions/0031-visitors-without-a-site.md`.
//!
//! The panel sends a [`Visitors`] to `sokmo-agent visitors apply`. A question without an answer keeps
//! what the web server did before Sokmo asked it: a redirect to `https://`.
//!
//! Titles, texts and addresses come from people. [`Visitors::validate`] lets only what is safe in the
//! files of both web servers through, and [`page`] escapes the rest.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::target::SiteTarget;

/// The first agent with this.
pub const VISITORS_AGENT: (u64, u64, u64) = (0, 15, 0);
/// Where the short pages are. Every program on the server may read them, as every visitor may.
pub const PAGES: &str = "/var/lib/sokmo-visitors";
/// The largest request: two pages, each with a logo.
pub const REQUEST_LIMIT: usize = 1024 * 1024;
/// The largest logo, in bytes.
pub const LOGO_LIMIT: usize = 256 * 1024;
/// The longest title and text, in characters.
pub const TITLE_LIMIT: usize = 80;
/// See [`TITLE_LIMIT`].
pub const TEXT_LIMIT: usize = 400;
/// The longest address that visitors are sent to.
pub const ADDRESS_LIMIT: usize = 500;

/// Both questions with their answers.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Visitors {
    /// Somebody opens the IP address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<Answer>,
    /// A domain points here, and no site has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<Answer>,
}

/// One of the two questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Question {
    /// Somebody opens the IP address.
    Address,
    /// A domain points here, and no site has it.
    Domain,
}

impl Question {
    /// Both.
    pub const ALL: [Self; 2] = [Self::Address, Self::Domain];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Domain => "domain",
        }
    }

    /// The title and text of the standard page. They say nothing about whose server it is.
    pub fn standard(self) -> (&'static str, &'static str) {
        match self {
            Self::Address => (
                "There is no site at this address",
                "Check the address, or try again later.",
            ),
            Self::Domain => (
                "No site here yet",
                "This domain points to this server, but it is not connected to a site yet.",
            ),
        }
    }

    /// Where its short page is.
    pub fn page_path(self) -> String {
        format!("{PAGES}/{}.html", self.as_str())
    }
}

/// What such a visitor gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "lowercase", deny_unknown_fields)]
pub enum Answer {
    /// A short page. Without `own` it is the standard one.
    Page {
        /// The owner's words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own: Option<OwnPage>,
    },
    /// One of the sites on this server.
    Site {
        /// Its ID in the panel.
        id: u64,
    },
    /// Another address, always the same one. The path that the visitor asked for stays behind.
    Send {
        /// Such as `https://www.example.com/`. See [`parse_address`].
        to: String,
    },
    /// The connection closes.
    Nothing,
}

/// The owner's own short page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnPage {
    /// One line.
    pub title: String,
    /// It may be empty, and may have more than one line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// A PNG in base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
}

/// Why an answer cannot be used. The panel shows it beside the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VisitorsError {
    /// Not an address on the web.
    #[error("Type a web address, such as https://www.example.com")]
    Address,
    /// Longer than [`ADDRESS_LIMIT`].
    #[error("This address is too long. Use at most {ADDRESS_LIMIT} characters")]
    AddressLength,
    /// It has a user name or a password in it.
    #[error("Leave the user name and password out of the address")]
    AddressLogin,
    /// An IP address could be this server, and visitors would go round in circles.
    #[error("Use a domain and not an IP address")]
    AddressIp,
    /// A page without a title, or one that is too long or has more than one line.
    #[error("Type a title of 1 to {TITLE_LIMIT} characters on one line")]
    Title,
    /// Longer than [`TEXT_LIMIT`], or with control characters.
    #[error("Type a text of at most {TEXT_LIMIT} characters")]
    Text,
    /// Not a PNG, or larger than [`LOGO_LIMIT`].
    #[error("The logo is not a PNG picture of at most 256 KiB")]
    Logo,
    /// The site is not on this server.
    #[error("The site for these visitors is not on this server")]
    Site,
    /// The site's file has another form than the code here expects.
    #[error("The web server's file of this site cannot be used for these visitors")]
    SiteFile,
}

impl Visitors {
    /// The answer to a question.
    pub fn answer(&self, question: Question) -> Option<&Answer> {
        match question {
            Question::Address => self.address.as_ref(),
            Question::Domain => self.domain.as_ref(),
        }
    }

    /// Whether this site answers one of the two questions.
    pub fn shows(&self, id: u64) -> bool {
        Question::ALL
            .into_iter()
            .any(|question| matches!(self.answer(question), Some(Answer::Site { id: site }) if *site == id))
    }

    /// The same, with the standard page in place of this site. For a site that is no longer there.
    pub fn without(mut self, id: u64) -> Self {
        for answer in [&mut self.address, &mut self.domain].into_iter().flatten() {
            if matches!(answer, Answer::Site { id: site } if *site == id) {
                *answer = Answer::Page { own: None };
            }
        }
        self
    }

    /// Checks every answer. An address must already have the form that [`parse_address`] gives it.
    pub fn validate(&self) -> Result<(), VisitorsError> {
        for answer in [&self.address, &self.domain].into_iter().flatten() {
            match answer {
                Answer::Page { own } => own.as_ref().map_or(Ok(()), OwnPage::validate)?,
                Answer::Send { to } if parse_address(to)? != *to => return Err(VisitorsError::Address),
                Answer::Send { .. } | Answer::Site { .. } | Answer::Nothing => {}
            }
        }
        Ok(())
    }
}

impl OwnPage {
    /// Checks the title, the text and the logo.
    pub fn validate(&self) -> Result<(), VisitorsError> {
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > TITLE_LIMIT || title.chars().any(char::is_control) {
            return Err(VisitorsError::Title);
        }
        if self.text.chars().count() > TEXT_LIMIT || self.text.chars().any(|c| c.is_control() && c != '\n') {
            return Err(VisitorsError::Text);
        }
        match &self.logo {
            Some(logo) if !is_png(logo) => Err(VisitorsError::Logo),
            _ => Ok(()),
        }
    }
}

/// The first bytes of every PNG in base64, and only characters that base64 has.
fn is_png(logo: &str) -> bool {
    logo.starts_with("iVBORw0KGgo")
        && logo.len() <= LOGO_LIMIT.div_ceil(3) * 4
        && logo
            .trim_end_matches('=')
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

/// An address for [`Answer::Send`] in the one form that goes to a server. `www.example.com` becomes
/// `https://www.example.com/`. Characters that mean something in the file of a web server are encoded.
pub fn parse_address(text: &str) -> Result<String, VisitorsError> {
    let text = text.trim();
    if text.len() > ADDRESS_LIMIT {
        return Err(VisitorsError::AddressLength);
    }
    if text.is_empty() || text.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err(VisitorsError::Address);
    }
    let url = if text.contains("://") {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    }
    .map_err(|_| VisitorsError::Address)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(VisitorsError::Address);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(VisitorsError::AddressLogin);
    }
    match url.host() {
        Some(Host::Domain(name)) if crate::target::validate_domain(name).is_ok() => {}
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => return Err(VisitorsError::AddressIp),
        _ => return Err(VisitorsError::Address),
    }
    let mut safe = String::with_capacity(url.as_str().len());
    for c in url.as_str().chars() {
        match c {
            // The rest of ASCII that a URL can have, without `$ { } \ " ' `` ` `` | ^ < >`.
            'a'..='z' | 'A'..='Z' | '0'..='9' => safe.push(c),
            _ if "-._~:/?#[]@!&()*+,;=%".contains(c) => safe.push(c),
            _ if c.is_ascii_graphic() => safe.push_str(&format!("%{:02X}", c as u32)),
            _ => return Err(VisitorsError::Address),
        }
    }
    if safe.len() > ADDRESS_LIMIT {
        return Err(VisitorsError::AddressLength);
    }
    Ok(safe)
}

/// The host name in an address of [`parse_address`].
pub fn address_host(to: &str) -> Option<String> {
    Url::parse(to).ok()?.host_str().map(str::to_owned)
}

/// Whether what a visitor typed is an IP address and not a name.
pub fn is_ip(host: &str) -> bool {
    host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
}

/// A visitor's browser may load nothing but the logo inside the page, run nothing, and show the page in
/// no other site. The hash is of [`STYLE`].
pub const SECURITY_POLICY: &str = "default-src 'none'; img-src data:; \
    style-src 'sha256-abnegmHMaiPGsYkagqujYFuaiPgLR4an8IdzEAsJ25E='; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// The page's only style. Its colours follow the visitor's system.
pub const STYLE: &str = ":root{color-scheme:light dark;--bg:#fff;--fg:#17191d;--mu:#5d6470;--ic:#f1f2f4}\
@media (prefers-color-scheme:dark){:root{--bg:#0f1012;--fg:#eceef1;--mu:#a0a6b1;--ic:#1d1f23}}\
*{box-sizing:border-box;margin:0}\
body{min-height:100vh;min-height:100dvh;display:grid;place-items:center;padding:32px 24px;\
background:var(--bg);color:var(--fg);font:400 17px/1.55 system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif}\
main{max-width:30rem;text-align:center;overflow-wrap:anywhere}\
.i{display:grid;place-items:center;width:64px;height:64px;margin:0 auto 24px;border-radius:50%;\
background:var(--ic);color:var(--mu)}\
.l{display:block;max-width:100%;height:56px;object-fit:contain;margin:0 auto 24px}\
h1{font-size:clamp(1.5rem,1.2rem + 1.4vw,2rem);line-height:1.25;letter-spacing:-.02em;font-weight:650;\
text-wrap:balance}\
p{margin-top:10px;color:var(--mu);text-wrap:balance;white-space:pre-line}";

const ICON: &str = "<span class=\"i\"><svg viewBox=\"0 0 16 16\" width=\"26\" height=\"26\" fill=\"none\" \
stroke=\"currentColor\" stroke-width=\"1.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" \
aria-hidden=\"true\"><path d=\"M3 3.5a2 2 0 0 1 2-2h4L13 5.5v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z\"/>\
<path d=\"M9 1.75V5.5h3.75M5.75 8.5h4.5M5.75 11h3\"/></svg></span>";

/// The short page: one file that loads nothing. It names neither Sokmo nor a site nor the owner, unless
/// the owner's own words do.
pub fn page(question: Question, own: Option<&OwnPage>) -> String {
    let (title, text) = own.map_or(question.standard(), |own| (own.title.trim(), own.text.trim()));
    let title = escape(title);
    let text = match text {
        "" => String::new(),
        text => format!("<p dir=\"auto\">{}</p>", escape(text)),
    };
    let logo = own.and_then(|own| own.logo.as_deref()).filter(|logo| is_png(logo));
    let picture = match logo {
        Some(logo) => format!("<img class=\"l\" alt=\"\" src=\"data:image/png;base64,{logo}\">"),
        None => ICON.to_owned(),
    };
    // The owner's words can be in any language.
    let language = if own.is_none() { " lang=\"en\"" } else { "" };
    format!(
        "<!doctype html>\n<html{language}><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex\"><title>{title}</title><style>{STYLE}</style></head>\
         <body><main>{picture}<h1 dir=\"auto\">{title}</h1>{text}</main></body></html>\n"
    )
}

fn escape(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            _ => safe.push(c),
        }
    }
    safe
}

/// A site that answers a question.
#[derive(Debug, Clone, Copy)]
pub struct SiteAnswer<'a> {
    /// The site.
    pub site: &'a SiteTarget,
    /// The web server's file for it, as installed.
    pub file: &'a str,
}

/// An answer with everything a web server needs for it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Reply<'a> {
    Page,
    Site(SiteAnswer<'a>),
    Send { to: &'a str },
    Nothing,
}

/// The files for the server, each with its content, or without one when it has to go. The web server's
/// own file is the last. `site` finds a site of this server, and `panel` is the port of a panel that
/// runs here too.
pub fn files<'a>(
    web_server: crate::WebServer,
    visitors: &'a Visitors,
    site: impl Fn(u64) -> Option<SiteAnswer<'a>>,
    panel: Option<u16>,
) -> Result<Vec<(String, Option<String>)>, VisitorsError> {
    visitors.validate()?;
    let mut files = Vec::new();
    let mut replies = Vec::new();
    for question in Question::ALL {
        let answer = visitors.answer(question);
        let own = match answer {
            Some(Answer::Page { own }) => Some(page(question, own.as_ref())),
            _ => None,
        };
        files.push((question.page_path(), own));
        let Some(answer) = answer else { continue };
        replies.push((
            question,
            match answer {
                Answer::Page { .. } => Reply::Page,
                Answer::Site { id } => Reply::Site(site(*id).ok_or(VisitorsError::Site)?),
                Answer::Send { to } => Reply::Send { to },
                Answer::Nothing => Reply::Nothing,
            },
        ));
    }
    // Visitors must not go round in circles between the two addresses.
    let mut targets: Vec<String> = replies
        .iter()
        .filter_map(|(_, reply)| match reply {
            Reply::Send { to } => address_host(to),
            _ => None,
        })
        .collect();
    // Caddy refuses a list that has a name twice.
    targets.dedup();
    let config = match replies.is_empty() {
        true => None,
        false => Some(web_server.visitors(&replies, &targets, panel)?),
    };
    files.push((web_server.visitors_path(panel.is_some()).to_owned(), config));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_has_one_safe_form() {
        for (typed, safe) in [
            ("www.example.com", "https://www.example.com/"),
            (" https://Example.com ", "https://example.com/"),
            ("http://example.com:8080/a?b=c#d", "http://example.com:8080/a?b=c#d"),
            ("https://müller.example/ü", "https://xn--mller-kva.example/%C3%BC"),
            (
                "https://example.com/{host}/$uri?a={$HOME}&b='`|\\",
                "https://example.com/%7Bhost%7D/%24uri?a=%7B%24HOME%7D&b=%27%60%7C%5C",
            ),
        ] {
            assert_eq!(parse_address(typed).as_deref(), Ok(safe), "{typed}");
            assert_eq!(parse_address(safe).as_deref(), Ok(safe), "it stays the same");
        }
        for (typed, error) in [
            ("", VisitorsError::Address),
            ("shop", VisitorsError::Address),
            ("localhost:3000", VisitorsError::Address),
            ("javascript://example.com/%0aalert(1)", VisitorsError::Address),
            ("ftp://example.com", VisitorsError::Address),
            ("mailto:a@example.com", VisitorsError::AddressLogin),
            ("//example.com\nx", VisitorsError::Address),
            ("example.com /a", VisitorsError::Address),
            ("https://a:b@example.com", VisitorsError::AddressLogin),
            ("203.0.113.10", VisitorsError::AddressIp),
            ("http://[2001:db8::1]/", VisitorsError::AddressIp),
            // Other ways to write 127.0.0.1.
            ("http://2130706433/", VisitorsError::AddressIp),
            ("http://0x7f.1/", VisitorsError::AddressIp),
            ("https://exa_mple.com", VisitorsError::Address),
        ] {
            assert_eq!(parse_address(typed), Err(error), "{typed}");
        }
        let long = format!("example.com/{}", "a".repeat(ADDRESS_LIMIT));
        assert_eq!(parse_address(&long), Err(VisitorsError::AddressLength));
        // Short enough until it is encoded.
        let grows = format!("example.com/{}", "$".repeat(ADDRESS_LIMIT / 2));
        assert_eq!(parse_address(&grows), Err(VisitorsError::AddressLength));
    }

    #[test]
    fn only_a_checked_request_passes() {
        let own = |title: &str, text: &str, logo: Option<&str>| Visitors {
            domain: Some(Answer::Page {
                own: Some(OwnPage {
                    title: title.into(),
                    text: text.into(),
                    logo: logo.map(str::to_owned),
                }),
            }),
            address: None,
        };
        assert_eq!(own("Soon", "Two\nlines", Some("iVBORw0KGgoAAA==")).validate(), Ok(()));
        for (visitors, error) in [
            (own(" ", "", None), VisitorsError::Title),
            (own("a\nb", "", None), VisitorsError::Title),
            (own(&"ä".repeat(81), "", None), VisitorsError::Title),
            (own("a", &"ä".repeat(401), None), VisitorsError::Text),
            (own("a", "\u{1b}[2J", None), VisitorsError::Text),
            (own("a", "", Some("PHN2Zz4=")), VisitorsError::Logo),
            (own("a", "", Some("iVBORw0KGgo\"><script>")), VisitorsError::Logo),
        ] {
            assert_eq!(visitors.validate(), Err(error));
        }
        let send = |to: &str| Visitors {
            address: Some(Answer::Send { to: to.into() }),
            domain: None,
        };
        assert_eq!(send("https://example.com/").validate(), Ok(()));
        assert!(
            send("https://example.com/{uri}").validate().is_err(),
            "not in the safe form"
        );
        for json in [
            r#"{"address":{"answer":"proxy","to":"https://example.com/"}}"#,
            r#"{"address":{"answer":"nothing"},"both":true}"#,
            r#"{"address":{"answer":"page","own":{"title":"a","html":"b"}}}"#,
        ] {
            assert!(serde_json::from_str::<Visitors>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn what_people_type_is_only_ever_text() {
        let own = OwnPage {
            title: "</title><script>alert(1)</script>".into(),
            text: "\"quoted\" & <b onclick='x'>bold</b>".into(),
            logo: None,
        };
        let html = page(Question::Domain, Some(&own));
        assert!(!html.contains("<script") && !html.contains("<b "), "{html}");
        assert!(html.contains("&quot;quoted&quot; &amp; &lt;b onclick=&#39;x&#39;&gt;bold&lt;/b&gt;"));
    }

    #[test]
    fn the_policy_allows_the_one_style() {
        use base64ct::{Base64, Encoding};
        use sha2::{Digest, Sha256};
        let hash = Base64::encode_string(&Sha256::digest(STYLE));
        assert!(
            SECURITY_POLICY.contains(&format!("style-src 'sha256-{hash}'")),
            "{hash}"
        );
        assert_eq!(page(Question::Domain, None).matches("<style>").count(), 1);
        assert!(!page(Question::Domain, None).contains("style=\""));
    }

    #[test]
    fn the_standard_pages_name_nobody() {
        for question in Question::ALL {
            let html = page(question, None).to_lowercase();
            for word in ["sokmo", "nginx", "caddy", "http", "src=", "href"] {
                assert!(!html.contains(word), "{word}");
            }
        }
    }

    #[test]
    fn a_site_that_goes_leaves_the_standard_page() {
        let visitors = Visitors {
            address: Some(Answer::Nothing),
            domain: Some(Answer::Site { id: 7 }),
        };
        assert!(visitors.shows(7) && !visitors.shows(8));
        assert_eq!(visitors.clone().without(8), visitors);
        let left = visitors.without(7);
        assert_eq!(left.domain, Some(Answer::Page { own: None }));
        assert_eq!(left.address, Some(Answer::Nothing));
    }
}
