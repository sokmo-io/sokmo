use std::time::Duration;

use laravel::{cache, prelude::*};
use serde::{Deserialize, Serialize};
use sokmo_github::{AccessibleRepository, AppAuth, RepoName, Secret, TokenRequest};

use super::{GitHub, GitHubApp};
use crate::models::Runtime;

#[derive(Serialize, Deserialize)]
pub struct Catalog {
    pub repositories: Vec<AccessibleRepository>,
    pub settings_url: String,
}

#[derive(Default, Serialize)]
pub struct Detection {
    pub runtime: Option<Runtime>,
    pub binary: Option<String>,
    pub go_command: Option<String>,
    pub workflow: Option<bool>,
}

fn unavailable(error: sokmo_github::Error) -> laravel::Error {
    laravel::abort(match error {
        sokmo_github::Error::Api { status: 429 | 403, .. } => 429,
        sokmo_github::Error::Api { status: 404, .. } => 404,
        _ => 502,
    })
}

fn app_auth(app: &GitHubApp) -> laravel::Result<AppAuth> {
    AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(unavailable)
}

impl GitHub {
    async fn access(&self, app: &GitHubApp, repo: Option<&RepoName>) -> laravel::Result<Secret> {
        let auth = app_auth(app)?;
        let permission = if repo.is_some() { "contents" } else { "metadata" };
        let request = TokenRequest {
            repositories: repo.map(|r| vec![r.name().to_owned()]).unwrap_or_default(),
            permissions: [(permission.into(), "read".into())].into(),
        };
        let token = self
            .client
            .installation_token(&auth, app.installation_id.or_abort(409)?, &request)
            .await
            .map_err(unavailable)?;
        Ok(token.token)
    }

    async fn catalog(&self, app: &GitHubApp, refresh: bool) -> laravel::Result<Catalog> {
        let installation = app.installation_id.or_abort(409)?;
        let key = format!("github:repos:{}:{}:{installation}", app.team_id, app.app_id);
        if !refresh && let Some(catalog) = cache::get(&key).await? {
            return Ok(catalog);
        }
        let token = self.access(app, None).await?;
        let repositories = self.client.repositories(&token).await.map_err(unavailable)?;
        let organization = match repositories.first() {
            Some(repo) => repo.organization().map(str::to_owned),
            None => self
                .client
                .installation(&app_auth(app)?, installation)
                .await
                .ok()
                .map(|installation| installation.account)
                .filter(|account| account.account_type.as_deref() == Some("Organization"))
                .map(|account| account.login),
        };
        let prefix = organization
            .map(|org| format!("/organizations/{org}"))
            .unwrap_or_default();
        let catalog = Catalog {
            repositories,
            settings_url: format!("https://github.com{prefix}/settings/installations/{installation}"),
        };
        cache::put(&key, &catalog, 3.minutes()).await?;
        Ok(catalog)
    }

    pub async fn repositories(&self, team: u64, refresh: bool, search: &str) -> laravel::Result<Catalog> {
        let app = GitHubApp::first_where(GitHubApp::team_id.eq(team))
            .await?
            .or_abort(409)?;
        let mut catalog = self.catalog(&app, refresh).await?;
        let search = search.trim().to_ascii_lowercase();
        catalog
            .repositories
            .retain(|repo| repo.full_name.to_ascii_lowercase().contains(&search));
        Ok(catalog)
    }

    async fn source(&self, team: u64, name: &str) -> laravel::Result<(RepoName, Secret)> {
        let repo = RepoName::parse(name).map_err(|_| laravel::abort(422))?;
        let app = GitHubApp::first_where(GitHubApp::team_id.eq(team))
            .await?
            .or_abort(409)?;
        // Tokens are narrowed by short name. Check the owner against this installation too.
        if !self
            .catalog(&app, false)
            .await?
            .repositories
            .iter()
            .any(|r| r.full_name.eq_ignore_ascii_case(name))
        {
            return Err(laravel::abort(404));
        }
        let token = self.access(&app, Some(&repo)).await?;
        Ok((repo, token))
    }

    pub async fn branches(&self, team: u64, name: &str) -> laravel::Result<Vec<String>> {
        let (repo, token) = self.source(team, name).await?;
        self.client.branches(&token, &repo).await.map_err(unavailable)
    }

