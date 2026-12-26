//! A small S3 server on this machine. It checks every signature with its own code, not the signer's.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use app::models::{StorageConnection, StorageKeys, Team};
use laravel::Application;
use laravel::model::create;
use sha2::{Digest, Sha256};

pub const ACCESS_KEY: &str = "TESTACCESSKEY0000WXYZ";
pub const SECRET_KEY: &str = "test+secret/key=0123456789";
pub const REGION: &str = "eu-west-1";
pub const BUCKET: &str = "acme-files";

/// Parts in one page of a list, few so a test needs several pages.
const PAGE: usize = 2;

/// How the fake server misbehaves.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Works,
    /// Answers `method` with this status and S3 error code, and repeats the access key in the message.
    Refuses(&'static str, u16, &'static str),
    /// Works, but answers a read of an object whose path contains the first with this status and S3 error code.
    RefusesObject(&'static str, u16, &'static str),
    /// Answers everything with 403.
    RefusesAll,
    /// Works, but answers a list of an upload's parts with this status and S3 error code.
    RefusesParts(u16, &'static str),
    /// Works, but always lists the first parts of an upload, and says that there are more.
    RepeatsParts,
    /// Works, but lists one of the bucket's uploads and says whether there are more.
    ShortLists,
    /// Works, but answers a list of the bucket's uploads with this status and S3 error code.
    RefusesUploads(u16, &'static str),
    /// Sends `method` to another address.
    Redirects(&'static str),
    /// Never stops answering a read.
    Floods,
    Hangs,
    /// Answers `method` only after it behaves in another way.
    Holds(&'static str),
    /// Starts the answer to a completed upload with 200 and then fails.
    FailsLate,
    /// Completes an upload, but the answer gets lost.
    CompletesInSilence,
    /// Deletes an object, but the answer gets lost.
    DeletesInSilence,
    /// Works, but changes the last byte of an object that it puts together.
    ChangesObjects,
    /// Works, but keeps only the start of each part.
    ShortensParts,
    /// Works, but answers so many parts with 500 first.
    FailsParts(usize),
    /// Does nothing for these methods, and does not answer them.
    Ignores(&'static [&'static str]),
}

#[derive(Default)]
pub struct Contents {
    /// By path, with the bucket.
    pub objects: HashMap<String, Vec<u8>>,
    /// Unfinished uploads by ID: their path, and their parts.
    pub uploads: BTreeMap<String, (String, BTreeMap<usize, Vec<u8>>)>,
    opened: usize,
    failed: usize,
}

pub struct FakeS3 {
    pub endpoint: String,
    contents: Arc<Mutex<Contents>>,
    seen: Arc<Mutex<Vec<String>>>,
    mode: Arc<Mutex<Mode>>,
}

impl FakeS3 {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = Self {
            endpoint,
            contents: Arc::default(),
            seen: Arc::default(),
            mode: Arc::new(Mutex::new(Mode::Works)),
        };
        let (contents, seen, mode) = (server.contents.clone(), server.seen.clone(), server.mode.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &mode, &contents, &seen);
            }
        });
        server
    }

    /// Changes how it behaves and starts empty.
    pub fn set(&self, mode: Mode) {
        self.behave(mode);
        self.seen.lock().unwrap().clear();
        *self.contents() = Contents::default();
    }

    /// Changes how it behaves and keeps what it has.
    pub fn behave(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }

    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    pub fn contents(&self) -> MutexGuard<'_, Contents> {
        self.contents.lock().unwrap()
    }

    pub fn is_empty(&self) -> bool {
        let contents = self.contents();
        contents.objects.is_empty() && contents.uploads.is_empty()
    }
}

