//! Health checks: does the site answer `200` on its health path?

use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

use crate::deploy::DomainProblem;
use crate::error::HealthError;

/// The answer to one health check request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthResponse {
    /// The HTTP status code.
    pub status: u16,
    /// How long the response took.
    pub elapsed: Duration,
}

impl HealthResponse {
    /// Whether the site is up: the status is `200`.
    pub fn is_up(self) -> bool {
        self.status == 200
    }
}

/// Something that sends one health check request.
#[async_trait::async_trait]
pub trait HealthChecker: Send + Sync {
    /// Sends one `GET` to `url` and reports the status code.
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError>;

    /// What is wrong with the domain, when this checker can say it. Asked only after the public address failed for an
    /// app that answers on its own server.
    async fn domain_problem(&self) -> Option<DomainProblem> {
        None
    }
}

#[async_trait::async_trait]
impl<H: HealthChecker + ?Sized> HealthChecker for Arc<H> {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        (**self).check(url).await
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        (**self).domain_problem().await
    }
}

#[async_trait::async_trait]
impl<H: HealthChecker + ?Sized> HealthChecker for &H {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        (**self).check(url).await
    }

    async fn domain_problem(&self) -> Option<DomainProblem> {
        (**self).domain_problem().await
    }
}

/// Checks health over HTTPS with `reqwest` and rustls. Redirects are not followed, so only a
/// direct `200` counts.
#[derive(Debug, Clone)]
pub struct HttpHealthChecker {
    client: reqwest::Client,
    timeout: Duration,
    places: Option<Places>,
}

/// What a checker may do with an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Ask, and say everything about a failure.
    Open,
    /// Ask, and say only that there was no answer: how it failed tells about a network that is not public.
    Quiet,
    /// Do not connect.
    Closed,
}

const ADDRESS_CLOSED: &str = "Sokmo does not connect to this address";
const DOMAIN_CLOSED: &str = "the domain points to an address that Sokmo does not connect to";

pub(crate) fn refused(error: &str) -> bool {
    // The resolver's reason comes last in the chain of errors from the HTTP client.
    error == ADDRESS_CLOSED || error.ends_with(DOMAIN_CLOSED)
}

/// Looks names up and leaves out the addresses that the rule closes. The client connects to what comes out
/// here and never asks again.
#[derive(Clone)]
struct Places {
    rule: Arc<dyn Fn(IpAddr) -> Place + Send + Sync>,
    /// The names whose last address was a quiet one.
    quiet: Arc<Mutex<HashSet<String>>>,
}

impl std::fmt::Debug for Places {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Places")
    }
}

impl Places {
    fn quiet(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.quiet.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn choose(
        &self,
        name: String,
        mut found: Vec<SocketAddr>,
    ) -> Result<Addrs, Box<dyn std::error::Error + Send + Sync>> {
        if found.is_empty() {
            self.quiet().remove(&name);
            return Err("the domain has no address".into());
        }
        found.retain(|address| (self.rule)(address.ip()) != Place::Closed);
        if found.is_empty() {
            self.quiet().remove(&name);
            return Err(DOMAIN_CLOSED.into());
        }
        if found.iter().any(|address| (self.rule)(address.ip()) == Place::Quiet) {
            self.quiet().insert(name);
        } else {
            self.quiet().remove(&name);
        }
        Ok(Box::new(found.into_iter()))
    }
}

impl Resolve for Places {
    fn resolve(&self, name: Name) -> Resolving {
        let (places, name) = (self.clone(), name.as_str().to_owned());
        Box::pin(async move {
            let asked = name.clone();
            let found = tokio::task::spawn_blocking(move || (asked.as_str(), 0).to_socket_addrs()).await??;
            places.choose(name, found.collect())
        })
    }
}

impl HttpHealthChecker {
    /// A checker whose requests give up after `timeout`.
    pub fn new(timeout: Duration) -> Result<Self, HealthError> {
        Self::with_connect_timeout(timeout, timeout)
    }

    /// Limit connection setup separately from the complete HTTP request.
    pub fn with_connect_timeout(timeout: Duration, connect_timeout: Duration) -> Result<Self, HealthError> {
        Self::build(timeout, connect_timeout, None)
    }

    /// A checker that connects only where `rule` lets it.
    pub fn within(
        timeout: Duration,
        connect_timeout: Duration,
        rule: impl Fn(IpAddr) -> Place + Send + Sync + 'static,
    ) -> Result<Self, HealthError> {
        let places = Places {
            rule: Arc::new(rule),
            quiet: Arc::default(),
        };
        Self::build(timeout, connect_timeout, Some(places))
    }

