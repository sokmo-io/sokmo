//! A small client for S3-compatible storage: it tests a connection, and opens, finishes and removes
//! the uploads that servers fill with parts.
//!
//! The endpoint is something a person typed, so requests only go to a public address that was
//! checked and pinned first, never follow a redirect, and read a limited answer. The framework's
//! own S3 disk has no hook for that, so the requests go through the HTTP client and only the
//! signature comes from the AWS signer.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{
    PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SignatureLocation, SigningSettings,
    UriPathNormalizationMode, sign,
};
use aws_sigv4::sign::v4;
use laravel::http::client::{self, PendingRequest, reqwest};
use laravel::stream::TryStreamExt;
use sha2::{Digest, Sha256};
use sokmo_engine::job::MAX_PARTS;
use tokio::time::{Instant, timeout};
use url::Url;

use crate::models::{StorageConnection, StorageKeys};
use crate::services::public_http::{PublicHost, ResolveError, Resolver, is_cloud_storage};

const TIMEOUT: Duration = Duration::from_secs(8);
/// Storage can need minutes to put a large object together.
const COMPLETE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// One part of a copy of the panel, over a slow line.
const PART_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const ANSWER_LIMIT: usize = 16 * 1024;
/// A list holds at most 1,000 entries.
const LIST_LIMIT: usize = 4 * 1024 * 1024;

/// All pages together. S3 has 1,000 parts on a page. With 25, there is a third of a second for each of 400.
const LIST_TIME: Duration = Duration::from_secs(2 * 60);
/// S3 writes 34 letters, and never more than 40.
const MOST_ETAG: usize = 256;
const MOST_UPLOAD_ID: usize = 1024;
/// A backup opens one upload, and one more when the panel stopped in between.
pub const MOST_UPLOADS: usize = 10;
/// The whole test of a connection with the look-up of its name, while a person waits.
const TEST_TIME: Duration = Duration::from_secs(60);

/// Why storage could not be used, in words safe to show and keep: no keys and none of the
/// service's own text, which can repeat the access key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StorageError {
    message: String,
    /// The object or upload is not there, so removing it is done.
    pub missing: bool,
    /// Storage answered, and does not let the key do this. Trying again changes nothing.
    pub refused: bool,
    /// Nobody knows whether storage did it: no answer came, or one that tells of trouble there.
    pub unsure: bool,
    /// No answer came in time, so each try costs its whole time.
    pub slow: bool,
    /// The field of the connection's form that most likely needs a change.
    pub field: Option<&'static str>,
}

impl StorageError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            missing: false,
            refused: false,
            unsure: false,
            slow: false,
            field: None,
        }
    }

    /// A clean-up did what one try may do, and the next one goes on.
    pub fn unfinished() -> Self {
        Self::new("Storage still has unfinished uploads of this backup, so the clean-up goes on later.")
    }

    fn about(self, field: &'static str) -> Self {
        Self {
            field: Some(field),
            ..self
        }
    }
}

/// What reaches a bucket: a saved connection, or one that somebody is still typing.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub endpoint: &'a str,
    pub region: &'a str,
    pub bucket: &'a str,
    pub prefix: Option<&'a str>,
    pub keys: &'a StorageKeys,
}

impl<'a> From<&'a StorageConnection> for Place<'a> {
    fn from(connection: &'a StorageConnection) -> Self {
        Self {
            endpoint: &connection.endpoint,
            region: &connection.region,
            bucket: &connection.bucket,
            prefix: connection.prefix.as_deref(),
            keys: &connection.keys,
        }
    }
}

impl Place<'_> {
    fn host_name(&self) -> String {
        Url::parse(self.endpoint)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// A part that storage has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub number: usize,
    pub bytes: u64,
    /// As storage wrote it, for sending back.
    etag: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Write,
    WritePart,
    Read,
    Delete,
    Size,
    Begin,
    ListParts,
    ListUploads,
    Complete,
    Abort,
}

impl Operation {
    fn method(self) -> &'static str {
        match self {
            Self::Write | Self::WritePart => "PUT",
            Self::Read | Self::ListParts | Self::ListUploads => "GET",
            Self::Delete | Self::Abort => "DELETE",
            Self::Size => "HEAD",
            Self::Begin | Self::Complete => "POST",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Write | Self::WritePart | Self::Begin | Self::Complete => "write to",
            Self::Read | Self::Size => "read from",
            Self::ListParts | Self::ListUploads => "list the uploads in",
            Self::Delete | Self::Abort => "delete from",
        }
    }

    /// What S3 calls the right to do it, as in `docs/backups.md`.
    fn right(self) -> &'static str {
        match self {
            Self::Write | Self::WritePart | Self::Begin | Self::Complete => "PutObject",
            Self::Read | Self::Size => "GetObject",
            Self::Delete => "DeleteObject",
            Self::ListParts => "ListMultipartUploadParts",
            Self::ListUploads => "ListBucketMultipartUploads",
            Self::Abort => "AbortMultipartUpload",
        }
    }
}