/// Sends one request without the panel's client, as a server or a browser does.
pub fn send(method: &str, url: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let (host, path) = url.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    write!(
        stream,
        "{method} /{path} HTTP/1.1\r\nhost: {host}\r\ncontent-length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let end = answer.windows(4).position(|bytes| bytes == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&answer[9..12]).parse().unwrap();
    (status, answer.split_off(end + 4))
}

fn answer(mut stream: TcpStream, behaves: &Mutex<Mode>, contents: &Mutex<Contents>, seen: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap().to_owned(), parts.next().unwrap().to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    seen.lock().unwrap().push(format!("{method} {target}"));
    let mut mode = *behaves.lock().unwrap();
    while matches!(mode, Mode::Holds(held) if held == method) {
        std::thread::sleep(Duration::from_millis(10));
        mode = *behaves.lock().unwrap();
    }

    let error =
        |code: &str| format!("<Error><Code>{code}</Code><Message>{ACCESS_KEY} is wrong</Message></Error>").into_bytes();
    let (status, location, body) = match mode {
        Mode::Refuses(refused, status, code) if refused == method => (status, None, error(code)),
        Mode::RefusesObject(path, status, code) if method == "GET" && target.contains(path) => {
            // Without a code, as a service answers that says nothing else.
            (status, None, if code.is_empty() { Vec::new() } else { error(code) })
        }
        Mode::RefusesAll => (403, None, error("AccessDenied")),
        Mode::RefusesParts(status, code) if method == "GET" && target.contains("uploadId=") => {
            (status, None, error(code))
        }
        Mode::RepeatsParts if method == "GET" && target.contains("uploadId=") => {
            let list: String = (1..=PAGE).map(|number| listed(number, b"a")).collect();
            let list = format!("<R><IsTruncated>true</IsTruncated>{list}</R>");
            (200, None, list.into_bytes())
        }
        Mode::RefusesUploads(status, code) if method == "GET" && target.contains("uploads=") => {
            (status, None, error(code))
        }
        Mode::FailsParts(times) if method == "PUT" && contents.lock().unwrap().failed < times => {
            contents.lock().unwrap().failed += 1;
            (500, None, error("InternalError"))
        }
        Mode::Ignores(methods) if methods.contains(&method.as_str()) => return,
        Mode::Redirects(target) => (307, Some(target), error("TemporaryRedirect")),
        Mode::Hangs => {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                drop(stream);
            });
            return;
        }
        Mode::Floods if method == "GET" => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n");
            while stream.write_all(&[b'a'; 4096]).is_ok() {}
            return;
        }
        _ if !signed(&method, &target, &headers, &body) => (403, None, error("SignatureDoesNotMatch")),
        _ => {
            let completes = method == "POST" && target.contains("uploadId=");
            if completes && mode == Mode::FailsLate {
                (200, None, error("InternalError"))
            } else {
                let most = if mode == Mode::ShortLists { 1 } else { 1000 };
                let mut body = body;
                if mode == Mode::ShortensParts && target.contains("partNumber=") {
                    body.pop();
                }
                let done = act(&method, &target, body, &mut contents.lock().unwrap(), most);
                if mode == Mode::ChangesObjects && completes {
                    let mut contents = contents.lock().unwrap();
                    let last = contents.objects.values_mut().filter_map(|object| object.last_mut());
                    last.for_each(|byte| *byte ^= 1);
                }
                let deletes = method == "DELETE" && mode == Mode::DeletesInSilence;
                if deletes || (completes && mode == Mode::CompletesInSilence) {
                    return;
                }
                match done {
                    Ok((status, body)) => (status, None, body),
                    Err((status, code)) => (status, None, error(code)),
                }
            }
        }
    };
    let location = location.map_or(String::new(), |url| format!("location: {url}\r\n"));
    let tag = if method == "PUT" {
        "etag: \"0123456789abcdef\"\r\n"
    } else {
        ""
    };
    let head = format!(
        "HTTP/1.1 {status} Answer\r\nconnection: close\r\n{location}{tag}content-length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| {
        if method == "HEAD" {
            Ok(())
        } else {
            stream.write_all(&body)
        }
    });
}

