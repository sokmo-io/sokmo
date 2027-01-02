//! The HTTP seam: every call to GitHub goes through [`HttpClient`], so tests use [`FakeHttpClient`].

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use crate::secret::Secret;

/// The HTTP methods this crate uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `GET`
    Get,
    /// `POST`
    Post,
    /// `PATCH`
    Patch,
}

/// One request to GitHub.
#[derive(Clone)]
pub struct HttpRequest {
    /// The method.
    pub method: Method,
    /// The absolute URL.
    pub url: String,
    /// Whether the URL itself is a credential (the manifest code is in the path). `Debug` hides it when set.
    pub url_is_secret: bool,
    /// Non-secret headers, such as `accept` and `x-github-api-version`. Names are lowercase.
    pub headers: Vec<(&'static str, String)>,
    /// The bearer token (an app JWT or an installation token), sent as `Authorization: Bearer <token>`.
    pub bearer: Option<Secret>,
    /// The JSON body, if any.
    pub body: Option<Vec<u8>>,
    /// The longest answer that is read. A longer one ends one byte after it, so the caller sees that it is
    /// too long and nobody keeps the rest.
    pub most: usize,
}

/// Enough for a page of any list, and for a comparison with the text of 300 changed files.
pub const MOST_ANSWER: usize = 16 * 1024 * 1024;

impl HttpRequest {
    /// Returns the value of a non-secret header, matched case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url: &dyn fmt::Debug = if self.url_is_secret { &"[redacted]" } else { &self.url };

        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", url)
            .field("headers", &self.headers)
            .field("bearer", &self.bearer.as_ref().map(|_| "[redacted]"))
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .finish()
    }
}

/// GitHub's answer.
#[derive(Clone)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// The `Location` header, used by the artifact download redirect.
    pub location: Option<String>,
    /// The `Date` header: GitHub's own time when it answered.
    pub date: Option<String>,
    /// The raw body.
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    // Bodies hold installation tokens and private keys, and Location holds a signed URL: print sizes only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("location", &self.location.as_ref().map(|_| "[redacted]"))
            .field("date", &self.date)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// The request never got an HTTP answer (connection, TLS or timeout).
///
/// The message never contains the request URL, which can hold the one-time manifest code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the request to GitHub failed: {0}")]
pub struct TransportError(pub String);

/// Sends HTTP requests. Implementations must not follow redirects: the artifact download URL is read from the
/// `302` response's `Location` header.
pub trait HttpClient: Send + Sync {
    /// Sends one request and returns the response, whatever its status.
    fn send(&self, request: HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> + Send;
}

/// The production [`HttpClient`]: reqwest with rustls, no redirects, 30 second timeout.
#[derive(Debug, Clone)]
pub struct ReqwestClient {
    inner: reqwest::Client,
}

impl ReqwestClient {
    /// Builds the client.
    ///
    /// # Errors
    ///
    /// Returns a [`TransportError`] if the TLS backend cannot be initialized.
    pub fn new() -> Result<Self, TransportError> {
        let inner = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(transport_error)?;

        Ok(Self { inner })
    }

    /// Wraps a client you built yourself. It must not follow redirects.
    pub fn from_client(inner: reqwest::Client) -> Self {
        Self { inner }
    }
}

impl HttpClient for ReqwestClient {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Patch => reqwest::Method::PATCH,
        };

        let mut builder = self.inner.request(method, &request.url);
        for (name, value) in &request.headers {
            builder = builder.header(*name, value);
        }
        if let Some(token) = &request.bearer {
            builder = builder.bearer_auth(token.expose());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let mut response = builder.send().await.map_err(transport_error)?;
        let status = response.status().as_u16();
        let header = |name| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
        let location = header(reqwest::header::LOCATION);
        let date = header(reqwest::header::DATE);
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            let room = request.most.saturating_add(1) - body.len();
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if body.len() > request.most {
                break;
            }
        }

        Ok(HttpResponse {
            status,
            location,
            date,
            body,
        })
    }
}

fn transport_error(error: reqwest::Error) -> TransportError {
    TransportError(error.without_url().to_string())
}

/// An [`HttpClient`] for tests: answers with queued responses in order and records every request.
#[derive(Debug, Default)]
pub struct FakeHttpClient {
    responses: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
    always: Mutex<Vec<(String, HttpResponse)>>,
    requests: Mutex<Vec<HttpRequest>>,
    held: Mutex<Option<String>>,
}

