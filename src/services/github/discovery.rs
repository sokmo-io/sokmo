use laravel::{cache, prelude::*};
use serde::{Deserialize, Serialize};
use sokmo_engine::php::PhpVersion;
use sokmo_github::{AccessibleRepository, AppAuth, GitObject, MOST_TEXT, RepoName, Secret, TokenRequest, TreeEntry};

use super::{GitHub, GitHubApp};
use crate::actions::failed_builds::FailedRun;
use crate::actions::php_versions::today;
use crate::models::{Release, Runtime, Site};
use crate::services::build_file::{Build, build_file, program_of};
use crate::services::recognise::{
    self, Answer, Apps, COMPOSER, COMPOSER_LOCK, Entry, Files, Found, Kind, Php, Project, Repository, accepted,
    recognise,
};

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
    /// The file name of that workflow, such as `sokmo.yml`.
    pub workflow_file: Option<String>,
    /// Whether a push to the branch starts it. `None` when Sokmo cannot tell.
    pub builds_branch: Option<bool>,
    /// The `PHP_VERSION` it builds with, such as `8.5`.
    pub workflow_php: Option<String>,
    /// The binary's name again, with the file that says it.
    pub program: Answer<String>,
    /// `None` when the repository could not be read.
    pub project: Option<Project>,
    /// The apps in its folders. `None` when Sokmo did not look there: the top is an app itself.
    pub apps: Option<Apps>,
    /// Without a `workflow`: the file to add, one for each language the app can be in. There are
    /// several only when Sokmo could not read what the app is.
    pub build_files: Vec<BuildFile>,
    /// Whether the server of the site can build it.
    pub server_build: ServerBuild,
}

#[derive(Default, Serialize)]
pub struct ServerBuild {
    pub possible: bool,
    /// Why not.
    pub reason: Option<&'static str>,
}

pub const ONLY_THE_TOP: &str = "For now, a server can only build an app at the top of its repository.";

impl ServerBuild {
    fn of(source: &Branch<'_>, detected: &Detection) -> Self {
        let laravel = detected.runtime == Some(Runtime::Php);
        let reason = match &detected.project {
            None => "Sokmo could not read the repository.",
            _ if !laravel => "Only a Laravel PHP app can be built on its server.",
            _ if !source.folder.is_empty() => ONLY_THE_TOP,
            Some(project) if project.unread.iter().any(|file| file == "package.json") => {
                "Sokmo could not read package.json, so it does not know whether the app needs Node.js."
            }
            Some(project) if project.builds_a_frontend() => {
                "This app has a build script in package.json, and a server cannot run Node.js for it yet."
            }
            Some(_) => {
                return Self {
                    possible: true,
                    reason: None,
                };
            }
        };
        Self {
            possible: false,
            reason: Some(reason),
        }
    }
}

#[derive(Serialize)]
pub struct BuildFile {
    pub runtime: Runtime,
    pub text: String,
}

/// One branch or commit of a repository on GitHub, from one of its folders on.
struct Branch<'a> {
    github: &'a GitHub,
    token: &'a Secret,
    repo: &'a RepoName,
    branch: &'a str,
    /// Empty for the top.
    folder: Vec<&'a str>,
}

impl Branch<'_> {
    fn path<'p>(&'p self, below: &[&'p str]) -> Vec<&'p str> {
        [&self.folder, below].concat()
    }
}

