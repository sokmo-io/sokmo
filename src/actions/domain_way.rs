//! What keeps visitors away from a site whose server may be fine: the way from the DNS over Cloudflare to the server.
//! It is found here, so that the page of a site, its alert, a deploy and the MCP tools name the same cause with the same
//! words.

use std::net::IpAddr;
use std::time::Duration;

use laravel::http::client::{self, reqwest};
use serde::{Deserialize, Serialize};
use sokmo_engine::{DomainProblem, DomainTrouble, Finding};
use tokio::time::{Instant, timeout_at};
use url::Url;

use super::site_domains::{behind_cloudflare, leads_away};
use crate::models::{CloudflareList, Site};
use crate::services::{dns, public_http};

/// For all answers of one look together.
pub(super) const HTTPS: Duration = Duration::from_secs(5);

/// What a server says to one request.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// Where it sends the visitor.
    pub to: Option<Url>,
}

impl Answer {
    /// With any other status a browser stays where it is, whatever `location` says.
    pub(super) fn new(status: u16, location: Option<&str>, asked: &Url) -> Self {
        let to = location.filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308));
        Self {
            status,
            to: to.and_then(|to| asked.join(to).ok()),
        }
    }
}

/// The answer of this host itself. Nobody follows a redirect. `None` also without a certificate that browsers accept.
pub(super) async fn first_answer(host: public_http::PublicHost, url: Url, until: Instant) -> Option<Answer> {
    let response = host
        .pin(client::get(url.as_str()), until)
        .timeout(HTTPS)
        .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
        .stream()
        .await
        .ok()?;
    Some(Answer::new(
        response.status().as_u16(),
        response.header("location"),
        &url,
    ))
}

/// What a look through Cloudflare saw.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Through {
    pub trouble: DomainTrouble,
    /// The server itself, over HTTPS.
    pub here: Option<Answer>,
}

/// Whether Cloudflare does not get the page although the server may have it, as far as the answers show it.
///
/// Visitors go in circles, and not because of the app, when three answers say so. Through Cloudflare, the address
/// redirects to itself. Port 80 of this server gives the same answer. And over HTTPS this server does not. A server
/// without a certificate that counts shows in Cloudflare's own errors 525 and 526. `ask` gets one answer from a host.
pub(super) async fn through_cloudflare(
    name: &str,
    path: &str,
    cloudflare: &[IpAddr],
    server: IpAddr,
    ask: impl AsyncFn(public_http::PublicHost, Url, Instant) -> Option<Answer>,
) -> Option<Through> {
    let until = Instant::now() + HTTPS;
    let look = async {
        let secure = Url::parse(&format!("https://{name}{path}")).ok()?;
        let plain = Url::parse(&format!("http://{name}{path}")).ok()?;
        let through_cloudflare = public_http::PublicHost::at(name, cloudflare)?;
        let here = || public_http::PublicHost::at(name, &[server]);
        let around = ask(through_cloudflare, secure.clone(), until).await?;
        if matches!(around.status, 525 | 526) {
            return Some(Through {
                trouble: DomainTrouble::NoCertificate,
                here: None,
            });
        }
        if around.to.as_ref() != Some(&secure) {
            return None;
        }
        let (over_http, over_https) = tokio::join!(ask(here()?, plain, until), ask(here()?, secure.clone(), until));
        let over_https = over_https?;
        (over_http? == around && over_https.to != Some(secure)).then_some(Through {
            trouble: DomainTrouble::Circles,
            here: Some(over_https),
        })
    };
    timeout_at(until, look).await.ok().flatten()
}

/// Where the way of visitors to a site breaks.
pub struct Way {
    trouble: DomainTrouble,
    found: dns::DnsStatus,
    /// The server itself gives the page, over HTTPS and with a certificate that browsers accept.
    server_answers: bool,
}

