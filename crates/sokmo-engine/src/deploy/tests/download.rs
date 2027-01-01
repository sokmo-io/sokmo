use super::*;

// Total time and time to first byte, in seconds.
const SLOW: &str = "4.250001 4.000000";
const FAST: &str = "4.250000 4.000000";

#[test]
fn the_download_step_names_the_store_without_the_signature() {
    let plan = plan(Runtime::Rust);
    assert_eq!(
        plan.command(keys::DOWNLOAD).unwrap().display,
        format!("download https://artifacts.example.net/a.zip?… into releases/{NEW}")
    );
}

#[tokio::test]
async fn a_large_artifact_downloads_in_parallel_ranges_and_arrives_whole() {
    downloads_in_parts(9, SLOW, 33).await;
}

#[tokio::test]
async fn a_small_artifact_downloads_in_fewer_ranges() {
    downloads_in_parts(0, SLOW, 1).await;
    downloads_in_parts(1, SLOW, 5).await;
    downloads_in_parts(3, SLOW, 13).await;
}

#[tokio::test]
async fn a_fast_store_gets_one_request_for_a_small_remainder() {
    downloads_in_parts(7, FAST, 2).await;
    downloads_in_parts(1, "0.000000 0.000000", 2).await;
}

#[tokio::test]
async fn a_fast_store_gets_one_request_per_started_64_mib_after_the_probe() {
    const CHUNK: u64 = 64 * 1024 * 1024;
    for (rest, requests) in [(CHUNK, 1), (CHUNK + 1, 2), (20 * CHUNK, 20), (32 * CHUNK + 1, 32)] {
        let lab = Lab::new("fast-large");
        let (release, _) = store(&lab, 1, FAST);
        // Advertise a large file and stop after recording the requests for the rest.
        std::fs::write(lab.root.join("range"), format!("bytes 0-262143/{}", rest + 262144)).unwrap();
        std::fs::write(lab.root.join("second"), "206\n307").unwrap();
        let (outcome, lines) = deploy(&lab, release).await;
        let calls = std::fs::read_to_string(lab.root.join("calls")).unwrap();
        assert_eq!(calls.matches("--range ").count(), 1 + requests, "{calls}");
        assert!(php::stopped(&outcome, "download").contains("307"), "{lines}");
    }
}

