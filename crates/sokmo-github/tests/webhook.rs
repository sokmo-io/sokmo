//! Webhook signature verification and event parsing.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sokmo_github::webhook::{Conclusion, sign};
use sokmo_github::{
    InstallationAction, SignatureError, WebhookEvent, WorkflowRunAction, parse_event, verify_signature,
};

const PUSH: &[u8] = include_bytes!("fixtures/push.json");
const WORKFLOW_RUN: &[u8] = include_bytes!("fixtures/workflow_run_completed.json");
const INSTALLATION: &[u8] = include_bytes!("fixtures/installation_created.json");

// The example from GitHub's "Validating webhook deliveries" page.
const DOC_SECRET: &[u8] = b"It's a Secret to Everybody";
const DOC_PAYLOAD: &[u8] = b"Hello, World!";
const DOC_SIGNATURE: &str = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

#[test]
fn accepts_githubs_documented_test_vector() {
    assert_eq!(verify_signature(DOC_SECRET, DOC_PAYLOAD, Some(DOC_SIGNATURE)), Ok(()));
    assert_eq!(sign(DOC_SECRET, DOC_PAYLOAD), DOC_SIGNATURE);
}

#[test]
fn rejects_a_signature_made_with_another_secret() {
    let header = sign(b"another secret", DOC_PAYLOAD);
    assert_eq!(
        verify_signature(DOC_SECRET, DOC_PAYLOAD, Some(&header)),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn rejects_a_changed_body() {
    assert_eq!(
        verify_signature(DOC_SECRET, b"Hello, World?", Some(DOC_SIGNATURE)),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn rejects_a_missing_header() {
    assert_eq!(
        verify_signature(DOC_SECRET, DOC_PAYLOAD, None),
        Err(SignatureError::Missing)
    );
}

#[test]
fn rejects_everything_when_no_secret_is_configured() {
    let header = sign(b"", DOC_PAYLOAD);
    assert_eq!(
        verify_signature(b"", DOC_PAYLOAD, Some(&header)),
        Err(SignatureError::NoSecret)
    );
}

#[test]
fn rejects_malformed_headers() {
    let digest = DOC_SIGNATURE.trim_start_matches("sha256=");
    let sha1_style = format!("sha1={digest}");
    let short = &DOC_SIGNATURE[..DOC_SIGNATURE.len() - 2];
    let not_hex = format!("sha256={}", "z".repeat(64));

    for header in [digest, sha1_style.as_str(), short, not_hex.as_str(), "", "sha256="] {
        assert_eq!(
            verify_signature(DOC_SECRET, DOC_PAYLOAD, Some(header)),
            Err(SignatureError::Malformed),
            "header {header:?}"
        );
    }
}

#[test]
fn parses_a_push() {
    let header = sign(b"hook-secret", PUSH);
    verify_signature(b"hook-secret", PUSH, Some(&header)).unwrap();

    let WebhookEvent::Push(push) = parse_event("push", PUSH).unwrap() else {
        panic!("expected a push event");
    };

    assert_eq!(push.branch(), Some("main"));
    assert_eq!(push.after, "a3f9c2d4e5b6a7980123456789abcdef01234567");
    assert_eq!(push.repository.full_name, "acme/shop");
    assert!(!push.deleted);
    assert_eq!(push.pusher.name, "acme-dev");
    assert_eq!(push.installation.as_ref().map(|i| i.id), Some(1_234_567));

    let head = push.head_commit.as_ref().unwrap();
    assert_eq!(head.title(), "Add checkout page");
    assert_eq!(head.author.username.as_deref(), Some("acme-dev"));
}

/// A `push` has the time as a number, and every other event has it as a text.
#[test]
fn the_time_of_a_push_is_read_in_both_forms() {
    let mut json: serde_json::Value = serde_json::from_slice(PUSH).unwrap();
    for (sent, read) in [
        (serde_json::json!(1_766_656_800), Some(1_766_656_800)),
        ("2026-12-25T10:00:00Z".into(), None),
        (serde_json::Value::Null, None),
    ] {
        json["repository"]["pushed_at"] = sent;
        let WebhookEvent::Push(push) = parse_event("push", &serde_json::to_vec(&json).unwrap()).unwrap() else {
            panic!("expected a push event");
        };
        assert_eq!(push.repository.pushed_at, read);
    }
}

#[test]
fn a_tag_push_has_no_branch_and_a_deleted_branch_has_no_head_commit() {
    let mut json: serde_json::Value = serde_json::from_slice(PUSH).unwrap();
    json["ref"] = "refs/tags/v1.0.0".into();
    json["deleted"] = true.into();
    json["head_commit"] = serde_json::Value::Null;

    let WebhookEvent::Push(push) = parse_event("push", &serde_json::to_vec(&json).unwrap()).unwrap() else {
        panic!("expected a push event");
    };
    assert_eq!(push.branch(), None);
    assert!(push.deleted);
    assert!(push.head_commit.is_none());
}

#[test]
fn parses_a_successful_workflow_run() {
    let event = parse_event("workflow_run", WORKFLOW_RUN).unwrap();
    assert_eq!(event.installation_id(), Some(1_234_567));

    let WebhookEvent::WorkflowRun(run_event) = event else {
        panic!("expected a workflow_run event");
    };
    assert_eq!(run_event.action, WorkflowRunAction::Completed);

    let run = run_event.successful_run().unwrap();
    assert_eq!(run.id, 30_433_642);
    assert_eq!(run.head_sha, "a3f9c2d4e5b6a7980123456789abcdef01234567");
    assert_eq!(run.head_branch.as_deref(), Some("main"));
    assert_eq!(run.conclusion, Some(Conclusion::Success));
    assert_eq!(
        run.artifacts_url,
        "https://api.github.com/repos/acme/shop/actions/runs/30433642/artifacts"
    );
}

#[test]
fn a_failed_or_unfinished_run_does_not_deploy() {
    let mut failed: serde_json::Value = serde_json::from_slice(WORKFLOW_RUN).unwrap();
    failed["workflow_run"]["conclusion"] = "failure".into();
    let mut running: serde_json::Value = serde_json::from_slice(WORKFLOW_RUN).unwrap();
    running["action"] = "in_progress".into();
    running["workflow_run"]["status"] = "in_progress".into();
    running["workflow_run"]["conclusion"] = serde_json::Value::Null;
    let mut future: serde_json::Value = serde_json::from_slice(WORKFLOW_RUN).unwrap();
    future["workflow_run"]["conclusion"] = "something_new".into();

    for json in [failed, running, future] {
        let WebhookEvent::WorkflowRun(event) =
            parse_event("workflow_run", &serde_json::to_vec(&json).unwrap()).unwrap()
        else {
            panic!("expected a workflow_run event");
        };
        assert!(event.successful_run().is_none());
    }
}

#[test]
fn only_a_run_that_went_wrong_by_itself_is_a_failed_run() {
    let failed = |conclusion: &str, event: &str| {
        let mut json: serde_json::Value = serde_json::from_slice(WORKFLOW_RUN).unwrap();
        json["workflow_run"]["conclusion"] = conclusion.into();
        json["workflow_run"]["event"] = event.into();
        let WebhookEvent::WorkflowRun(event) =
            parse_event("workflow_run", &serde_json::to_vec(&json).unwrap()).unwrap()
        else {
            panic!("expected a workflow_run event");
        };
        event.failed_run().cloned()
    };

    for conclusion in ["failure", "timed_out", "startup_failure"] {
        let run = failed(conclusion, "push").unwrap();
        assert_eq!(run.path.as_deref(), Some(".github/workflows/sokmo.yml"));
        assert_eq!(run.updated_at.as_deref(), Some("2026-12-19T02:04:00Z"));
        assert!(failed(conclusion, "pull_request").is_none());
    }
    for conclusion in [
        "success",
        "cancelled",
        "skipped",
        "neutral",
        "stale",
        "action_required",
        "new",
    ] {
        assert!(failed(conclusion, "push").is_none(), "{conclusion}");
    }
}

#[test]
fn parses_an_installation() {
    let WebhookEvent::Installation(event) = parse_event("installation", INSTALLATION).unwrap() else {
        panic!("expected an installation event");
    };

    assert_eq!(event.action, InstallationAction::Created);
    assert_eq!(event.installation.id, 1_234_567);
    assert_eq!(event.installation.app_id, 99);
    assert_eq!(event.installation.account.login, "acme");
    assert_eq!(event.installation.repository_selection, "selected");
    let repositories = event.repositories.unwrap();
    assert_eq!(repositories[0].full_name, "acme/shop");
}

#[test]
fn ping_and_unknown_events() {
    assert!(matches!(
        parse_event("ping", br#"{"zen":"Keep it logically awesome.","hook_id":1}"#).unwrap(),
        WebhookEvent::Ping(ping) if ping.hook_id == Some(1)
    ));
    assert_eq!(
        parse_event("star", b"{}").unwrap(),
        WebhookEvent::Other("star".to_owned())
    );
}

#[test]
fn a_bad_body_is_a_payload_error() {
    let error = parse_event("push", b"{\"ref\": 1}").unwrap_err();
    assert!(matches!(error, sokmo_github::Error::Payload { ref event, .. } if event == "push"));
}

/// A pull request from a fork runs the fork's own workflow files, and that run can upload an artifact with the
/// site's artifact name. Its `workflow_run` delivery reaches the app with the base repository and whatever branch
/// name the fork chose (such as `main`). Only runs started by a push or a manual dispatch in the repository itself
/// may deploy.
#[test]
fn a_run_from_a_fork_or_a_pull_request_does_not_deploy() {
    let base: serde_json::Value = serde_json::from_slice(WORKFLOW_RUN).unwrap();

    let mut fork_pr = base.clone();
    fork_pr["workflow_run"]["event"] = "pull_request".into();
    fork_pr["workflow_run"]["head_repository"]["id"] = 777.into();
    fork_pr["workflow_run"]["head_repository"]["full_name"] = "mallory/shop".into();

    let mut same_repo_pr = base.clone();
    same_repo_pr["workflow_run"]["event"] = "pull_request".into();

    let mut pr_target = base.clone();
    pr_target["workflow_run"]["event"] = "pull_request_target".into();

    let mut fork_push = base.clone();
    fork_push["workflow_run"]["head_repository"]["id"] = 777.into();

    let mut no_head_repository = base.clone();
    no_head_repository["workflow_run"]
        .as_object_mut()
        .unwrap()
        .remove("head_repository");

    for (label, json) in [
        ("fork pull request", fork_pr),
        ("same-repository pull request", same_repo_pr),
        ("pull_request_target", pr_target),
        ("push in a fork", fork_push),
        ("no head repository", no_head_repository),
    ] {
        let WebhookEvent::WorkflowRun(event) =
            parse_event("workflow_run", &serde_json::to_vec(&json).unwrap()).unwrap()
        else {
            panic!("expected a workflow_run event");
        };
        assert!(event.successful_run().is_none(), "{label} would deploy");
    }

    let mut dispatched = base;
    dispatched["workflow_run"]["event"] = "workflow_dispatch".into();
    let WebhookEvent::WorkflowRun(event) =
        parse_event("workflow_run", &serde_json::to_vec(&dispatched).unwrap()).unwrap()
    else {
        panic!("expected a workflow_run event");
    };
    assert!(event.successful_run().is_some(), "a manual dispatch should deploy");
}