impl Detection {
    /// Why a server cannot build the app. `None` also when a file that decides it could not be read: then the build
    /// says it.
    pub fn server_refusal(&self) -> Option<&'static str> {
        let unread = &self.project.as_ref()?.unread;
        let decides = |file: &String| file == COMPOSER || file == "package.json";
        self.server_build.reason.filter(|_| !unread.iter().any(decides))
    }

    fn with(mut self, workflow: Option<Option<Workflow>>) -> Self {
        self.workflow = workflow.as_ref().map(Option::is_some);
        // The build workflow names the file it uploads, so its BINARY_NAME wins over a guess
        // from go.mod or Cargo.toml: a mismatch would fail the first deploy.
        if let Some(workflow) = workflow.flatten() {
            if let Some(binary) = workflow.binary {
                let file = format!(".github/workflows/{}", workflow.file);
                self.program = Answer::found(binary, file);
            }
            self.workflow_file = Some(workflow.file);
            self.builds_branch = workflow.builds_branch;
            self.workflow_php = workflow.php.filter(|_| self.runtime == Some(Runtime::Php));
        }
        self.binary = self.program.value.clone();
        self
    }

    fn with_build_files(mut self, repository: &str, branch: &str) -> Self {
        let kind = self.project.as_ref().and_then(|project| project.kind.value);
        let known = self.project.as_ref().is_some_and(|project| project.unread.is_empty());
        let runtimes: &[Runtime] = match kind {
            _ if self.workflow != Some(false) => &[],
            Some(Kind::LaravelPhp) => &[Runtime::Php],
            Some(Kind::LaravelRust) => &[Runtime::Rust],
            Some(Kind::LaravelGo) => &[Runtime::Go],
            None if known => &[],
            None => &[Runtime::Php, Runtime::Rust, Runtime::Go],
        };
        let file = |runtime: &Runtime| {
            let project = self.project.as_ref().filter(|_| kind.is_some());
            let text = build_file(&Build {
                runtime: *runtime,
                branch,
                program: &self.binary.clone().unwrap_or_else(|| program_of(repository)),
                php: project.and_then(|project| project.php.as_ref()?.suggested),
                go_command: self.go_command.as_deref(),
                project,
            })?;
            Some(BuildFile {
                runtime: *runtime,
                text,
            })
        };
        self.build_files = runtimes.iter().filter_map(file).collect();
        self
    }
}

impl Repository for Branch<'_> {
    async fn list(&self, folder: &[&str]) -> laravel::Result<Vec<Entry>> {
        let client = &self.github.client;
        let folder = self.path(folder);
        let entries = client.directory(self.token, self.repo, self.branch, &folder).await;
        let entries = entries.map_err(unavailable)?.into_iter();
        Ok(entries
            .filter(|entry| matches!(entry.kind.as_str(), "file" | "dir"))
            .map(|entry| Entry {
                folder: entry.kind == "dir",
                name: entry.name,
                size: entry.size,
                inside: Vec::new(),
            })
            .collect())
    }

    async fn text(&self, path: &[&str]) -> laravel::Result<Option<String>> {
        let client = &self.github.client;
        let path = self.path(path);
        let text = client.text_file(self.token, self.repo, self.branch, &path).await;
        text.map_err(unavailable)
    }

    async fn look(&self, paths: &[String]) -> laravel::Result<Vec<Option<Found>>> {
        let paths: Vec<String> = paths.iter().map(|path| self.path(&[path]).join("/")).collect();
        let client = &self.github.client;
        let found = client.objects(self.token, self.repo, self.branch, &paths).await;
        let found = found.map_err(unavailable)?.into_iter();
        Ok(found
            .map(|object| {
                Some(match object? {
                    GitObject::File(text) => Found::File(text),
                    GitObject::Folder(entries) => Found::Folder(entries.into_iter().map(entry).collect()),
                })
            })
            .collect())
    }
}

fn entry(entry: TreeEntry) -> Entry {
    Entry {
        name: entry.name,
        folder: entry.folder,
        size: None,
        inside: entry.inside.into_iter().map(self::entry).collect(),
    }
}

/// Workflows that are read. A repository can have a hundred.
const WORKFLOWS: usize = 10;

struct Workflow {
    file: String,
    binary: Option<String>,
    php: Option<String>,
    builds_branch: Option<bool>,
}

pub(super) fn unavailable(error: sokmo_github::Error) -> laravel::Error {
    laravel::abort(match error {
        sokmo_github::Error::Api { status: 429 | 403, .. } => 429,
        sokmo_github::Error::Api { status: 404, .. } => 404,
        _ => 502,
    })
}

pub(super) fn app_auth(app: &GitHubApp) -> laravel::Result<AppAuth> {
    AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str())).map_err(unavailable)
}

