//! A small client for S3-compatible storage: enough to prove that a connection can write, read
//! and delete one object.
//!
//! The endpoint is something a person typed, so requests only go to a public address that was
//! checked and pinned first, never follow a redirect, and read a limited answer. The framework's
//! own S3 disk has no hook for that, so the requests go through the HTTP client and only the
//! signature comes from the AWS signer.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{
    PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SigningSettings, UriPathNormalizationMode,
    sign,
};
use aws_sigv4::sign::v4;
use laravel::http::client::{self, reqwest};
use laravel::stream::TryStreamExt;
use tokio::time::timeout;
use url::Url;

use crate::models::StorageConnection;
use crate::services::public_http::{PublicHost, ResolveError, Resolver};

const TIMEOUT: Duration = Duration::from_secs(8);
const ANSWER_LIMIT: usize = 16 * 1024;

/// Why storage could not be used, in words safe to show and keep: no keys and none of the
/// service's own text, which can repeat the access key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StorageError(String);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Write,
    Read,
    Delete,
}

impl Operation {
    fn method(self) -> &'static str {
        match self {
            Self::Write => "PUT",
            Self::Read => "GET",
            Self::Delete => "DELETE",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Write => "write to",
            Self::Read => "read from",
            Self::Delete => "delete from",
        }
    }
}

struct Bucket<'a> {
    connection: &'a StorageConnection,
    /// The address that was checked, or `None` when private endpoints are allowed.
    host: Option<PublicHost>,
}

/// Writes, reads and deletes one small object under `sokmo/` in the connection's folder.
pub async fn test(
    connection: &StorageConnection,
    resolver: &Resolver,
    allow_private: bool,
) -> Result<(), StorageError> {
    let bucket = Bucket::open(connection, resolver, allow_private).await?;
    let key = connection.object_key(&format!("connection-test-{}.txt", laravel::str::uuid()));
    let body = format!("Sokmo wrote this to test {key}. It is safe to delete.\n");

    bucket.send(Operation::Write, &key, body.as_bytes()).await?;
    let read = bucket.send(Operation::Read, &key, &[]).await;
    let deleted = bucket.send(Operation::Delete, &key, &[]).await;

    if read? != body.as_bytes() {
        return Err(StorageError(
            "The file Sokmo read back was not the one it wrote. Check that the endpoint is an S3 API.".to_owned(),
        ));
    }
    match deleted {
        Ok(_) => Ok(()),
        Err(error) => Err(StorageError(format!("{error} The test file {key} is still there."))),
    }
}

impl<'a> Bucket<'a> {
    async fn open(
        connection: &'a StorageConnection,
        resolver: &Resolver,
        allow_private: bool,
    ) -> Result<Self, StorageError> {
        if allow_private {
            return Ok(Self { connection, host: None });
        }
        let url =
            Url::parse(&connection.endpoint).map_err(|_| StorageError("The endpoint is not valid.".to_owned()))?;
        if url.scheme() != "https" {
            return Err(StorageError("The endpoint must start with https://.".to_owned()));
        }
        let host = match timeout(TIMEOUT, resolver.resolve(&url)).await {
            Ok(Ok(host)) => host,
            Ok(Err(ResolveError::Blocked)) => {
                return Err(StorageError(
                    "The endpoint leads to a private or local address, which this panel doesn't allow.".to_owned(),
                ));
            }
            Ok(Err(ResolveError::Lookup | ResolveError::Unresolved(_))) | Err(_) => {
                return Err(StorageError(format!(
                    "Could not find {}. Check the endpoint for a typing mistake.",
                    url.host_str().unwrap_or_default()
                )));
            }
        };
        Ok(Self {
            connection,
            host: Some(host),
        })
    }

    async fn send(&self, operation: Operation, key: &str, body: &[u8]) -> Result<Vec<u8>, StorageError> {
        let url = format!("{}/{}/{key}", self.connection.endpoint, self.connection.bucket);
        let mut request = match operation {
            Operation::Write => client::put(&url).body(body.to_vec(), "text/plain"),
            Operation::Read => client::get(&url),
            Operation::Delete => client::delete(&url),
        };
        for (name, value) in self.signature(operation, &url, body)? {
            request = request.header(&name, value);
        }
        if let Some(host) = &self.host {
            request = host.pin(request);
        }

        // The streaming client's own timeout resets for each chunk.
        let answer = timeout(TIMEOUT, async {
            let response = request
                .redact_url()
                .header("accept-encoding", "identity")
                .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
                .stream()
                .await?;
            let status = response.status().as_u16();
            let mut chunks = response.chunks();
            let mut bytes = Vec::new();
            while let Some(chunk) = chunks.try_next().await? {
                let room = ANSWER_LIMIT - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
                if bytes.len() == ANSWER_LIMIT {
                    break;
                }
            }
            Ok::<_, client::Error>((status, bytes))
        })
        .await;

        match answer {
            Ok(Ok((200..=299, bytes))) => Ok(bytes),
            Ok(Ok((status, bytes))) => Err(self.explain(operation, status, error_code(&bytes).as_deref())),
            Ok(Err(error)) if !error.is_timeout() => Err(StorageError(format!(
                "Could not connect to {}. Check the endpoint and its HTTPS certificate.",
                self.host_name()
            ))),
            _ => Err(StorageError(format!(
                "{} took too long to answer. Try again.",
                self.host_name()
            ))),
        }
    }

