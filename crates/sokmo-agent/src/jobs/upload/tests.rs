use super::*;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// What storage does with one request, in order. After the list it accepts everything.
#[derive(Clone, Copy)]
pub enum Act {
    Accept,
    /// Answers with this status before it reads the part.
    Answer(u16),
    /// Reads half of the part and hangs up.
    HangUp,
}

/// The path each part was sent to, and the part.
type Received = Mutex<Vec<(String, Vec<u8>)>>;

/// A loopback stand-in for S3 that keeps each part whose length and MD5 are right.
pub struct Storage {
    pub url: String,
    pub parts: Arc<Received>,
    pub asked: Arc<Mutex<Vec<String>>>,
}

impl Storage {
    pub fn new(acts: impl IntoIterator<Item = Act, IntoIter: Send + 'static>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let storage = Self {
            url: format!("http://{}/acme/x.age?uploadId=planted", listener.local_addr().unwrap()),
            parts: Arc::default(),
            asked: Arc::default(),
        };
        let (parts, asked) = (storage.parts.clone(), storage.asked.clone());
        let mut acts = acts.into_iter();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                serve(stream.unwrap(), acts.next().unwrap_or(Act::Accept), &parts, &asked);
            }
        });
        storage
    }

    pub fn upload(&self, recipient: &str, parts: usize) -> Upload {
        Upload {
            recipient: recipient.into(),
            url: self.url.clone(),
            part_mib: 5,
            signatures: (1..=parts).map(|n| format!("{n:064x}")).collect(),
        }
    }

    /// The object as the panel would complete it.
    pub fn object(&self) -> Vec<u8> {
        self.parts
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, part)| part.clone())
            .collect()
    }

    fn sizes(&self) -> Vec<usize> {
        self.parts.lock().unwrap().iter().map(|(_, part)| part.len()).collect()
    }
}

fn serve(mut stream: TcpStream, act: Act, parts: &Received, asked: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        head.push(line.trim().to_owned());
    }
    let header = |name: &str| {
        let mut found = head.iter().filter_map(|line| line.split_once(": "));
        found
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_owned())
    };
    asked.lock().unwrap().push(head[0].clone());
    assert_eq!((header("transfer-encoding"), header("expect")), (None, None));
    let length: usize = header("content-length").unwrap().parse().unwrap();
    let mut status = 200;
    match act {
        Act::Answer(code) => status = code,
        Act::HangUp => {
            io::copy(&mut reader.take(length as u64 / 2), &mut io::sink()).unwrap();
            return;
        }
        Act::Accept => {
            let mut part = vec![0; length];
            reader.read_exact(&mut part).unwrap();
            assert_eq!(
                header("content-md5").unwrap(),
                BASE64_STANDARD.encode(Md5::digest(&part))
            );
            parts.lock().unwrap().push((head[0].clone(), part));
        }
    }
    let _ = write!(
        stream,
        "HTTP/1.1 {status} x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    // Hanging up on unread data resets the connection, and curl can lose the answer.
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = io::copy(&mut reader, &mut io::sink());
}

const MIB: usize = 1024 * 1024;

fn send(storage: &Storage, signed: usize, size: usize, waits: &[u64]) -> (bool, Sent) {
    let upload = storage.upload("", signed);
    let sent = Sent::default();
    let mut parts = Parts::new(&upload, &sent);
    parts.waits = waits;
    let data: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let done = data
        .chunks(70_000)
        .try_for_each(|chunk| parts.write_all(chunk))
        .and_then(|()| parts.finish());
    if done.is_ok() {
        assert!(storage.object() == data);
    }
    (done.is_ok(), sent)
}

#[test]
fn parts_are_equal_and_only_the_last_is_smaller() {
    for (size, sizes) in [
        (12 * MIB, vec![5 * MIB, 5 * MIB, 2 * MIB]),
        (10 * MIB, vec![5 * MIB, 5 * MIB]),
        (7, vec![7]),
    ] {
        let storage = Storage::new([]);
        let (done, sent) = send(&storage, 3, size, &[]);
        assert!(done);
        assert_eq!(storage.sizes(), sizes);
        assert_eq!((sent.bytes.get(), sent.problem.get()), (size as u64, None));
    }
}

#[test]
fn each_part_uses_its_own_signature() {
    let storage = Storage::new([]);
    send(&storage, 2, 6 * MIB, &[]);
    let line = |n: usize| format!("PUT /acme/x.age?uploadId=planted&partNumber={n}&X-Amz-Signature={n:064x} HTTP/1.1");
    assert_eq!(*storage.asked.lock().unwrap(), [line(1), line(2)]);
}

#[test]
fn a_part_is_tried_again_after_a_fault() {
    let storage = Storage::new([Act::HangUp, Act::Answer(503), Act::Accept, Act::Answer(400)]);
    let (done, sent) = send(&storage, 2, 6 * MIB, &[0, 0]);
    assert!(done);
    assert_eq!(sent.bytes.get(), 6 * MIB as u64);
    assert_eq!(storage.asked.lock().unwrap().len(), 5);
}