    pub async fn inspect(&self, team: u64, name: &str, branch: &str) -> laravel::Result<Detection> {
        let (repo, token) = self.source(team, name).await?;
        let (detected, workflow) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(8), self.project(&token, &repo, branch)),
            tokio::time::timeout(Duration::from_secs(8), self.workflow(&token, &repo, branch))
        );
        let mut detected = detected.unwrap_or_default();
        detected.workflow = workflow.ok().and_then(Result::ok);
        Ok(detected)
    }

    async fn project(&self, token: &Secret, repo: &RepoName, branch: &str) -> Detection {
        if let Ok(Some(cargo)) = self.client.text_file(token, repo, branch, &["Cargo.toml"]).await {
            return Detection {
                runtime: Some(Runtime::Rust),
                binary: rust_binary(&cargo),
                ..Default::default()
            };
        }
        let Ok(Some(module)) = self.client.text_file(token, repo, branch, &["go.mod"]).await else {
            return Detection::default();
        };
        let commands = self
            .client
            .directory(token, repo, branch, &["cmd"])
            .await
            .unwrap_or_default();
        let directories = commands
            .into_iter()
            .filter(|e| e.kind == "dir")
            .map(|e| e.name)
            .collect::<Vec<_>>();
        go_project(&module, &directories)
    }

    async fn workflow(&self, token: &Secret, repo: &RepoName, branch: &str) -> Result<bool, sokmo_github::Error> {
        let mut entries = self
            .client
            .directory(token, repo, branch, &[".github", "workflows"])
            .await?;
        entries.sort_by_key(|e| e.name != "sokmo.yml");
        for entry in entries
            .into_iter()
            .filter(|e| e.kind == "file" && (e.name.ends_with(".yml") || e.name.ends_with(".yaml")))
        {
            let yaml = self
                .client
                .text_file(token, repo, branch, &[".github", "workflows", &entry.name])
                .await?;
            if yaml.as_deref().is_some_and(uploads_release) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn binary(name: &str) -> Option<String> {
    (!name.is_empty()
        && !name.starts_with('-')
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| name.to_owned())
}

fn rust_binary(contents: &str) -> Option<String> {
    let cargo: toml::Table = toml::from_str(contents).ok()?;
    let name = |item: &toml::Value| binary(item.get("name")?.as_str()?);
    cargo
        .get("bin")
        .and_then(toml::Value::as_array)
        .and_then(|bins| bins.iter().find_map(name))
        .or_else(|| name(cargo.get("package")?))
}

fn go_project(module: &str, dirs: &[String]) -> Detection {
    let module = module.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()? == "module").then_some(())?;
        binary(words.next()?.trim_matches('"').rsplit('/').next()?)
    });
    let command = match dirs {
        [only] => binary(only),
        _ => module.clone().filter(|name| dirs.contains(name)),
    };
    Detection {
        runtime: Some(Runtime::Go),
        binary: command.clone().or(module),
        go_command: command,
        workflow: None,
    }
}

// Match the upload step's own inputs. A job name, comment or another step cannot satisfy it.
fn uploads_release(yaml: &str) -> bool {
    let mut upload = false;
    let mut with = None;
    for line in yaml.lines() {
        let text = line.split('#').next().unwrap_or_default().trim();
        if text.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if text.starts_with("- ") {
            upload = false;
            with = None;
        }
        if with.is_some_and(|depth| indent <= depth) {
            with = None;
        }
        let Some((key, value)) = text.trim_start_matches("- ").split_once(':') else {
            continue;
        };
        let value = value.trim().trim_matches(['\'', '"']);
        match key.trim() {
            "uses" => upload = value.starts_with("actions/upload-artifact@"),
            "with" if upload => with = Some(indent),
            "name"
                if upload
                    && with.is_some()
                    && value
                        .strip_prefix("sokmo-${{")
                        .and_then(|expr| expr.strip_suffix("}}"))
                        .is_some_and(|expr| expr.trim() == "github.sha") =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rust_bin_takes_priority_over_package() {
        let cargo = "[package]\nname = 'shop'\n";
        assert_eq!(rust_binary(cargo).as_deref(), Some("shop"));
        assert_eq!(
            rust_binary(&format!("{cargo}[[bin]]\nname='web'")).as_deref(),
            Some("web")
        );
        assert!(rust_binary("[workspace]").is_none());
    }

    #[test]
    fn go_prefers_a_clear_command() {
        let module = "module example.com/team/shop\n";
        assert_eq!(go_project(module, &[]).binary.as_deref(), Some("shop"));
        let project = go_project(module, &["server".into()]);
        assert_eq!(project.binary.as_deref(), Some("server"));
        assert_eq!(project.go_command.as_deref(), Some("server"));
    }

    #[test]
    fn only_an_upload_of_the_sha_artifact_matches() {
        for file in [
            include_str!("../../../ops/github-actions/deploy-rust.yml"),
            include_str!("../../../ops/github-actions/deploy-go.yml"),
        ] {
            assert!(uploads_release(file));
            assert!(!uploads_release(&file.replace("github.sha", "github.ref")));
            assert!(!uploads_release(
                &file.replace("actions/upload-artifact", "actions/download-artifact")
            ));
        }
        assert!(!uploads_release(
            "- uses: actions/upload-artifact@v4\n  with:\n    name: test\n- name: sokmo-${{github.sha}}"
        ));
    }
}