type Answer = Result<(u16, Vec<u8>), (u16, &'static str)>;

fn act(method: &str, target: &str, body: Vec<u8>, contents: &mut Contents, most: usize) -> Answer {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    let path = path.to_owned();
    let get = |name: &str| query.get(name);
    if method == "POST" && get("uploads").is_some() {
        contents.opened += 1;
        // Real IDs hold characters that a URL must escape.
        let id = format!("up/load+{}=", contents.opened);
        contents.uploads.insert(id.clone(), (path, BTreeMap::new()));
        return Ok((200, format!("<R><UploadId>{id}</UploadId></R>").into_bytes()));
    }
    if get("uploads").is_some() {
        let prefix = get("prefix").unwrap();
        let found: Vec<String> = contents
            .uploads
            .iter()
            .filter_map(|(id, (path, _))| Some((id, path.strip_prefix(&format!("/{BUCKET}/"))?)))
            .filter(|(_, key)| key.starts_with(prefix.as_str()))
            .map(|(id, key)| format!("<Upload><Key>{key}</Key><UploadId>{id}</UploadId></Upload>"))
            .collect();
        let (more, list) = (found.len() > most, found[..found.len().min(most)].concat());
        let list = format!("<R><IsTruncated>{more}</IsTruncated>{list}</R>");
        return Ok((200, list.into_bytes()));
    }
    if let Some(id) = get("uploadId") {
        let upload = contents.uploads.get_mut(id).filter(|(of, _)| *of == path);
        let (_, parts) = upload.ok_or((404, "NoSuchUpload"))?;
        return match method {
            "PUT" => {
                parts.insert(get("partNumber").unwrap().parse().unwrap(), body);
                Ok((200, Vec::new()))
            }
            "GET" => {
                let after: usize = get("part-number-marker").unwrap().parse().unwrap();
                let rest: Vec<_> = parts.iter().filter(|(number, _)| **number > after).collect();
                let more = rest.len() > PAGE;
                let list: String = rest
                    .iter()
                    .take(PAGE)
                    .map(|(number, part)| listed(**number, part))
                    .collect();
                Ok((
                    200,
                    format!("<R><IsTruncated>{more}</IsTruncated>{list}</R>").into_bytes(),
                ))
            }
            "DELETE" => {
                contents.uploads.remove(id);
                Ok((204, Vec::new()))
            }
            _ => {
                let wanted: String = parts
                    .iter()
                    .map(|(number, part)| {
                        format!(
                            "<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag></Part>",
                            etag(part)
                        )
                    })
                    .collect();
                if !String::from_utf8(body).unwrap().contains(&format!(">{wanted}</")) {
                    return Err((400, "InvalidPart"));
                }
                let (path, parts) = contents.uploads.remove(id).unwrap();
                contents.objects.insert(path, parts.into_values().flatten().collect());
                Ok((200, b"<R></R>".to_vec()))
            }
        };
    }
    match method {
        "PUT" => {
            contents.objects.insert(path, body);
            Ok((200, Vec::new()))
        }
        "GET" | "HEAD" => contents
            .objects
            .get(&path)
            .map(|body| (200, body.clone()))
            .ok_or((404, "NoSuchKey")),
        _ => {
            contents.objects.remove(&path);
            Ok((204, Vec::new()))
        }
    }
}

fn etag(part: &[u8]) -> String {
    format!("&quot;{}&quot;", &hex::encode(Sha256::digest(part))[..32])
}

fn listed(number: usize, part: &[u8]) -> String {
    format!(
        "<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag><Size>{}</Size></Part>",
        etag(part),
        part.len()
    )
}

/// Signature version 4 in the headers or in the query, worked out from the specification.
fn signed(method: &str, target: &str, headers: &HashMap<String, String>, body: &[u8]) -> bool {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut pairs: Vec<&str> = query.split('&').filter(|pair| !pair.is_empty()).collect();
    pairs.sort_unstable();
    let values: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    let authorization = headers.get("authorization").cloned().unwrap_or_default();
    let (at, credential, names, signature, hash) = if let Some(signature) = values.get("X-Amz-Signature") {
        pairs.retain(|pair| !pair.starts_with("X-Amz-Signature="));
        let get = |name: &str| values.get(name).cloned().unwrap_or_default();
        let expires: u64 = get("X-Amz-Expires").parse().unwrap_or(0);
        if get("X-Amz-Algorithm") != "AWS4-HMAC-SHA256" || !(1..=604_800).contains(&expires) {
            return false;
        }
        (
            get("X-Amz-Date"),
            get("X-Amz-Credential"),
            get("X-Amz-SignedHeaders"),
            signature.clone(),
            "UNSIGNED-PAYLOAD".to_owned(),
        )
    } else {
        let part = |name: &str| {
            let mut parts = authorization.split([' ', ',']);
            parts
                .find_map(|part| part.strip_prefix(name))
                .unwrap_or_default()
                .to_owned()
        };
        let hash = hex::encode(Sha256::digest(body));
        let Some(at) = headers.get("x-amz-date") else {
            return false;
        };
        if headers.get("x-amz-content-sha256") != Some(&hash) {
            return false;
        }
        (
            at.clone(),
            part("Credential="),
            part("SignedHeaders="),
            part("Signature="),
            hash,
        )
    };
    let Some(day) = at.get(..8) else {
        return false;
    };
    let scope = format!("{day}/{REGION}/s3/aws4_request");
    if credential != format!("{ACCESS_KEY}/{scope}") || !names.split(';').any(|name| name == "host") {
        return false;
    }
    let canonical_headers: String = names
        .split(';')
        .map(|name| format!("{name}:{}\n", headers[name]))
        .collect();
    let query = pairs.join("&");
    let canonical = format!("{method}\n{path}\n{query}\n{canonical_headers}\n{names}\n{hash}");
    let text = format!(
        "AWS4-HMAC-SHA256\n{at}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let key = [day, REGION, "s3", "aws4_request"]
        .iter()
        .fold(format!("AWS4{SECRET_KEY}").into_bytes(), |key, part| {
            hmac(&key, part.as_bytes())
        });
    signature == hex::encode(hmac(&key, text.as_bytes()))
}

fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut block = [0; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |with: u8| block.map(|byte| byte ^ with);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

pub fn local_storage() -> Application {
    app::testing::configure()
        .with_env("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true")
        .create()
}

pub async fn connection(team: &Team, endpoint: &str) -> laravel::Result<StorageConnection> {
    create!(StorageConnection {
        team_id: team.id,
        name: "Backups",
        endpoint,
        region: REGION,
        bucket: BUCKET,
        prefix: Some("shop"),
        keys: (StorageKeys {
            access_key: ACCESS_KEY.to_owned(),
            secret_key: SECRET_KEY.to_owned(),
        }),
    })
    .await
}