    fn build(timeout: Duration, connect_timeout: Duration, places: Option<Places>) -> Result<Self, HealthError> {
        let mut client = reqwest::Client::builder();
        if let Some(places) = &places {
            client = client.dns_resolver(Arc::new(places.clone()));
        }
        let client = client
            .timeout(timeout)
            .connect_timeout(connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("sokmo-health/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| HealthError::Request(error.to_string()))?;
        Ok(Self {
            client,
            timeout,
            places,
        })
    }

    /// An address in the URL itself is never looked up.
    fn place(&self, url: &str) -> Place {
        let Some(places) = &self.places else { return Place::Open };
        let Ok(url) = url::Url::parse(url) else {
            return Place::Open;
        };
        match url.host() {
            Some(url::Host::Ipv4(ip)) => (places.rule)(ip.into()),
            Some(url::Host::Ipv6(ip)) => (places.rule)(ip.into()),
            Some(url::Host::Domain(name)) if places.quiet().contains(name) => Place::Quiet,
            _ => Place::Open,
        }
    }
}

#[async_trait::async_trait]
impl HealthChecker for HttpHealthChecker {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        let started = Instant::now();
        if self.place(url) == Place::Closed {
            return Err(HealthError::Request(ADDRESS_CLOSED.to_owned()));
        }
        match self.client.get(url).send().await {
            Ok(response) => Ok(HealthResponse {
                status: response.status().as_u16(),
                elapsed: started.elapsed(),
            }),
            Err(_) if self.place(url) == Place::Quiet => Err(HealthError::Request("did not answer".to_owned())),
            Err(error) if error.is_timeout() => Err(HealthError::Timeout(self.timeout)),
            Err(error) => Err(HealthError::Request(describe(&error))),
        }
    }
}

/// The error and its causes on one line, such as "error sending request: connection refused".
fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// A scripted answer for [`FakeHealthChecker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeHealth {
    /// Answer with this status code.
    Status(u16),
    /// Fail to connect, with this message.
    Error(String),
}

/// A [`HealthChecker`] that answers from a list, for tests. Each check takes the next answer; the
/// last answer repeats. Clones share the list and the request log.
#[derive(Debug, Clone)]
pub struct FakeHealthChecker {
    answers: Arc<Mutex<(VecDeque<FakeHealth>, Vec<String>)>>,
}

impl FakeHealthChecker {
    /// Answers each check with the next of `answers`, repeating the last one.
    pub fn new(answers: impl IntoIterator<Item = FakeHealth>) -> Self {
        Self {
            answers: Arc::new(Mutex::new((answers.into_iter().collect(), Vec::new()))),
        }
    }

    /// Always answers `status`.
    pub fn always(status: u16) -> Self {
        Self::new([FakeHealth::Status(status)])
    }

    /// The URLs checked so far.
    pub fn requests(&self) -> Vec<String> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner).1.clone()
    }
}

#[async_trait::async_trait]
impl HealthChecker for FakeHealthChecker {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        let mut guard = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let (answers, requests) = &mut *guard;
        requests.push(url.to_owned());
        let answer = if answers.len() > 1 {
            answers.pop_front()
        } else {
            answers.front().cloned()
        };
        match answer {
            Some(FakeHealth::Status(status)) => Ok(HealthResponse {
                status,
                elapsed: Duration::from_millis(12),
            }),
            Some(FakeHealth::Error(message)) => Err(HealthError::Request(message)),
            None => Err(HealthError::Request("no answer scripted".to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_checker_connects_only_where_its_rule_lets_it() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        drop(taken);
        let time = Duration::from_secs(2);
        for host in ["localhost", "127.0.0.1"] {
            let asked = async |place: Place| {
                let checker = HttpHealthChecker::within(time, time, move |_| place).unwrap();
                let answer = checker.check(&format!("https://{host}:{port}/up")).await;
                answer.unwrap_err().to_string()
            };
            let (open, quiet, closed) = (
                asked(Place::Open).await,
                asked(Place::Quiet).await,
                asked(Place::Closed).await,
            );
            assert!(open.contains("refused"), "{open}");
            assert_eq!(quiet, "did not answer");
            assert!(closed.contains("does not connect to"), "{closed}");
        }
    }

    #[tokio::test]
    async fn fake_answers_in_order_and_repeats_the_last() {
        let fake = FakeHealthChecker::new([FakeHealth::Status(502), FakeHealth::Status(200)]);
        assert_eq!(fake.check("https://a.test/up").await.unwrap().status, 502);
        assert!(fake.check("https://a.test/up").await.unwrap().is_up());
        assert!(fake.check("https://a.test/up").await.unwrap().is_up());
        assert_eq!(fake.requests().len(), 3);
    }

    #[tokio::test]
    async fn http_checker_reports_a_refused_connection() {
        // Port 9 on localhost has nothing listening on a developer machine or CI runner.
        let checker = HttpHealthChecker::new(Duration::from_secs(2)).unwrap();
        assert!(checker.check("http://127.0.0.1:9/up").await.is_err());
    }

    #[tokio::test]
    async fn http_checker_reads_the_status_code() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 1024];
            let _ = socket.read(&mut buffer).await;
            let _ = socket
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n")
                .await;
        });
        let checker = HttpHealthChecker::new(Duration::from_secs(2)).unwrap();
        let response = checker.check(&format!("http://{address}/up")).await.unwrap();
        assert_eq!(response.status, 503);
        assert!(!response.is_up());
    }
}