/// Settings for a signed query are the same as for a signed request, apart from the place.
enum Signed<'a> {
    Headers { body: &'a [u8] },
    Url { valid: Duration },
}

pub struct Bucket<'a> {
    place: Place<'a>,
    /// The address that was checked, or `None` when private endpoints are allowed.
    host: Option<PublicHost>,
}

/// Writes, reads and deletes one small object under `sokmo/` in the connection's folder. Then opens an
/// upload in parts there and throws it away, because a backup needs rights of its own for that. One of
/// them finds an upload whose ID got lost.
pub async fn test(place: Place<'_>, resolver: &Resolver, allow_private: bool) -> Result<(), StorageError> {
    test_within(TEST_TIME, place, resolver, allow_private).await
}

/// [`test`] with its limit, for a look-up as slow as the storage.
pub async fn test_within(
    time: Duration,
    place: Place<'_>,
    resolver: &Resolver,
    allow_private: bool,
) -> Result<(), StorageError> {
    let name = format!("connection-test-{}.txt", laravel::str::uuid());
    let key = StorageConnection::key_in(place.prefix, &name);
    let test = async { test_with(&Bucket::open(place, resolver, allow_private).await?, &key).await };
    timeout(time, test).await.unwrap_or_else(|_| {
        Err(StorageError::new(format!(
            "{} answered too slowly for the test. The test file {key} may still be there.",
            place.host_name()
        ))
        .about("endpoint"))
    })
}

async fn test_with(bucket: &Bucket<'_>, key: &str) -> Result<(), StorageError> {
    let body = format!("Sokmo wrote this to test {key}. It is safe to delete.\n");

    bucket.send(Operation::Write, key, "", body.as_bytes()).await?;
    let read = bucket.send(Operation::Read, key, "", &[]).await;
    let deleted = bucket.send(Operation::Delete, key, "", &[]).await;

    if read? != body {
        return Err(StorageError::new(
            "The file Sokmo read back was not the one it wrote. Check that the endpoint is an S3 API.",
        )
        .about("endpoint"));
    }
    let left = |error: StorageError, what: &str| {
        StorageError::new(format!("{error} The test {what} {key} is still there.")).about("access_key")
    };
    deleted.map_err(|error| left(error, "file"))?;

    let upload = bucket.begin(key).await?;
    let found = bucket.uploads_of(key).await;
    let listed = bucket.parts(key, &upload).await;
    let thrown_away = bucket.abort(key, &upload).await;
    found?;
    listed?;
    thrown_away.map_err(|error| left(error, "upload"))
}

impl<'a> Bucket<'a> {
    pub async fn open(
        place: impl Into<Place<'a>>,
        resolver: &Resolver,
        allow_private: bool,
    ) -> Result<Self, StorageError> {
        let place = place.into();
        if allow_private {
            return Ok(Self { place, host: None });
        }
        let refused = |message: String| StorageError::new(message).about("endpoint");
        let url = Url::parse(place.endpoint).map_err(|_| refused("The endpoint is not valid.".to_owned()))?;
        if url.scheme() != "https" {
            return Err(refused("The endpoint must start with https://.".to_owned()));
        }
        let host = match timeout(TIMEOUT, resolver.resolve_storage(&url)).await {
            Ok(Ok(host)) => host,
            Ok(Err(ResolveError::Blocked)) => {
                return Err(refused(
                    "The endpoint leads to a private or local address, which this panel doesn't allow.".to_owned(),
                ));
            }
            answer @ (Ok(Err(ResolveError::Lookup | ResolveError::Unresolved(_))) | Err(_)) => {
                return Err(StorageError {
                    slow: answer.is_err(),
                    ..refused(format!(
                        "Could not find {}. Check the endpoint for a typing mistake.",
                        url.host_str().unwrap_or_default()
                    ))
                });
            }
        };
        Ok(Self {
            place,
            host: Some(host),
        })
    }

