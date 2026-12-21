//! Health checks: does the site answer `200` on its health path?

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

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
}

#[async_trait::async_trait]
impl<H: HealthChecker + ?Sized> HealthChecker for Arc<H> {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        (**self).check(url).await
    }
}

#[async_trait::async_trait]
impl<H: HealthChecker + ?Sized> HealthChecker for &H {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        (**self).check(url).await
    }
}

/// Checks health over HTTPS with `reqwest` and rustls. Redirects are not followed, so only a
/// direct `200` counts.
#[derive(Debug, Clone)]
pub struct HttpHealthChecker {
    client: reqwest::Client,
    timeout: Duration,
}

impl HttpHealthChecker {
    /// A checker whose requests give up after `timeout`.
    pub fn new(timeout: Duration) -> Result<Self, HealthError> {
        Self::with_connect_timeout(timeout, timeout)
    }

    /// Limit connection setup separately from the complete HTTP request.
    pub fn with_connect_timeout(timeout: Duration, connect_timeout: Duration) -> Result<Self, HealthError> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("sokmo-health/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| HealthError::Request(error.to_string()))?;
        Ok(Self { client, timeout })
    }
}

#[async_trait::async_trait]
impl HealthChecker for HttpHealthChecker {
    async fn check(&self, url: &str) -> Result<HealthResponse, HealthError> {
        let started = Instant::now();
        match self.client.get(url).send().await {
            Ok(response) => Ok(HealthResponse {
                status: response.status().as_u16(),
                elapsed: started.elapsed(),
            }),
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