impl Way {
    /// Looks at the main domain. `None` when nothing shows that the way is broken: then it can be the server, the app,
    /// or a proxy that hides what is behind it.
    pub async fn look(site: &Site, server: &dns::Addresses, dns: &dyn dns::Resolver) -> laravel::Result<Option<Self>> {
        let Ok(found) = dns::status(dns, &site.domain, server).await else {
            return Ok(None);
        };
        let (name, path) = (&site.domain, &site.health_path);
        if behind_cloudflare(&found, &CloudflareList::current().await?.list()) {
            let cloudflare: Vec<_> = found.wrong.iter().map(|record| record.address).collect();
            let through = through_cloudflare(name, path, &cloudflare, found.value, first_answer).await;
            return Ok(through.map(|through| Self {
                trouble: through.trouble,
                server_answers: through.here.is_some_and(|answer| answer.status == 200),
                found,
            }));
        }
        let Some(found) = leads_away(site, found).await? else {
            return Ok(None);
        };
        Ok(Some(Self {
            trouble: if found.addresses.is_empty() {
                DomainTrouble::NoRecord
            } else {
                DomainTrouble::Elsewhere
            },
            server_answers: answers_itself(name, path, found.value).await,
            found,
        }))
    }

    /// The reason of a deploy whose app answered on its server, but not at this domain.
    pub fn problem(&self) -> DomainProblem {
        let name = &self.found.name;
        let message = match self.trouble {
            DomainTrouble::NoRecord => format!("{name} has no DNS record yet"),
            DomainTrouble::Elsewhere if self.found.partly() => format!("Some visitors of {name} reach another server"),
            DomainTrouble::Elsewhere => format!("{name} does not lead to this server"),
            DomainTrouble::Circles => format!("Visitors of {name} see \"too many redirects\""),
            DomainTrouble::NoCertificate => format!("Visitors of {name} see an error from Cloudflare"),
        };
        let action = match self.trouble {
            // It is what the owner of a new site waits for.
            DomainTrouble::NoCertificate => format!("The certificate comes next. {}", self.repair()),
            DomainTrouble::Circles => format!("The likely cause is one setting at Cloudflare. {}", self.repair()),
            DomainTrouble::NoRecord | DomainTrouble::Elsewhere => self.repair(),
        };
        DomainProblem {
            trouble: self.trouble,
            server_answers: self.server_answers,
            nothing_found: false,
            finding: Finding {
                message,
                action: format!("{action} The app itself answered on its server."),
            },
        }
    }

    /// The same for whoever finds the site down.
    pub fn told(&self) -> Told {
        let sees = match self.trouble {
            DomainTrouble::NoRecord => "Visitors find no address for this domain.",
            DomainTrouble::Elsewhere if self.found.partly() => "Some visitors land on another server.",
            DomainTrouble::Elsewhere => "Visitors land on another server.",
            DomainTrouble::Circles => "Visitors see \"too many redirects\".",
            DomainTrouble::NoCertificate => "Visitors see an error from Cloudflare.",
        };
        let because = match self.trouble {
            DomainTrouble::NoRecord => "The domain has no DNS record.",
            DomainTrouble::Elsewhere => "A DNS record of the domain has the wrong address.",
            DomainTrouble::Circles => "The likely cause is one setting at Cloudflare.",
            DomainTrouble::NoCertificate => "The server has no certificate that counts.",
        };
        Told {
            trouble: self.trouble,
            sees: sees.to_owned(),
            because: because.to_owned(),
            repair: self.repair(),
            server_answers: self.server_answers,
        }
    }

    fn repair(&self) -> String {
        match (self.trouble, &self.found.advice) {
            (DomainTrouble::Circles, _) => CIRCLES_REPAIR.to_owned(),
            (DomainTrouble::NoCertificate, _) => CERTIFICATE_REPAIR.to_owned(),
            (DomainTrouble::Elsewhere, Some(advice)) => advice.clone(),
            (DomainTrouble::Elsewhere | DomainTrouble::NoRecord, _) => format!(
                "Add an {} record for it to {}.",
                self.found.record_type, self.found.value
            ),
        }
    }
}

pub(super) const CIRCLES_REPAIR: &str =
    "Set the encryption mode there to \"Full (strict)\". If it is set already, look for a redirect rule there.";
pub(super) const CERTIFICATE_REPAIR: &str = "Set the record at Cloudflare to \"DNS only\", and the server gets a \
     certificate, usually within minutes. After that, turn the proxy on again with the encryption mode \"Full \
     (strict)\".";

