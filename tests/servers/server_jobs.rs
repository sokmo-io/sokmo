use std::sync::Arc;

use app::models::Site;
use app::services::{jobs, remote::Connection};
use laravel::testing::prelude::*;
use sokmo_engine::job::{JobAnswer, JobProblem, JobRequest, JobState};
use sokmo_engine::{FakeResponse, FakeRunner, ServerTarget};

fn connect(user: &str, runner: &FakeRunner) -> Connection {
    let target = ServerTarget {
        host: "203.0.113.10".into(),
        port: 22,
        user: user.into(),
        key_path: "/keys/server".into(),
        web_server: Default::default(),
    };
    Connection::new(target, Arc::new(runner.clone()))
}

#[laravel::test]
async fn a_job_is_sent_read_and_stopped(_app: Application) -> laravel::Result<()> {
    let site = Site::factory().create().await?;
    let request = jobs::measure_dump(&site);
    let id = request.id.as_str();
    let answer = |state: &str, problem: &str| {
        FakeResponse::ok().stdout(format!(
            r#"{{"answer":"job","id":"{id}","kind":"measure_dump","state":"{state}","step":"dumping","started_at":1,"updated_at":9,"finished_at":9,"bytes":42,"problem":{problem}}}"#
        ))
    };
    let runner = FakeRunner::new();
    runner.on_key(
        "job.start",
        FakeResponse::ok().stdout(r#"{"answer":"busy","running":"other"}"#),
    );
    runner.on_key("job.status", answer("failed", r#""table_locked""#));
    runner.on_key("job.stop", answer("stopped", "null"));
    let connection = connect("sokmo", &runner);

    let busy = jobs::start(&connection, &request).await?;
    assert_eq!(
        busy,
        JobAnswer::Busy {
            running: "other".into()
        }
    );
    let JobAnswer::Job(failed) = jobs::status(&connection, id).await? else {
        panic!("no job")
    };
    assert_eq!((failed.bytes, failed.problem), (42, Some(JobProblem::TableLocked)));
    let JobAnswer::Job(stopped) = jobs::stop(&connection, id).await? else {
        panic!("no job")
    };
    assert_eq!(stopped.state, JobState::Stopped);

    let sent = &runner.history()[0];
    assert_eq!(sent.script, "sudo -n /usr/sbin/sokmo-agent job start");
    let body: JobRequest = serde_json::from_slice(sent.stdin.as_deref().unwrap())?;
    assert!(body == request);
    Ok(())
}

#[laravel::test]
async fn an_old_agent_and_a_strange_answer_are_clear_errors(_app: Application) -> laravel::Result<()> {
    let site = Site::factory().create().await?;
    let request = jobs::measure_dump(&site);
    let root = FakeRunner::new();
    let error = jobs::start(&connect("root", &root), &request).await.unwrap_err();
    assert!(error.to_string().contains("0.11.0"));
    assert!(root.history().is_empty());

    for (response, expected) in [
        (FakeResponse::exit(1).stderr("Error: Unknown operation"), "0.11.0"),
        (
            FakeResponse::exit(1).stderr("Error: Database server operation required"),
            "0.11.0",
        ),
        (
            FakeResponse::exit(1).stderr("Error: This server has no such site database"),
            "no such site",
        ),
        (FakeResponse::ok().stdout("hello"), "cannot read"),
    ] {
        let runner = FakeRunner::new();
        runner.on_key("job.start", response);
        let error = jobs::start(&connect("sokmo", &runner), &request).await.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    Ok(())
}

/// What a newer agent can say about a job.
#[laravel::test]
async fn an_answer_from_a_newer_agent_is_no_refusal_and_no_success(_app: Application) -> laravel::Result<()> {
    let site = Site::factory().create().await?;
    let request = jobs::measure_dump(&site);
    let job = |more: &str| {
        format!(
            r#"{{"answer":"job","id":"{}","kind":"measure_dump","step":"dumping","started_at":1,"updated_at":9,"bytes":42,{more}}}"#,
            request.id
        )
    };
    let ask = async |answer: String| {
        let runner = FakeRunner::new();
        runner.on_key("job.status", FakeResponse::ok().stdout(answer));
        jobs::status(&connect("sokmo", &runner), &request.id).await
    };

    let field = r#""state":"running","finished_at":null,"problem":null,"queue":{"place":2}"#;
    let JobAnswer::Job(status) = ask(job(field)).await? else {
        panic!("no job")
    };
    assert_eq!((status.state, status.bytes), (JobState::Running, 42));

    let paused = r#""state":"paused","finished_at":null,"problem":null"#;
    let JobAnswer::Job(status) = ask(job(paused)).await? else {
        panic!("no job")
    };
    assert_eq!((status.state, status.problem), (JobState::Unknown, None));

    // It is over, and nobody here knows how. That needs a reason, or a page would only say that it failed.
    let merged = r#""state":"merged","finished_at":9,"problem":null"#;
    let JobAnswer::Job(status) = ask(job(merged)).await? else {
        panic!("no job")
    };
    assert_eq!(
        (status.state, status.problem),
        (JobState::Unknown, Some(JobProblem::Unknown))
    );

    let other_program = r#""state":"running","finished_at":null,"problem":null,"database":"sqlite""#;
    for answer in [r#"{"answer":"queued","place":2}"#.to_owned(), job(other_program)] {
        let error = ask(answer).await.unwrap_err();
        assert!(jobs::newer(&error) && !jobs::said_no(&error), "{error}");
        assert!(error.to_string().contains("Update Sokmo"), "{error}");
    }
    // Cut off, or no answer of an agent at all.
    for answer in [r#"{"answer":"job","id":"#, "hello", "7"] {
        let error = ask(answer.to_owned()).await.unwrap_err();
        assert!(!jobs::newer(&error) && jobs::said_no(&error), "{error}");
    }
    Ok(())
}
