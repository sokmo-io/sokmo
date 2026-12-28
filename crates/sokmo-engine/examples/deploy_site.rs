//! Runs the engine's deploy, rollback and environment commands on the server itself, in place of a
//! panel that connects over SSH. `scripts/test-agent-php-sites.sh` uses it.
//!
//! `deploy_site deploy <site.json> <sha> <url>`, `built <site.json> <sha>-<number> <build> <sha256>` for a
//! release that the agent built (with `SOKMO_BEFORE_LIVE` and `SOKMO_AFTER_LIVE`), `rollback <site.json> <sha>`, or
//! `write-env <site.json>` and `environment <site.json>` with the new `.env` on standard input. The
//! last one also makes the running site use it. `replace-env <site.json> <old .env>` writes only over that
//! one, as the page Tuning does. With `SOKMO_TRY_RELEASE=1`, a release is tried beside the
//! live one first, and with `SOKMO_KEEPS_PHP=1` too, PHP reloads only when it has to.

use std::io::Read;
use std::process::ExitCode;
use std::time::Duration;

use sokmo_engine::agent::{self, SiteSpec};
use sokmo_engine::target::parse_release_folder;
use sokmo_engine::{
    DeployOptions, DeployOutcome, DeployPlan, HttpHealthChecker, LocalRunner, Release, RemoteCommand, RollbackOutcome,
    RollbackPlan, Runner, ServerTarget, SiteTarget, StepEvent, app_key_command, env_replace_command, env_write_command,
    run_deploy, run_rollback,
};

type Failure = Box<dyn std::error::Error>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode, Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let [action, spec, rest @ ..] = args.as_slice() else {
        return Err("Expected an action and a site file".into());
    };
    let spec: SiteSpec = serde_json::from_slice(&std::fs::read(spec)?)?;
    let site = spec.target()?;
    let server = ServerTarget {
        host: "127.0.0.1".into(),
        port: 22,
        user: agent::USER.into(),
        key_path: "/dev/null".into(),
        web_server: spec.web_server,
    };
    let runner = LocalRunner::new();
    let health = HttpHealthChecker::new(Duration::from_secs(10))?;
    // Only an agent that can may be asked for it.
    let mut options = DeployOptions {
        try_release: std::env::var_os("SOKMO_TRY_RELEASE").is_some(),
        keeps_php: std::env::var_os("SOKMO_KEEPS_PHP").is_some(),
        before_live: std::env::var("SOKMO_BEFORE_LIVE").ok(),
        after_live: std::env::var("SOKMO_AFTER_LIVE").ok(),
        ..DeployOptions::default()
    };
    let mut show = |event: StepEvent| match event {
        StepEvent::Output { key, line, .. } => println!("{key}: {}", line.text),
        StepEvent::Finished {
            key,
            status,
            duration,
            message,
            ..
        } => {
            if let Some(message) = message {
                println!("{key}: {message}");
            }
            println!("{key}: {status:?} in {} ms", duration.as_millis());
        }
        _ => {}
    };
    let passed = match (*action, rest) {
        ("deploy", [sha, url]) => {
            let release = Release {
                sha: (*sha).into(),
                build_id: None,
                artifact_url: Some((*url).into()),
                artifact_sha256: None,
            };
            let plan = DeployPlan::new(&server, site, release, options)?;
            let outcome = run_deploy(&plan, &runner, &health, &mut show).await;
            println!("{outcome:?}");
            matches!(outcome, DeployOutcome::Succeeded { .. })
        }
        ("built", [folder, build, sha256]) => {
            options.built_here = Some((*build).into());
            let (sha, build_id) = parse_release_folder(folder)?;
            let release = Release {
                sha: sha.into(),
                build_id,
                artifact_url: None,
                artifact_sha256: Some((*sha256).into()),
            };
            let plan = DeployPlan::new(&server, site, release, options)?;
            let outcome = run_deploy(&plan, &runner, &health, &mut show).await;
            println!("{outcome:?}");
            matches!(outcome, DeployOutcome::Succeeded { .. })
        }
        ("rollback", [folder]) => {
            let plan = RollbackPlan::new(&server, site, folder, options)?;
            let outcome = run_rollback(&plan, &runner, &health, &mut show).await;
            println!("{outcome:?}");
            matches!(outcome, RollbackOutcome::Succeeded { .. })
        }
        ("write-env" | "environment", []) => {
            let mut contents = String::new();
            std::io::stdin().read_to_string(&mut contents)?;
            let seen = key_lines(&runner, &server, &site).await?;
            run(&runner, &env_write_command(&server, &site, &contents, &seen)?).await?
                && (*action == "write-env" || run(&runner, &agent::restart_environment(&site)).await?)
        }
        // The panel also reads the key and stops when it is not sure of it. This only tries the command.
        ("replace-env", [old]) => {
            let old = std::fs::read_to_string(old)?;
            let mut contents = String::new();
            std::io::stdin().read_to_string(&mut contents)?;
            let seen = key_lines(&runner, &server, &site).await?;
            run(
                &runner,
                &env_replace_command(&server, &site, &contents, &[&old], &seen)?,
            )
            .await?
        }
        _ => return Err("Unknown action".into()),
    };
    Ok(if passed { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

async fn key_lines(runner: &LocalRunner, server: &ServerTarget, site: &SiteTarget) -> Result<Vec<String>, Failure> {
    let mut look = runner.run(&app_key_command(site, !server.needs_sudo())).await?;
    let mut seen = Vec::new();
    while let Some(line) = look.next_line().await {
        seen.push(line.text);
    }
    if look.wait().await?.success() {
        Ok(seen)
    } else {
        Err("Could not read APP_KEY".into())
    }
}

async fn run(runner: &LocalRunner, command: &RemoteCommand) -> Result<bool, Failure> {
    let mut running = runner.run(command).await?;
    while let Some(line) = running.next_line().await {
        println!("{}: {}", command.key, line.text);
    }
    Ok(running.wait().await?.success())
}