    /// Opens an upload in parts and returns its ID.
    pub async fn begin(&self, key: &str) -> Result<String, StorageError> {
        let answer = self.send(Operation::Begin, key, "uploads=", &[]).await?;
        tag(&answer, "UploadId")
            .filter(|id| !id.is_empty() && id.len() <= MOST_UPLOAD_ID && !id.contains('&'))
            .map(str::to_owned)
            .ok_or_else(|| {
                StorageError::new("The storage service did not open an upload. Check that the endpoint is an S3 API.")
            })
    }

    /// Every part storage has for this upload, in order.
    pub async fn parts(&self, key: &str, upload: &str) -> Result<Vec<Part>, StorageError> {
        timeout(LIST_TIME, self.all_parts(key, upload))
            .await
            .unwrap_or_else(|_| Err(self.too_slow()))
    }

    async fn all_parts(&self, key: &str, upload: &str) -> Result<Vec<Part>, StorageError> {
        let unreadable =
            || StorageError::new("The storage service listed the parts of the upload in a way Sokmo cannot read.");
        let mut parts: Vec<Part> = Vec::new();
        loop {
            let last = |parts: &[Part]| parts.last().map_or(0, |part| part.number);
            let after = last(&parts);
            let query = format!("part-number-marker={after}&uploadId={}", encode(upload));
            let answer = self.send(Operation::ListParts, key, &query, &[]).await?;
            let before = parts.len();
            for part in blocks(&answer, "Part") {
                let read = || {
                    Some(Part {
                        number: tag(part, "PartNumber")?.parse().ok()?,
                        bytes: tag(part, "Size")?.parse().ok()?,
                        etag: tag(part, "ETag")?.to_owned(),
                    })
                };
                // The numbers only go up, so there is an end.
                let next = last(&parts) + 1..=MAX_PARTS;
                let fits = |part: &Part| next.contains(&part.number) && part.etag.len() <= MOST_ETAG;
                parts.push(read().filter(fits).ok_or_else(unreadable)?);
            }
            if tag(&answer, "IsTruncated") != Some("true") || parts.len() == before {
                return Ok(parts);
            }
        }
    }

    /// Sends one part from the panel itself.
    pub async fn put_part(&self, key: &str, upload: &str, number: usize, body: &[u8]) -> Result<Part, StorageError> {
        let query = format!("partNumber={number}&uploadId={}", encode(upload));
        let etag = self.send(Operation::WritePart, key, &query, body).await?;
        if etag.is_empty() || etag.len() > MOST_ETAG {
            return Err(StorageError::new(
                "The storage service did not confirm a part. Check that the endpoint is an S3 API.",
            ));
        }
        Ok(Part {
            number,
            bytes: body.len() as u64,
            etag,
        })
    }

    /// Reads the whole object back: its size and its SHA-256 sum. An answer that stops for a while
    /// is an error.
    pub async fn sum(&self, key: &str) -> Result<(u64, String), StorageError> {
        let request = self.prepare(Operation::Read, key, "", &[], TIMEOUT)?;
        let answer = async {
            let response = request.stream().await?;
            let status = response.status().as_u16();
            let mut chunks = response.chunks();
            let (mut bytes, mut sum, mut start) = (0, Sha256::new(), Vec::new());
            while let Some(chunk) = chunks.try_next().await? {
                if status != 200 {
                    start.extend_from_slice(&chunk[..chunk.len().min(ANSWER_LIMIT - start.len())]);
                    if start.len() == ANSWER_LIMIT {
                        break;
                    }
                    continue;
                }
                bytes += chunk.len() as u64;
                sum.update(&chunk);
            }
            Ok::<_, client::Error>((status, bytes, hex::encode(sum.finalize()), start))
        };
        match answer.await {
            Ok((200, bytes, sum, _)) => Ok((bytes, sum)),
            Ok((404, ..)) => Err(StorageError {
                missing: true,
                ..StorageError::new("The file was gone before Sokmo could read it back.")
            }),
            Ok((status, _, _, start)) => Err(self.explain(Operation::Read, status, error_code(&start).as_deref())),
            Err(error) => Err(self.no_answer(&error)),
        }
    }