#[test]
fn a_refusal_is_judged_by_the_number_sent_to_storage() {
    for (number, problem) in [(1_001, JobProblem::UploadPartLimit), (1_002, JobProblem::UploadFailed)] {
        let storage = Storage::new([Act::Answer(400)]);
        let upload = storage.upload("", number);
        let sent = Sent::default();
        let mut parts = Parts::new(&upload, &sent);
        parts.waits = &[];
        parts.number = number - 1;
        parts.write_all(b"last").unwrap();
        assert!(parts.finish().is_err());
        assert!(storage.asked.lock().unwrap()[0].contains(&format!("&partNumber={number}&")));
        assert_eq!(sent.problem.get(), Some(problem));
    }
}

#[test]
fn only_a_refusal_of_part_1001_suggests_a_part_limit() {
    let limit = "Storage refused a part. This storage may allow only 1,000 parts per upload. \
                 Choose storage that allows 10,000 parts.";
    for (number, status, expected) in [
        (1_000, 400, JobProblem::UploadFailed.message()),
        (1_000, 404, JobProblem::UploadRefused.message()),
        (1_001, 200, ""),
        (1_001, 307, JobProblem::UploadRefused.message()),
        (1_001, 401, JobProblem::UploadRefused.message()),
        (1_001, 403, JobProblem::UploadRefused.message()),
        (1_001, 408, JobProblem::UploadFailed.message()),
        (1_001, 429, JobProblem::UploadFailed.message()),
        (1_001, 500, JobProblem::UploadFailed.message()),
        (1_001, 0, JobProblem::UploadFailed.message()),
        (1_001, 400, limit),
        (1_001, 404, limit),
        (1_001, 422, limit),
        (1_002, 422, JobProblem::UploadFailed.message()),
        (5_000, 400, JobProblem::UploadFailed.message()),
        (5_000, 404, JobProblem::UploadRefused.message()),
        (10_000, 499, JobProblem::UploadFailed.message()),
    ] {
        let problem = put_with_retries(number, &[], || Ok(status));
        assert_eq!(problem.map_or("", JobProblem::message), expected, "{number} {status}");
    }
}

#[test]
fn only_a_refusal_after_a_lost_connection_suggests_a_limit() {
    let mut answers = [Err(io::Error::from(ErrorKind::BrokenPipe).into()), Ok(200)].into_iter();
    assert_eq!(put_with_retries(1_001, &[0], || answers.next().unwrap()), None);
    let lost = || Err(io::Error::from(ErrorKind::BrokenPipe).into());
    assert_eq!(put_with_retries(1_001, &[], lost), Some(JobProblem::UploadFailed));
    let mut answers = [lost(), Ok(400)].into_iter();
    let problem = put_with_retries(1_001, &[0], || answers.next().unwrap()).unwrap();
    assert!(problem.message().contains("1,000 parts"));
}

#[test]
fn a_part_above_1000_that_arrived_damaged_is_sent_again() {
    let mut answers = [400, 400, 200].into_iter();
    assert_eq!(put_with_retries(1_500, &[0, 0], || Ok(answers.next().unwrap())), None);
    // The last answer decides.
    let mut answers = [400, 503].into_iter();
    let problem = put_with_retries(1_500, &[0], || Ok(answers.next().unwrap()));
    assert_eq!(problem, Some(JobProblem::UploadFailed));
}

#[test]
fn an_upload_that_cannot_work_ends_with_its_reason() {
    for (acts, tries, problem) in [
        (vec![Act::Answer(403)], 1, JobProblem::UploadRefused),
        (vec![Act::Answer(404)], 1, JobProblem::UploadRefused),
        (vec![Act::Answer(307)], 1, JobProblem::UploadRefused),
        (vec![Act::Answer(500); 3], 3, JobProblem::UploadFailed),
        (vec![Act::HangUp; 3], 3, JobProblem::UploadFailed),
    ] {
        let storage = Storage::new(acts);
        let (done, sent) = send(&storage, 2, 6 * MIB, &[0, 0]);
        assert!(!done);
        assert_eq!((sent.bytes.get(), sent.problem.get()), (0, Some(problem)));
        assert_eq!(storage.asked.lock().unwrap().len(), tries);
    }

    let storage = Storage::new([]);
    let (done, sent) = send(&storage, 1, 6 * MIB, &[]);
    assert!(!done);
    assert_eq!(sent.problem.get(), Some(JobProblem::TooLarge));
}

#[test]
fn storage_that_is_not_there_is_a_failed_upload() {
    let mut storage = Storage::new([]);
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    storage.url = format!("http://{closed}/acme/x.age?uploadId=u");
    let (_, sent) = send(&storage, 1, 10, &[0]);
    assert_eq!(sent.problem.get(), Some(JobProblem::UploadFailed));
}