impl FakeHttpClient {
    /// Creates a fake with no queued responses.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a response with a JSON (or any) body.
    pub fn respond(&self, status: u16, body: impl Into<Vec<u8>>) -> &Self {
        self.push(Ok(HttpResponse {
            status,
            location: None,
            date: None,
            body: body.into(),
        }))
    }

    /// Queues a response with a `Date` header.
    pub fn respond_at(&self, date: impl Into<String>, status: u16, body: impl Into<Vec<u8>>) -> &Self {
        self.push(Ok(HttpResponse {
            status,
            location: None,
            date: Some(date.into()),
            body: body.into(),
        }))
    }

    /// Queues a redirect with a `Location` header.
    pub fn redirect(&self, status: u16, location: impl Into<String>) -> &Self {
        self.push(Ok(HttpResponse {
            status,
            location: Some(location.into()),
            date: None,
            body: Vec::new(),
        }))
    }

    /// Answers every request whose URL contains `part` with this, before the queue is asked. The last one wins.
    pub fn always(&self, part: impl Into<String>, status: u16, body: impl Into<Vec<u8>>) -> &Self {
        let response = HttpResponse {
            status,
            location: None,
            date: None,
            body: body.into(),
        };
        if let Ok(mut always) = self.always.lock() {
            always.push((part.into(), response));
        }
        self
    }

    /// Requests whose URL contains `part` get no answer until [`Self::let_go`].
    pub fn hold(&self, part: impl Into<String>) -> &Self {
        self.hold_back(Some(part.into()))
    }

    /// Answers the requests that wait since [`Self::hold`].
    pub fn let_go(&self) -> &Self {
        self.hold_back(None)
    }

    fn hold_back(&self, part: Option<String>) -> &Self {
        if let Ok(mut held) = self.held.lock() {
            *held = part;
        }
        self
    }

    fn holds(&self, url: &str) -> bool {
        self.held
            .lock()
            .is_ok_and(|held| held.as_ref().is_some_and(|part| url.contains(part)))
    }

    /// Queues a transport failure.
    pub fn fail(&self, message: impl Into<String>) -> &Self {
        self.push(Err(TransportError(message.into())))
    }

    /// Returns the requests sent so far.
    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .map(|requests| requests.clone())
            .unwrap_or_default()
    }

    fn push(&self, response: Result<HttpResponse, TransportError>) -> &Self {
        if let Ok(mut responses) = self.responses.lock() {
            responses.push_back(response);
        }
        self
    }
}

impl HttpClient for FakeHttpClient {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let always = self.always.lock().ok().and_then(|always| {
            let answer = always.iter().rev().find(|(part, _)| request.url.contains(part));
            answer.map(|(_, response)| response.clone())
        });
        let url = request.url.clone();
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request);
        }
        std::future::poll_fn(|context| {
            if self.holds(&url) {
                context.waker().wake_by_ref();
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        })
        .await;
        if let Some(response) = always {
            return Ok(response);
        }

        self.responses
            .lock()
            .ok()
            .and_then(|mut responses| responses.pop_front())
            .unwrap_or_else(|| Err(TransportError("the fake client has no queued response".to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    const DATE: &str = "Sun, 03 Jan 2027 10:00:00 GMT";

    #[tokio::test]
    async fn an_answer_is_read_up_to_its_limit() -> Result<(), Box<dyn std::error::Error>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/", listener.local_addr()?);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let head =
                    format!("HTTP/1.1 200 OK\r\ndate: {DATE}\r\ncontent-length: 5000\r\nconnection: close\r\n\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&[b'a'; 5000]);
            }
        });
        let client = ReqwestClient::from_client(reqwest::Client::new());
        for (most, read) in [(100, 101), (4999, 5000), (5000, 5000), (MOST_ANSWER, 5000)] {
            let request = HttpRequest {
                method: Method::Get,
                url: url.clone(),
                url_is_secret: false,
                headers: Vec::new(),
                bearer: None,
                body: None,
                most,
            };
            let answer = client.send(request).await?;
            assert_eq!((answer.body.len(), answer.date.as_deref()), (read, Some(DATE)));
        }
        Ok(())
    }
}