    fn signature(&self, operation: Operation, url: &str, body: &[u8]) -> Result<Vec<(String, String)>, StorageError> {
        let failed = || StorageError("Could not sign the request. Check the region and keys.".to_owned());
        let keys = &*self.connection.keys;
        let identity = Credentials::new(&*keys.access_key, &*keys.secret_key, None, None, "storage-connection").into();
        // S3 signs the path exactly as sent, and needs the body's hash in a header.
        let mut settings = SigningSettings::default();
        settings.percent_encoding_mode = PercentEncodingMode::Single;
        settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
        settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
        let params = v4::SigningParams::builder()
            .identity(&identity)
            .region(&self.connection.region)
            .name("s3")
            .time(SystemTime::now())
            .settings(settings)
            .build()
            .map_err(|_| failed())?
            .into();
        let request = SignableRequest::new(operation.method(), url, std::iter::empty(), SignableBody::Bytes(body))
            .map_err(|_| failed())?;
        let (instructions, _) = sign(request, &params).map_err(|_| failed())?.into_parts();

        Ok(instructions
            .headers()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect())
    }

    fn explain(&self, operation: Operation, status: u16, code: Option<&str>) -> StorageError {
        let StorageConnection { bucket, region, .. } = self.connection;
        let verb = operation.verb();
        StorageError(match (status, code) {
            (_, Some("InvalidAccessKeyId")) => {
                "The storage service doesn't know this access key. Check it, or make a new key.".to_owned()
            }
            (_, Some("SignatureDoesNotMatch")) => {
                "The secret key doesn't match the access key. Enter the secret key again and check the region.".to_owned()
            }
            (_, Some("RequestTimeTooSkewed")) => {
                "The panel server's clock is wrong, so the storage service refused the request. Correct its time and try again."
                    .to_owned()
            }
            (_, Some("NoSuchBucket")) => {
                format!("There is no bucket named {bucket} at this endpoint. Check the name, region and endpoint.")
            }
            (_, Some("AuthorizationHeaderMalformed" | "InvalidRegion" | "PermanentRedirect" | "TemporaryRedirect"))
            | (300..=399, _) => format!(
                "The bucket {bucket} is not in {region} at this endpoint. Check the region, and use the endpoint of that region."
            ),
            (401, _) => "The storage service did not accept the keys. Check the access key and secret key.".to_owned(),
            (403, _) => format!("The key may not {verb} {bucket}. Give it permission to read, write and delete there."),
            (404, _) if operation == Operation::Write => {
                format!("Could not find the bucket {bucket}. Check the bucket name and the endpoint.")
            }
            (404, _) => "The test file was gone before Sokmo could read it. Try again.".to_owned(),
            (429 | 500..=599, _) => {
                format!("The storage service has a problem right now (HTTP {status}). Try again in a few minutes.")
            }
            (_, Some(code)) => format!("Could not {verb} {bucket}: the storage service answered HTTP {status} ({code})."),
            (_, None) => format!("Could not {verb} {bucket}: the storage service answered HTTP {status}."),
        })
    }

    fn host_name(&self) -> String {
        Url::parse(&self.connection.endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// The `<Code>` of an S3 error. The message beside it is left alone: it can repeat the access key.
fn error_code(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let (code, _) = text.split_once("<Code>")?.1.split_once("</Code>")?;
    let plain = (1..=60).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_alphanumeric());
    plain.then(|| code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_error_code_is_taken_from_an_answer() {
        let error = "<Error><Code>NoSuchBucket</Code><Message>AKIAEXAMPLE</Message></Error>";
        assert_eq!(error_code(error.as_bytes()).as_deref(), Some("NoSuchBucket"));
        for body in [
            "",
            "<Code></Code>",
            "<Code>a <b>",
            "<Code>not plain</Code>",
            "\u{fffd}<Code>",
        ] {
            assert_eq!(error_code(body.as_bytes()), None, "{body}");
        }
    }
}