async fn downloads_in_parts(mebibytes: usize, timing: &str, parts: usize) {
    let lab = Lab::new("ranges");
    let (release, bytes) = store(&lab, mebibytes, timing);
    let (outcome, lines) = deploy(&lab, release).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{lines:#?}");
    let arrived = std::fs::read(lab.root.join("site/current/public/build/big.bin")).unwrap();
    assert!(arrived == bytes, "the parts join back into the same bytes");
    let calls = std::fs::read_to_string(lab.root.join("calls")).unwrap();
    assert_eq!(calls.matches("--range ").count(), parts, "{calls}");
    let first = calls.lines().next().unwrap();
    assert!(first.contains("--range 0-262143 "), "{first}");
    assert!(calls.lines().all(|call| call.contains("--show-error")), "{calls}");
    assert!(first.contains("%{time_total} %{time_starttransfer}"), "{first}");
    assert_eq!(calls.lines().count(), parts.min(2), "{calls}");
    assert!(
        calls
            .lines()
            .all(|call| call.starts_with("lower ") && !call.contains("planted") && !call.contains("file://"))
    );
    if parts > 1 {
        let join = std::fs::read_to_string(lab.root.join("join")).unwrap();
        assert!(join.contains("/.part0"), "{join}");
        assert_eq!(join.split_whitespace().count(), parts, "{join}");
    }
    if parts > 2 {
        let rest = calls.lines().nth(1).unwrap();
        assert!(rest.contains("--parallel-immediate"));
        assert!(rest.split(" --next ").all(|part| part.contains("--http1.1")));
        assert!(calls.contains("--parallel ") && calls.contains("--fail-early"));
    }
    assert!(lines.contains(&format!("in {parts} part")), "{lines}");
    assert!(!lines.contains("planted"));
    assert!(hidden_entries(&lab.root.join("site/releases")).is_empty());
    assert!(
        hidden_entries(&lab.root.join("site/current"))
            .iter()
            .all(|name| name == ".env" || name.starts_with(".sokmo-"))
    );
}

#[tokio::test]
async fn a_local_file_downloads_whole_without_a_range() {
    let lab = Lab::new("local");
    let (release, _) = artifact(&lab, 1);
    write_exec(
        &lab.root.join("bin/curl"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> ../calls\nexec /usr/bin/curl \"$@\"\n",
    );
    let (outcome, lines) = deploy(&lab, release).await;
    assert!(php::succeeded(&outcome) && lines.contains("in 1 part"), "{lines}");
    let calls = std::fs::read_to_string(lab.root.join("calls")).unwrap();
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(!calls.contains("--range"), "{calls}");
}

#[tokio::test]
async fn a_store_that_ignores_ranges_sends_the_release_only_once() {
    let lab = Lab::new("whole");
    let (release, _) = store(&lab, 2, FAST);
    std::fs::write(lab.root.join("whole"), "").unwrap();
    let (outcome, lines) = deploy(&lab, release).await;
    assert!(matches!(outcome, DeployOutcome::Succeeded { .. }), "{lines}");
    assert_eq!(
        std::fs::read_to_string(lab.root.join("calls")).unwrap().lines().count(),
        1
    );
    assert!(lines.contains("in 1 part"));
}

#[tokio::test]
async fn an_unusable_range_gets_one_whole_request_and_keeps_any_known_size() {
    for (start, total, wrong) in [(0, "*", false), (1, "actual", false), (1, "999999", true)] {
        let lab = Lab::new("fallback");
        let (release, _) = store(&lab, 1, FAST);
        let size = std::fs::metadata(lab.root.join(format!("artifacts/{}.tar.gz", sha(1))))
            .unwrap()
            .len();
        let total = total.replace("actual", &size.to_string());
        std::fs::write(lab.root.join("range"), format!("bytes {start}-262143/{total}")).unwrap();
        let (outcome, lines) = deploy(&lab, release).await;
        let calls = std::fs::read_to_string(lab.root.join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 2, "{calls}");
        assert!(!calls.lines().nth(1).unwrap().contains("--range"));
        if wrong {
            assert!(php::stopped(&outcome, "download").contains("wrong size"), "{lines}");
        } else {
            assert!(php::succeeded(&outcome) && lines.contains("in 1 part"), "{lines}");
        }
    }
}

#[tokio::test]
async fn other_statuses_stop_the_download_with_the_number() {
    for status in ["204", "302", "304", "403"] {
        let lab = Lab::new("status");
        let exit = if status == "403" { 22 } else { 0 };
        write_exec(
            &lab.root.join("bin/curl"),
            &format!("#!/bin/sh\necho '{status} {FAST}'\nexit {exit}\n"),
        );
        let (outcome, lines) = deploy(&lab, release(NEW)).await;
        assert!(
            php::stopped(&outcome, "download").contains(&format!("HTTP {status}")),
            "{lines}"
        );
        assert!(!lines.contains("s3cret"));
    }
}

#[tokio::test]
async fn no_response_keeps_the_curl_error_without_an_http_status() {
    for exit in [0, 28] {
        let lab = Lab::new("no-response");
        write_exec(
            &lab.root.join("bin/curl"),
            &format!("#!/bin/sh\necho 'curl: (28) Operation timed out' >&2\necho '000 4 0'\nexit {exit}\n"),
        );
        let (outcome, lines) = deploy(&lab, release(NEW)).await;
        let reason = php::stopped(&outcome, "download");
        let failed = "A part of the artifact download failed. Try the deploy again.";
        assert!(reason.contains(failed), "{reason}");
        assert!(
            lines
                .split_once("curl: (28) Operation timed out")
                .is_some_and(|(_, after)| after.contains(failed)),
            "{lines}"
        );
        assert!(!lines.contains("HTTP 000") && !reason.contains("HTTP 000"));
        assert!(!lines.contains("s3cret"));
    }
}

#[tokio::test]
async fn a_failed_range_stops_the_deploy_before_the_switch() {
    let lab = Lab::new("failed-range");
    let old = lab.artifact(OLD, Runtime::Rust, true);
    assert!(matches!(deploy(&lab, old).await.0, DeployOutcome::Succeeded { .. }));
    let (release, _) = store(&lab, 4, SLOW);
    std::fs::write(
        lab.root.join("fail-part"),
        format!("url = \"file://{}/missing?sig=planted\"\n", lab.root.display()),
    )
    .unwrap();
    let (outcome, lines) = deploy(&lab, release).await;
    assert!(php::stopped(&outcome, "download").contains("part"), "{lines}");
    assert!(lines.contains("curl:") && lines.contains("(37)"), "{lines}");
    assert!(!lines.contains("planted") && !lines.contains("SHA-256"));
    assert_eq!(lab.current(), format!("releases/{OLD}"));
    assert_eq!(lab.releases(), [OLD]);
    assert!(hidden_entries(&lab.root.join("site/releases")).is_empty());
}

#[tokio::test]
async fn an_invalid_range_size_stops_before_more_requests() {
    let lab = Lab::new("invalid-size");
    let (release, _) = store(&lab, 1, SLOW);
    std::fs::write(lab.root.join("range"), "bytes 0-262143/99999999999999999999999999999").unwrap();
    let (outcome, _) = deploy(&lab, release).await;
    assert!(php::stopped(&outcome, "download").contains("size"));
    assert_eq!(
        std::fs::read_to_string(lab.root.join("calls")).unwrap().lines().count(),
        1
    );
}

#[tokio::test]
async fn a_short_download_stops_before_the_digest_check() {
    let lab = Lab::new("short");
    let (release, _) = store(&lab, 3, SLOW);
    std::fs::write(lab.root.join("short"), "").unwrap();
    let (outcome, lines) = deploy(&lab, release).await;
    assert!(php::stopped(&outcome, "download").contains("wrong size"), "{lines}");
    assert!(!lines.contains("SHA-256"));
}

/// Real curl, and a store that hangs up in the middle of the first answer for every range.
#[test]
fn a_connection_that_breaks_is_tried_again() {
    use std::io::{BufRead, BufReader, Write};

    let bytes: Vec<u8> = (0..300_000_u32).map(|n| (n % 251) as u8).collect();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let file = bytes.clone();
    std::thread::spawn(move || {
        let mut broken = std::collections::HashSet::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap())
                .lines()
                .map_while(Result::ok);
            let head: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
            let range = head.iter().find_map(|line| line.strip_prefix("Range: bytes=")).unwrap();
            let (from, to) = range.split_once('-').unwrap();
            let (from, to) = (from.parse::<usize>().unwrap(), to.parse::<usize>().unwrap());
            let part = &file[from..=to.min(file.len() - 1)];
            let length = part.len();
            let sent = if broken.insert(from) { length / 2 } else { length };
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {length}\r\nConnection: close\r\n\
                 Content-Range: bytes {from}-{}/{}\r\n\r\n",
                from + length - 1,
                file.len()
            )
            .unwrap();
            stream.write_all(&part[..sent]).unwrap();
        }
    });
    let lab = Lab::new("breaks");
    std::fs::create_dir_all(&lab.root).unwrap();
    let script = include_str!("../download.sh").replace("{scheme}", "=http");
    let mut shell = std::process::Command::new("bash")
        .args(["-c", &format!("fail() {{ echo \"$1\" >&2; exit 1; }}\n{script}")])
        .env("tmp", &lab.root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let url = format!("url = \"http://{address}/a\"\n");
    shell.stdin.take().unwrap().write_all(url.as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success());
    assert!(std::fs::read(lab.root.join(".artifact")).unwrap() == bytes);
}