    /// Makes the object out of its parts. Until then it does not exist.
    pub async fn complete(&self, key: &str, upload: &str, parts: &[Part]) -> Result<(), StorageError> {
        let list: String = parts
            .iter()
            .map(|part| {
                format!(
                    "<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>",
                    part.number, part.etag
                )
            })
            .collect();
        let body = format!(
            "<CompleteMultipartUpload xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{list}</CompleteMultipartUpload>"
        );
        let query = format!("uploadId={}", encode(upload));
        let answer = self.send(Operation::Complete, key, &query, body.as_bytes()).await?;
        // S3 can start its answer with 200 and fail after that.
        match error_code(answer.as_bytes()) {
            Some(code) => Err(self.explain(Operation::Complete, 500, Some(&code))),
            None => Ok(()),
        }
    }

    /// Throws an unfinished upload and its parts away.
    pub async fn abort(&self, key: &str, upload: &str) -> Result<(), StorageError> {
        let query = format!("uploadId={}", encode(upload));
        done(self.send(Operation::Abort, key, &query, &[]).await)
    }

    /// The IDs of unfinished uploads of exactly this object, at most [`MOST_UPLOADS`], and whether storage has
    /// or may have others.
    pub async fn uploads_of(&self, key: &str) -> Result<(Vec<String>, bool), StorageError> {
        let query = format!("prefix={}&uploads=", encode(key));
        let answer = self.send(Operation::ListUploads, "", &query, &[]).await?;
        let named: Vec<Option<&str>> = blocks(&answer, "Upload")
            .filter(|upload| tag(upload, "Key") == Some(key))
            .map(|upload| tag(upload, "UploadId").filter(|id| !id.is_empty() && id.len() <= MOST_UPLOAD_ID))
            .collect();
        let ids = named.iter().flatten().take(MOST_UPLOADS);
        let ids: Vec<String> = ids.map(|id| (*id).to_owned()).collect();
        let more = ids.len() < named.len() || tag(&answer, "IsTruncated") == Some("true");
        Ok((ids, more))
    }

    /// The object's size, or `None` when it is not there.
    pub async fn size(&self, key: &str) -> Result<Option<u64>, StorageError> {
        match self.send(Operation::Size, key, "", &[]).await {
            Ok(length) => length.parse().map(Some).map_err(|_| {
                StorageError::new(
                    "The storage service did not say how large the backup is. Check that the endpoint is an S3 API.",
                )
            }),
            Err(error) if error.missing => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The first bytes of the object. What is not text in them is replaced.
    pub async fn beginning(&self, key: &str) -> Result<String, StorageError> {
        self.send(Operation::Read, key, "", &[]).await
    }

    pub async fn delete(&self, key: &str) -> Result<(), StorageError> {
        done(self.send(Operation::Delete, key, "", &[]).await)
    }

    /// What a server needs to send its parts: the URL they share, and one signature each. They
    /// allow writing parts of this upload, and nothing else.
    pub fn sign_parts(
        &self,
        key: &str,
        upload: &str,
        count: usize,
        valid: Duration,
    ) -> Result<(String, Vec<String>), StorageError> {
        let now = SystemTime::now();
        let mut shared = String::new();
        let mut signatures = Vec::with_capacity(count);
        for number in 1..=count {
            let url = self.url(key, &format!("partNumber={number}&uploadId={}", encode(upload)));
            let mut params = self.sign("PUT", &url, Signed::Url { valid }, now)?;
            let signature = params.pop().filter(|(name, _)| name == "X-Amz-Signature");
            signatures.push(signature.ok_or_else(unsigned)?.1);
            if shared.is_empty() {
                shared = self.url(key, &format!("uploadId={}&{}", encode(upload), pairs(&params)));
            }
        }
        Ok((shared, signatures))
    }

    /// A URL that downloads the object under this name, for a short time.
    pub fn download_url(&self, key: &str, name: &str, valid: Duration) -> Result<String, StorageError> {
        let disposition = encode(&format!("attachment; filename=\"{name}\""));
        let url = self.url(key, &format!("response-content-disposition={disposition}"));
        let params = self.sign("GET", &url, Signed::Url { valid }, SystemTime::now())?;
        Ok(format!("{url}&{}", pairs(&params)))
    }

    fn url(&self, key: &str, query: &str) -> String {
        let Place { endpoint, bucket, .. } = self.place;
        let slash = if key.is_empty() { "" } else { "/" };
        let mark = if query.is_empty() { "" } else { "?" };
        format!("{endpoint}/{bucket}{slash}{key}{mark}{query}")
    }

    /// A signed request to the checked address, that follows no redirect and shows its URL in no log.
    fn prepare(
        &self,
        operation: Operation,
        key: &str,
        query: &str,
        body: &[u8],
        time: Duration,
    ) -> Result<PendingRequest, StorageError> {
        let url = self.url(key, query);
        let mut request = match operation {
            Operation::Write => client::put(&url).body(body.to_vec(), "text/plain"),
            Operation::WritePart => client::put(&url).body(body.to_vec(), "application/octet-stream"),
            Operation::Begin => client::post(&url).body(Vec::new(), "application/octet-stream"),
            Operation::Complete => client::post(&url).body(body.to_vec(), "application/xml"),
            Operation::Read | Operation::ListParts | Operation::ListUploads => client::get(&url),
            Operation::Size => client::head(&url),
            Operation::Delete | Operation::Abort => client::delete(&url),
        };
        let method = operation.method();
        for (name, value) in self.sign(method, &url, Signed::Headers { body }, SystemTime::now())? {
            request = request.header(&name, value);
        }
        if let Some(host) = &self.host {
            request = host.pin(request, Instant::now() + time);
        }
        Ok(request
            .timeout(time)
            .redact_url()
            .header("accept-encoding", "identity")
            .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none())))
    }