/// Whether the server gives the page itself, however the DNS leads visitors now.
async fn answers_itself(name: &str, path: &str, server: IpAddr) -> bool {
    let until = Instant::now() + HTTPS;
    let look = async {
        let url = Url::parse(&format!("https://{name}{path}")).ok()?;
        first_answer(public_http::PublicHost::at(name, &[server])?, url, until).await
    };
    let answer = timeout_at(until, look).await.ok().flatten();
    answer.is_some_and(|answer| answer.status == 200)
}

/// A broken way in words, for a page, an alert and the MCP tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    pub trouble: DomainTrouble,
    /// What a visitor meets.
    sees: String,
    because: String,
    /// What to do.
    pub repair: String,
    /// The server itself gives the page.
    pub server_answers: bool,
}

impl Told {
    /// What is wrong, without what to do. `fine` when the app is known to answer on its server.
    pub fn reason(&self, fine: bool) -> String {
        let fine = match fine || self.server_answers {
            true if self.trouble == DomainTrouble::NoCertificate => " Your app is fine.",
            true => " Your server and your app are fine.",
            false => "",
        };
        format!("{}{fine} {}", self.sees, self.because)
    }

    /// What stops there, in a few words.
    pub fn cut(&self) -> &'static str {
        match self.trouble {
            DomainTrouble::NoRecord => "No record",
            DomainTrouble::Elsewhere => "Leads elsewhere",
            DomainTrouble::Circles => "Goes in circles",
            DomainTrouble::NoCertificate => "No certificate",
        }
    }

    /// What the visitors do, without the full stop.
    pub fn visitors(&self) -> &'static str {
        match self.trouble {
            DomainTrouble::NoRecord => "They find no address",
            DomainTrouble::Elsewhere => "They land on another server",
            DomainTrouble::Circles => "They come back from Cloudflare again and again",
            DomainTrouble::NoCertificate => "They see an error from Cloudflare",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTTP client of the tests looks only at the URL, so here each address has its own answers.
    #[tokio::test]
    async fn circles_show_in_the_answers_of_cloudflare_and_of_the_server_itself() {
        let cloudflare: IpAddr = "104.16.0.9".parse().unwrap();
        let server: IpAddr = "203.0.113.7".parse().unwrap();
        let asked = std::sync::Mutex::new(Vec::new());
        let ask = async |host: public_http::PublicHost, url: Url, _: Instant| {
            let address = host.addresses().next().unwrap();
            asked.lock().unwrap().push((address, url.to_string()));
            let secure = "https://shop.example.com/up";
            // With "Flexible", Cloudflare hands on what port 80 says. Only the server's own HTTPS gives the page.
            let page = address == server && url.scheme() == "https";
            let (status, to) = if page { (200, None) } else { (301, Some(secure)) };
            Some(Answer::new(status, to, &url))
        };
        let seen = through_cloudflare("shop.example.com", "/up", &[cloudflare], server, ask).await;
        let circles = Through {
            trouble: DomainTrouble::Circles,
            here: Some(Answer { status: 200, to: None }),
        };
        assert_eq!(seen, Some(circles));
        let expected = [
            (cloudflare, "https://shop.example.com/up".to_owned()),
            (server, "http://shop.example.com/up".to_owned()),
            (server, "https://shop.example.com/up".to_owned()),
        ];
        assert_eq!(*asked.lock().unwrap(), expected);
    }

    #[tokio::test]
    async fn only_the_errors_about_the_certificate_name_it() {
        let cloudflare: IpAddr = "104.16.0.9".parse().unwrap();
        let server: IpAddr = "203.0.113.7".parse().unwrap();
        for (status, named) in [
            (525, true),
            (526, true),
            (520, false),
            (522, false),
            (404, false),
            (200, false),
        ] {
            let ask = async |host: public_http::PublicHost, url: Url, _: Instant| {
                assert_eq!(host.addresses().next(), Some(cloudflare), "nothing more is asked");
                Some(Answer::new(status, None, &url))
            };
            let seen = through_cloudflare("shop.example.com", "/up", &[cloudflare], server, ask).await;
            let expected = named.then_some(Through {
                trouble: DomainTrouble::NoCertificate,
                here: None,
            });
            assert_eq!(seen, expected, "{status}");
        }
    }
}