async fn deploy(lab: &Lab, release: Release) -> (DeployOutcome, String) {
    let plan = lab.plan(Runtime::Rust, release, fast());
    let mut lines = Vec::new();
    let outcome = run_deploy(&plan, &lab.runner(), &FakeHealthChecker::always(200), &mut |e| {
        lines.push(e)
    })
    .await;
    (outcome, format!("{lines:?}"))
}

// Let curl read real ranges from a local file and supply the HTTPS store's replies.
fn store(lab: &Lab, mebibytes: usize, timing: &str) -> (Release, Vec<u8>) {
    let (mut release, bytes) = artifact(lab, mebibytes);
    let local = release
        .artifact_url
        .replace("https://example.com/build?sig=planted".into())
        .unwrap();
    std::fs::write(lab.root.join("source"), curl_url_config(&local)).unwrap();
    write_exec(
        &lab.root.join("bin/nice"),
        r#"#!/bin/sh
[ "$1" = -n ] && [ "$2" -gt 0 ] || exit 1
shift 2
if [ "$1" = cat ]; then echo "$*" > ../join; fi
export priority=lower
exec "$@"
"#,
    );
    write_exec(
        &lab.root.join("bin/curl"),
        &format!(
            r#"#!/bin/sh
set -e
printf '%s %s\n' "$priority" "$*" >> ../calls
file=../artifacts/{}.tar.gz
prev=
count=0
header=
for arg in "$@"; do
  shift
  case "$prev" in
    --proto|--proto-redir) arg='=file' ;;
    --config)
      count=$((count + 1))
      arg=../source
      if [ "$count" -eq 2 ] && [ -f ../fail-part ]; then arg=../fail-part; fi ;;
    --write-out)
      case "$arg" in *'%header{{content-range}}'*) header=yes ;; esac
      arg='206\n' ;;
  esac
  prev=$arg
  set -- "$@" "$arg"