    /// The answer's body, the object's length for [`Operation::Size`], or the tag of a part.
    async fn send(&self, operation: Operation, key: &str, query: &str, body: &[u8]) -> Result<String, StorageError> {
        let (time, limit) = match operation {
            Operation::Complete => (COMPLETE_TIMEOUT, ANSWER_LIMIT),
            Operation::WritePart => (PART_TIMEOUT, ANSWER_LIMIT),
            Operation::ListParts | Operation::ListUploads => (TIMEOUT, LIST_LIMIT),
            _ => (TIMEOUT, ANSWER_LIMIT),
        };
        let request = self.prepare(operation, key, query, body, time)?;

        // The streaming client's own timeout resets for each chunk.
        let answer = timeout(time, async {
            let response = request.stream().await?;
            let status = response.status().as_u16();
            if operation == Operation::Size && status == 200 {
                let length = response.header("content-length").unwrap_or_default();
                return Ok((status, length.as_bytes().to_vec()));
            }
            if operation == Operation::WritePart && status == 200 {
                let tag = response.header("etag").unwrap_or_default();
                return Ok((status, tag.as_bytes().to_vec()));
            }
            let mut chunks = response.chunks();
            let mut bytes = Vec::new();
            while let Some(chunk) = chunks.try_next().await? {
                let room = limit - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
                if bytes.len() == limit {
                    break;
                }
            }
            Ok::<_, client::Error>((status, bytes))
        })
        .await;

        match answer {
            Ok(Ok((200..=299, bytes))) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Ok(Ok((status, bytes))) => Err(self.explain(operation, status, error_code(&bytes).as_deref())),
            Ok(Err(error)) => Err(self.no_answer(&error)),
            Err(_) => Err(self.too_slow()),
        }
    }

    fn no_answer(&self, error: &client::Error) -> StorageError {
        if error.is_timeout() {
            return self.too_slow();
        }
        StorageError {
            unsure: true,
            ..StorageError::new(format!(
                "Could not connect to {}. Check the endpoint and its HTTPS certificate.",
                self.host_name()
            ))
            .about("endpoint")
        }
    }

    pub fn too_slow(&self) -> StorageError {
        StorageError {
            unsure: true,
            slow: true,
            ..StorageError::new(format!("{} took too long to answer. Try again.", self.host_name())).about("endpoint")
        }
    }