impl GitHub {
    async fn access(&self, app: &GitHubApp, repo: Option<&RepoName>) -> laravel::Result<Secret> {
        let auth = app_auth(app)?;
        let permission = if repo.is_some() { "contents" } else { "metadata" };
        let request = TokenRequest {
            repositories: repo.map(|r| vec![r.name().to_owned()]).unwrap_or_default(),
            permissions: [(permission.into(), "read".into())].into(),
            ..TokenRequest::default()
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

    /// What the app on a branch is. `folder` is one that an earlier answer named; without it Sokmo
    /// looks at the top, and into the folders only when there is no app.
    pub async fn inspect(
        &self,
        team: u64,
        name: &str,
        branch: &str,
        folder: Option<&str>,
    ) -> laravel::Result<Detection> {
        let folder = folder.map(folders).unwrap_or(Some(Vec::new())).or_abort(422)?;
        let (repo, token) = self.source(team, name).await?;
        let source = Branch {
            github: self,
            token: &token,
            repo: &repo,
            branch,
            folder,
        };
        let read = async {
            let Ok(files) = recognise::read(&source).await else {
                return Detection::default();
            };
            let mut detected = detect(&files);
            let nothing = |project: &Project| project.kind.value.is_none() && project.unread.is_empty();
            if source.folder.is_empty() && detected.project.as_ref().is_some_and(nothing) {
                detected.apps = Some(recognise::apps::search(&source, &files, today()).await);
            }
            detected
        };
        let (detected, workflow) = tokio::join!(read, self.workflow_in_time(&token, &repo, branch));
        let mut detected = detected.with(workflow);
        detected.server_build = ServerBuild::of(&source, &detected);
        // Sokmo cannot build from a folder yet.
        Ok(if source.folder.is_empty() {
            detected.with_build_files(name, branch)
        } else {
            detected
        })
    }

    /// What the app of a release is, as far as one request says it.
    pub async fn read_release(&self, app: &GitHubApp, site: &Site, release: &Release) -> laravel::Result<Project> {
        let repo = RepoName::parse(&site.repository).map_err(unavailable)?;
        let installation = release.github_installation_id.or(app.installation_id).or_abort(409)?;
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
        let source = Branch {
            github: self,
            token: &token.token,
            repo: &repo,
            branch: &release.sha,
            folder: Vec::new(),
        };
        Ok(recognise(&recognise::read_again(&source).await?, today()))
    }

    /// Only the build workflow of a branch, for a site that is already there. The app is read when the
    /// branch has none, for the file to add.
    pub async fn build_workflow(&self, team: u64, name: &str, branch: &str) -> laravel::Result<Detection> {
        let (repo, token) = self.source(team, name).await?;
        let workflow = self.workflow_in_time(&token, &repo, branch).await;
        let mut found = Detection::default();
        if matches!(workflow, Some(None)) {
            found = self.top(&token, &repo, branch).await;
        }
        Ok(found.with(workflow))
    }

    /// The app at the top of a branch.
    async fn top(&self, token: &Secret, repo: &RepoName, branch: &str) -> Detection {
        let source = Branch {
            github: self,
            token,
            repo,
            branch,
            folder: Vec::new(),
        };
        let read = recognise::read(&source).await;
        let mut found = read.map(|files| detect(&files)).unwrap_or_default();
        found.server_build = ServerBuild::of(&source, &found);
        found
    }

    /// Why the app of a site cannot be built on a server, as far as GitHub answers in time.
    pub async fn server_refusal(&self, site: &Site) -> Option<&'static str> {
        let read = async {
            let (repo, token) = self.source(site.team_id, &site.repository).await.ok()?;
            self.top(&token, &repo, &site.branch).await.server_refusal()
        };
        tokio::time::timeout(recognise::TIME * 2, read).await.ok()?
    }

    /// Which PHP versions the code of one commit accepts. `None` without a `composer.json` to read.
    pub async fn accepted_php(&self, team: u64, name: &str, sha: &str) -> laravel::Result<Option<Php>> {
        let (repo, token) = self.source(team, name).await?;
        let file = async |path: &str| {
            let read = self.client.text_file(&token, &repo, sha, &[path]).await;
            read.map_err(unavailable)
        };
        let (composer, lock) = laravel::task::try_join!(file(COMPOSER), file(COMPOSER_LOCK))?;
        Ok(composer.and_then(|composer| accepted(&composer, lock.as_deref(), today())))
    }

    /// `None` when GitHub did not answer, `Some(None)` when the branch has no such workflow.
    async fn workflow_in_time(&self, token: &Secret, repo: &RepoName, branch: &str) -> Option<Option<Workflow>> {
        let workflow = self.workflow(token, repo, branch);
        tokio::time::timeout(recognise::TIME, workflow).await.ok()?.ok()
    }

    /// Whether the run's workflow, as it was at the commit it ran, uploads a Sokmo release.
    pub async fn builds_the_site(&self, app: &GitHubApp, run: &FailedRun) -> Result<bool, sokmo_github::Error> {
        let repo = RepoName::parse(&run.repository)?;
        let auth = AppAuth::from_pem(app.jwt_issuer(), &Secret::new(app.private_key.as_str()))?;
        let request = TokenRequest {
            repositories: vec![repo.name().to_owned()],
            permissions: [("contents".into(), "read".into())].into(),
            ..TokenRequest::default()
        };
        let token = self
            .client
            .installation_token(&auth, run.installation_id, &request)
            .await?;
        let path = [".github", "workflows", &run.workflow];
        let yaml = self.client.text_file(&token.token, &repo, &run.sha, &path).await?;
        Ok(yaml.is_some_and(|yaml| uploads_release(&yaml)))
    }

    /// The workflow that uploads a Sokmo release, if there is one.
    async fn workflow(&self, token: &Secret, repo: &RepoName, branch: &str) -> laravel::Result<Option<Workflow>> {
        let mut entries = self
            .client
            .directory(token, repo, branch, &[".github", "workflows"])
            .await
            .map_err(unavailable)?;
        entries.retain(|e| e.kind == "file" && (e.name.ends_with(".yml") || e.name.ends_with(".yaml")));
        entries.retain(|e| e.size.is_none_or(|size| size <= MOST_TEXT as u64));
        let likely = |name: &str| {
            ["sokmo", "deploy", "release", "build"]
                .iter()
                .any(|word| name.contains(word))
        };
        entries.sort_by_key(|e| (e.name != "sokmo.yml", !likely(&e.name)));
        let many = entries.len() > WORKFLOWS;
        for entry in entries.into_iter().take(WORKFLOWS) {
            let yaml = self
                .client
                .text_file(token, repo, branch, &[".github", "workflows", &entry.name])
                .await
                .map_err(unavailable)?;
            if let Some(yaml) = yaml.as_deref().filter(|yaml| uploads_release(yaml)) {
                return Ok(Some(Workflow {
                    binary: workflow_binary(yaml),
                    php: workflow_php(yaml),
                    builds_branch: builds_branch(yaml, branch),
                    file: entry.name,
                }));
            }
        }
        if many {
            return Err(laravel::Error::msg("This repository has too many workflows to read."));
        }
        Ok(None)
    }
}

/// The parts of `apps/shop`. `None` for a path that could leave the repository.
fn folders(path: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = path.split('/').collect();
    let plain = |part: &&str| {
        !matches!(*part, "" | "." | "..") && !part.contains(['\\', ':']) && !part.contains(char::is_control)
    };
    parts.iter().all(plain).then_some(parts)
}

fn detect(files: &Files) -> Detection {
    let project = recognise(files, today());
    let cargo = files.text("Cargo.toml");
    let module = files.text("go.mod");
    // Without Laravel these still help a person to fill in the form.
    let mut detected = match (project.kind.value, cargo, module) {
        (Some(Kind::LaravelPhp), ..) => Detection {
            runtime: Some(Runtime::Php),
            ..Default::default()
        },
        (Some(Kind::LaravelRust) | None, Some(cargo), _) => Detection {
            runtime: Some(Runtime::Rust),
            program: rust_binary(cargo)
                .map(|name| Answer::found(name, "Cargo.toml"))
                .unwrap_or_default(),
            ..Default::default()
        },
        (_, _, Some(module)) => go_project(module, &files.folders_in("cmd")),
        _ => Detection::default(),
    };
    detected.project = Some(project);
    detected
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

/// A setting of the build job, as Sokmo's build workflows write it.
fn workflow_setting<'a>(yaml: &'a str, name: &str) -> Option<&'a str> {
    yaml.lines().find_map(|line| {
        let value = line.trim().strip_prefix(name)?.strip_prefix(':')?;
        Some(unquoted(value.split(" #").next()?))
    })
}