done
case " $* " in
  *" --range 0-"*)
    if [ -f ../whole ]; then
      while [ "$1" != --output ]; do shift; done
      cp "$file" "$2"
      echo '200 {timing}'
    else
      /usr/bin/curl "$@" >/dev/null
      size=$(wc -c < "$file" | tr -d ' ')
      end=$((size - 1))
      [ "$end" -lt 262144 ] || end=262143
      [ ! -f ../short ] || size=$((size + 1))
      range="ByTeS 0-$end/$size"
      [ ! -f ../range ] || range=$(cat ../range)
      echo "206 {timing} ${{header:+$range}}"
    fi
    exit 0 ;;
esac
if [ -f ../second ]; then cat ../second; exit 0; fi
exec /usr/bin/curl "$@"
"#,
            sha(1)
        ),
    );
    (release, bytes)
}

fn artifact(lab: &Lab, mebibytes: usize) -> (Release, Vec<u8>) {
    // Bytes that do not compress, so the artifact is as big as they are.
    let sha = sha(1);
    let big = lab.root.join("staging").join(&sha).join("public/build/big.bin");
    std::fs::create_dir_all(big.parent().unwrap()).unwrap();
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let bytes: Vec<u8> = (0..mebibytes * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect();
    std::fs::write(&big, &bytes).unwrap();
    let mut release = lab.artifact(&sha, Runtime::Rust, true);
    release.artifact_sha256 = Some(file_sha256(
        release.artifact_url.as_ref().unwrap().trim_start_matches("file://"),
    ));
    release.artifact_url.as_mut().unwrap().push_str("?sig=planted");
    (release, bytes)
}