    /// The headers or query parameters that sign a request, the signature last.
    fn sign(
        &self,
        method: &str,
        url: &str,
        signed: Signed<'_>,
        now: SystemTime,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let keys = self.place.keys;
        let identity = Credentials::new(&*keys.access_key, &*keys.secret_key, None, None, "storage-connection").into();
        // S3 signs the path exactly as sent, and needs the body's hash in a header.
        let mut settings = SigningSettings::default();
        settings.percent_encoding_mode = PercentEncodingMode::Single;
        settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
        let body = match signed {
            Signed::Headers { body } => {
                settings.payload_checksum_kind = PayloadChecksumKind::XAmzSha256;
                SignableBody::Bytes(body)
            }
            Signed::Url { valid } => {
                settings.signature_location = SignatureLocation::QueryParams;
                settings.expires_in = Some(valid);
                SignableBody::UnsignedPayload
            }
        };
        let params = v4::SigningParams::builder()
            .identity(&identity)
            .region(self.place.region)
            .name("s3")
            .time(now)
            .settings(settings)
            .build()
            .map_err(|_| unsigned())?
            .into();
        let request = SignableRequest::new(method, url, std::iter::empty(), body).map_err(|_| unsigned())?;
        let (instructions, _) = sign(request, &params).map_err(|_| unsigned())?.into_parts();

        let headers = instructions
            .headers()
            .map(|(name, value)| (name.to_owned(), value.to_owned()));
        let params = instructions
            .params()
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.to_string()));
        Ok(headers.chain(params).collect())
    }

    fn explain(&self, operation: Operation, status: u16, code: Option<&str>) -> StorageError {
        let Place { bucket, region, .. } = self.place;
        let verb = operation.verb();
        let missing = matches!(code, Some("NoSuchUpload" | "NoSuchKey"))
            || (status == 404 && code.is_none() && operation == Operation::Size);
        let message = match (status, code) {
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
            // A key for one Space has "Read" or "Read/Write/Delete" there, and no rights with the names of S3.
            (403, _) if is_cloud_storage(&self.host_name()) => format!(
                "The key may not {verb} {bucket}. In DigitalOcean, open the access keys of Spaces, edit the permissions of this key, and choose Read/Write/Delete for {bucket}."
            ),
            (403, _) => format!(
                "The key may not {verb} {bucket}. That needs {}. Let the key read, write, list and delete there.",
                operation.right()
            ),
            (_, Some("NoSuchUpload")) => {
                format!("The unfinished upload is no longer in {bucket}. A clean-up rule of the bucket can remove it.")
            }
            (404, _) if operation != Operation::Read => {
                format!("Could not find the bucket {bucket}. Check the bucket name and the endpoint.")
            }
            (404, _) => "The test file was gone before Sokmo could read it. Try again.".to_owned(),
            (429 | 500..=599, _) => {
                format!("The storage service has a problem right now (HTTP {status}). Try again in a few minutes.")
            }
            (_, Some(code)) => format!("Could not {verb} {bucket}: the storage service answered HTTP {status} ({code})."),
            (_, None) => format!("Could not {verb} {bucket}: the storage service answered HTTP {status}."),
        };
        let field = match (status, code) {
            (_, Some("SignatureDoesNotMatch")) => Some("secret_key"),
            (_, Some("RequestTimeTooSkewed")) => None,
            (_, Some("NoSuchBucket")) => Some("bucket"),
            (_, Some("AuthorizationHeaderMalformed" | "InvalidRegion" | "PermanentRedirect" | "TemporaryRedirect"))
            | (300..=399, _) => Some("region"),
            (401 | 403, _) => Some("access_key"),
            (404, _) if operation != Operation::Read => Some("bucket"),
            _ => None,
        };
        StorageError {
            message,
            missing,
            refused: matches!(status, 401 | 403) && code != Some("RequestTimeTooSkewed"),
            unsure: status >= 500,
            slow: false,
            field,
        }
    }

    fn host_name(&self) -> String {
        self.place.host_name()
    }
}

fn unsigned() -> StorageError {
    StorageError::new("Could not sign the request. Check the region and keys.")
}

/// Something that is already gone needs no removal.
fn done(result: Result<String, StorageError>) -> Result<(), StorageError> {
    match result {
        Err(error) if !error.missing => Err(error),
        _ => Ok(()),
    }
}

/// Percent-encodes everything but the characters the signature leaves alone.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn pairs(params: &[(String, String)]) -> String {
    let pairs: Vec<_> = params
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect();
    pairs.join("&")
}

/// The contents of the first `<name>`. S3's answers are flat lists without attributes there.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    blocks(xml, name).next()
}

fn blocks<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let (start, end) = (format!("<{name}>"), format!("</{name}>"));
    let mut rest = xml;
    std::iter::from_fn(move || {
        let (block, after) = rest.split_once(&start)?.1.split_once(&end)?;
        rest = after;
        Some(block)
    })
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
    fn lists_are_read_in_order_and_values_cannot_leave_the_query() {
        let xml = "<R><IsTruncated>false</IsTruncated><Part><PartNumber>1</PartNumber></Part><Part><PartNumber>2</PartNumber></Part></R>";
        let numbers: Vec<_> = blocks(xml, "Part").filter_map(|part| tag(part, "PartNumber")).collect();
        assert_eq!(numbers, ["1", "2"]);
        assert_eq!((tag(xml, "IsTruncated"), tag(xml, "Upload")), (Some("false"), None));
        assert_eq!(encode("a/b+c=&\"é~"), "a%2Fb%2Bc%3D%26%22%C3%A9~");
    }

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
