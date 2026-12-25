use laravel::prelude::*;
use serde::Deserialize;
use sokmo_github::{HttpClient, HttpRequest, Method, RepoName, TokenRequest};

use super::discovery::{app_auth, unavailable};
use super::{GitHub, GitHubApp};
use crate::models::{CommitSource, DeployCommit, FileCounts, Release, Site};
use crate::support::outside::one_line;

/// GitHub sends at most this many commits in one answer, the newest ones.
pub const COMMITS: usize = 250;
/// And at most this many files.
const FILES: usize = 300;
const TITLE: usize = 160;
const AUTHOR: usize = 60;

/// What GitHub says about the way from one release to the next.
pub struct Comparison {
    pub source: CommitSource,
    /// The newest first.
    pub commits: Vec<DeployCommit>,
    pub total: usize,
    pub files: FileCounts,
}

#[derive(Deserialize)]
struct Answer {
    status: String,
    total_commits: usize,
    commits: Vec<AnsweredCommit>,
    #[serde(default)]
    files: Vec<File>,
}

#[derive(Deserialize)]
struct AnsweredCommit {
    sha: String,
    commit: Details,
    author: Option<Account>,
}

#[derive(Deserialize)]
struct Details {
    message: String,
    author: Option<Person>,
}

#[derive(Deserialize)]
struct Person {
    name: Option<String>,
}

#[derive(Deserialize)]
struct Account {
    login: Option<String>,
}

#[derive(Deserialize)]
struct File {
    filename: String,
}

/// The address of the same comparison for people. `None` when a part of it is not what it should be.
pub fn compare_page(repository: &str, from: &str, to: &str) -> Option<String> {
    let repo = RepoName::parse(repository).ok()?;
    let sha = |text: &str| (7..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit());
    (sha(from) && sha(to)).then(|| {
        format!(
            "https://github.com/{}/{}/compare/{from}...{to}",
            repo.owner(),
            repo.name()
        )
    })
}

impl GitHub {
    /// The commits between two releases, in one question.
    pub async fn compare(
        &self,
        app: &GitHubApp,
        site: &Site,
        from: &Release,
        to: &Release,
    ) -> laravel::Result<Comparison> {
        let page = compare_page(&site.repository, &from.sha, &to.sha).or_abort(422)?;
        let repo = RepoName::parse(&site.repository).map_err(unavailable)?;
        let installation = to.github_installation_id.or(app.installation_id).or_abort(409)?;
        let request = TokenRequest {
            repositories: vec![repo.name().to_owned()],
            permissions: [("contents".into(), "read".into())].into(),
            ..TokenRequest::default()
        };
        let token = self
            .client
            .installation_token(&app_auth(app)?, installation, &request)
            .await
            .map_err(unavailable)?;
        let request = HttpRequest {
            method: Method::Get,
            url: page.replacen("https://github.com/", "https://api.github.com/repos/", 1),
            url_is_secret: false,
            headers: vec![
                ("accept", "application/vnd.github+json".to_owned()),
                ("x-github-api-version", sokmo_github::API_VERSION.to_owned()),
                ("user-agent", "sokmo".to_owned()),
            ],
            bearer: Some(token.token),
            body: None,
            most: sokmo_github::MOST_ANSWER,
        };
        let answer = self
            .client
            .http()
            .send(request)
            .await
            .map_err(|_| laravel::abort(502))?;
        match answer.status {
            200 => Ok(read(serde_json::from_slice(&answer.body)?)),
            404 => Ok(Comparison::nothing(CommitSource::NotFound)),
            _ => Err(laravel::abort(502)),
        }
    }
}

impl Comparison {
    pub fn nothing(source: CommitSource) -> Self {
        Self {
            source,
            commits: Vec::new(),
            total: 0,
            files: FileCounts::default(),
        }
    }
}

fn read(answer: Answer) -> Comparison {
    let source = match answer.status.as_str() {
        "ahead" => CommitSource::Listed,
        "identical" => CommitSource::Same,
        "behind" => CommitSource::Older,
        "diverged" => CommitSource::Rewritten,
        _ => CommitSource::Missing,
    };
    if source != CommitSource::Listed {
        return Comparison::nothing(source);
    }
    let commits: Vec<DeployCommit> = answer
        .commits
        .into_iter()
        .rev()
        .take(COMMITS)
        .map(|one| {
            let written = one.commit.author.and_then(|author| author.name);
            let author = written.filter(|name| !name.trim().is_empty());
            let author = author.or_else(|| one.author?.login).unwrap_or_default();
            DeployCommit {
                sha: one.sha.chars().filter(char::is_ascii_hexdigit).take(7).collect(),
                title: one_line(&one.commit.message, TITLE),
                author: one_line(&author, AUTHOR),
            }
        })
        .collect();
    Comparison {
        source,
        total: answer.total_commits.max(commits.len()),
        commits,
        files: count(&answer.files),
    }
}

fn count(files: &[File]) -> FileCounts {
    let mut counts = FileCounts {
        more: files.len() >= FILES,
        ..FileCounts::default()
    };
    for file in files {
        let name = file.filename.to_ascii_lowercase();
        let first = name.split('/').next().unwrap_or_default();
        let last = name.rsplit('/').next().unwrap_or_default();
        let group = if matches!(first, "tests" | "test" | "e2e")
            || last.contains(".test.")
            || last.contains(".spec.")
            || last.ends_with("_test.go")
        {
            &mut counts.tests
        } else if first == "database" || name.contains("/migrations/") {
            &mut counts.database
        } else if matches!(first, "resources" | "public" | "lang") {
            &mut counts.pages
        } else {
            &mut counts.app
        };
        *group += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_fall_into_four_groups() {
        let files = [
            "app/Models/Card.php",
            "composer.lock",
            "tests/Feature/CardTest.php",
            "resources/js/card.test.tsx",
            "internal/card_test.go",
            "database/migrations/2026_01_01_000000_create_cards_table.php",
            "resources/js/pages/Card.tsx",
        ]
        .map(|filename| File {
            filename: filename.to_owned(),
        });
        let counts = count(&files);
        assert_eq!((counts.app, counts.pages, counts.tests, counts.database), (2, 1, 3, 1));
        assert!(!counts.more);
    }

    #[test]
    fn the_address_holds_only_a_repository_and_two_commits() {
        let page = compare_page("acme/shop", "4e7a9d0", "8c1f2ab");
        assert_eq!(
            page.as_deref(),
            Some("https://github.com/acme/shop/compare/4e7a9d0...8c1f2ab")
        );
        assert_eq!(compare_page("acme/shop/../x", "4e7a9d0", "8c1f2ab"), None);
        assert_eq!(compare_page("acme/shop", "4e7a9d0", "main?x=8c1f2ab"), None);
    }
}