fn workflow_binary(yaml: &str) -> Option<String> {
    // The template's own placeholder says nothing about this app.
    binary(workflow_setting(yaml, "BINARY_NAME")?).filter(|name| name != "example-app")
}

/// `8.5` also for an exact version, such as `8.5.14`.
fn workflow_php(yaml: &str) -> Option<String> {
    let mut parts = workflow_setting(yaml, "PHP_VERSION")?.split('.');
    let short = format!("{}.{}", parts.next()?, parts.next()?);
    short.parse::<PhpVersion>().is_ok().then_some(short)
}

/// Whether `on: push` of a workflow covers `branch`. Reads the forms people write by hand, and says
/// `None` for the rest, such as patterns.
fn builds_branch(yaml: &str, branch: &str) -> Option<bool> {
    let lines: Vec<(usize, &str)> = yaml
        .lines()
        .map(|line| (line.len() - line.trim_start().len(), uncommented(line)))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let block = |from: usize| {
        let depth = lines[from].0;
        let inside = move |(at, text): &&(usize, &str)| *at > depth || (*at == depth && text.starts_with("- "));
        lines[from + 1..].iter().take_while(inside)
    };
    let value = |text: &str, key: &str| {
        let (name, value) = text.split_once(':')?;
        (unquoted(name) == key).then(|| value.trim().to_owned())
    };
    let find = |from: usize, key: &str| {
        let depth = block(from).next()?.0;
        let within = block(from).count();
        (from + 1..=from + within)
            .filter(|index| lines[*index].0 == depth)
            .find_map(|index| Some((index, value(lines[index].1, key)?)))
    };

    let (on, inline) = lines
        .iter()
        .enumerate()
        .filter(|(_, (depth, _))| *depth == 0)
        .find_map(|(index, (_, text))| Some((index, value(text, "on")?)))?;
    if !inline.is_empty() {
        return Some(names(&inline).iter().any(|event| event == "push"));
    }
    let Some((push, inline)) = find(on, "push") else {
        return Some(block(on).any(|(_, text)| unquoted(text.trim_start_matches("- ")) == "push"));
    };
    if !inline.is_empty() || find(push, "branches-ignore").is_some() {
        return None;
    }
    let Some((branches, inline)) = find(push, "branches") else {
        return find(push, "tags").is_none().then_some(true);
    };
    let wanted: Vec<String> = if inline.is_empty() {
        block(branches)
            .filter_map(|(_, text)| Some(unquoted(text.strip_prefix("- ")?).to_owned()))
            .collect()
    } else {
        names(&inline)
    };
    let exact = wanted.iter().any(|name| name == branch || name == "**");
    let pattern = wanted
        .iter()
        .any(|name| name != "**" && name.contains(['*', '?', '!', '+', '[', '$']));
    if pattern { None } else { Some(exact) }
}

fn uncommented(line: &str) -> &str {
    let line = line.trim();
    if line.starts_with('#') {
        return "";
    }
    line.split(" #").next().unwrap_or_default().trim_end()
}

fn unquoted(text: &str) -> &str {
    text.trim().trim_matches(['\'', '"'])
}

/// The items of `[a, b]`, or the one value.
fn names(value: &str) -> Vec<String> {
    let list = value.trim().trim_start_matches('[').trim_end_matches(']');
    list.split(',').map(|name| unquoted(name).to_owned()).collect()
}

fn rust_binary(contents: &str) -> Option<String> {
    let cargo = crate::support::toml::read(contents)?;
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
        // A Go build names its file on the command line, so this is only likely.
        program: match (&command, module) {
            (Some(command), _) => Answer::guessed(command.clone(), "cmd"),
            (None, Some(module)) => Answer::guessed(module, "go.mod"),
            (None, None) => Answer::default(),
        },
        go_command: command,
        ..Default::default()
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
    fn the_workflow_names_the_binary() {
        let yaml = "env:\n    # comment\n    BINARY_NAME: sokmo-hello-go\n    NPM_BUILD_SCRIPT: build\n";
        assert_eq!(workflow_binary(yaml).as_deref(), Some("sokmo-hello-go"));
        assert_eq!(
            workflow_binary("BINARY_NAME: \"shop\" # the site's binary").as_deref(),
            Some("shop")
        );
        assert_eq!(workflow_binary("BINARY_NAME: ${{ vars.NAME }}"), None);
        assert_eq!(workflow_binary("name: build"), None);
        assert_eq!(workflow_binary("BINARY_NAME: example-app"), None);
    }

    #[test]
    fn the_workflow_names_its_php_version() {
        let template = include_str!("../../../ops/github-actions/deploy-php.yml");
        assert_eq!(workflow_php(template).as_deref(), Some(PhpVersion::SUGGESTED.as_str()));
        for (yaml, php) in [
            ("PHP_VERSION: 8.4 # as on the server", Some("8.4")),
            ("PHP_VERSION: \"8.3.27\"", Some("8.3")),
            ("PHP_VERSION: ${{ vars.PHP }}", None),
            ("PHP_VERSION: 7.4", None),
            ("php-version: 8.4", None),
        ] {
            assert_eq!(workflow_php(yaml).as_deref(), php, "{yaml}");
        }
    }

    #[test]
    fn a_push_to_the_branch_starts_the_workflow_or_not() {
        let block = |branches: &str| {
            format!("name: Build\non:\n    push:\n{branches}    workflow_dispatch:\njobs:\n    push:\n")
        };
        for (yaml, main, staging) in [
            (
                include_str!("../../../ops/github-actions/deploy-rust.yml").to_owned(),
                Some(true),
                Some(false),
            ),
            (
                block("        branches: [main, \"staging\"] # both\n"),
                Some(true),
                Some(true),
            ),
            (
                block("        branches:\n            - main\n            # - staging\n"),
                Some(true),
                Some(false),
            ),
            (
                block("        branches:\n        - 'staging'\n"),
                Some(false),
                Some(true),
            ),
            (block("        branches: ['**']\n"), Some(true), Some(true)),
            (block(""), Some(true), Some(true)),
            (block("        branches: ['stag*']\n"), None, None),
            (block("        branches-ignore: [main]\n"), None, None),
            (block("        tags: ['v1']\n"), None, None),
            ("on: push\n".to_owned(), Some(true), Some(true)),
            (
                "on: [pull_request, workflow_dispatch]\n".to_owned(),
                Some(false),
                Some(false),
            ),
            ("\"on\":\n  - push\n".to_owned(), Some(true), Some(true)),
            (
                "on:\n  workflow_dispatch:\njobs:\n  push:\n".to_owned(),
                Some(false),
                Some(false),
            ),
            ("jobs: {}\n".to_owned(), None, None),
        ] {
            assert_eq!(builds_branch(&yaml, "main"), main, "{yaml}");
            assert_eq!(builds_branch(&yaml, "staging"), staging, "{yaml}");
        }
    }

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
    fn a_folder_stays_inside_the_repository() {
        assert_eq!(folders("apps/shop"), Some(vec!["apps", "shop"]));
        for path in [
            "",
            "/",
            "/apps",
            "apps/",
            "apps//shop",
            "../other",
            "apps/..",
            "a\\b",
            "main:a",
            "a\nb",
        ] {
            assert_eq!(folders(path), None, "{path:?}");
        }
    }

    #[test]
    fn go_prefers_a_clear_command() {
        let module = "module example.com/team/shop\n";
        assert_eq!(
            go_project(module, &[]).program,
            Answer::guessed("shop".into(), "go.mod")
        );
        let project = go_project(module, &["server".into()]);
        assert_eq!(project.program, Answer::guessed("server".into(), "cmd"));
        assert_eq!(project.go_command.as_deref(), Some("server"));
    }

    #[test]
    fn only_an_upload_of_the_sha_artifact_matches() {
        for file in [
            include_str!("../../../ops/github-actions/deploy-rust.yml"),
            include_str!("../../../ops/github-actions/deploy-go.yml"),
            include_str!("../../../ops/github-actions/deploy-php.yml"),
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
