use super::*;

/// Metadata visible to an installation, without credentials or repository contents.
#[derive(serde::Serialize, Deserialize, Clone, Debug)]
pub struct AccessibleRepository {
    /// Stays when the repository is renamed. `None` in a list that was kept before this field existed.
    #[serde(default)]
    pub id: Option<u64>,
    /// Owner and repository name.
    pub full_name: String,
    /// Whether access is restricted.
    pub private: bool,
    /// Deployment branch suggested by the repository.
    pub default_branch: String,
    /// ISO timestamp of the latest push.
    pub pushed_at: Option<String>,
    #[serde(default)]
    owner: Option<Owner>,
}

#[derive(serde::Serialize, Deserialize, Clone, Debug)]
struct Owner {
    #[serde(rename = "type")]
    kind: String,
}

impl AccessibleRepository {
    /// Organization installations have a separate settings page.
    pub fn organization(&self) -> Option<&str> {
        if self.owner.as_ref()?.kind == "Organization" {
            Some(self.full_name.split_once('/')?.0)
        } else {
            None
        }
    }
}

/// One directory entry returned by the Contents API.
#[derive(Deserialize)]
pub struct ContentEntry {
    /// File or directory name.
    pub name: String,
    /// GitHub's entry type, e.g. `dir` or `file`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The size of a file in bytes.
    #[serde(default)]
    pub size: Option<u64>,
}

/// What stands at a path of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitObject {
    /// `None` when it is not text, or longer than GitHub puts in one answer (about 500 kB).
    File(Option<String>),
    /// The names in it, with one level below them.
    Folder(Vec<TreeEntry>),
}

/// A name in a folder of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    /// File or folder name.
    pub name: String,
    /// Whether it is a folder.
    pub folder: bool,
    /// The names in that folder. Theirs are not read.
    pub inside: Vec<TreeEntry>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum RawObject {
    #[serde(rename_all = "camelCase")]
    Blob {
        text: Option<String>,
        is_truncated: bool,
    },
    Tree {
        entries: Vec<RawEntry>,
    },
    #[serde(other)]
    Other,
}

/// The longest text file that is read.
pub const MOST_TEXT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct RawEntry {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    object: Option<RawInside>,
}

#[derive(Deserialize)]
struct RawInside {
    #[serde(default)]
    entries: Vec<RawEntry>,
}

impl From<RawEntry> for TreeEntry {
    fn from(entry: RawEntry) -> Self {
        let inside = entry.object.map(|object| object.entries).unwrap_or_default();
        Self {
            folder: entry.kind == "tree",
            name: entry.name,
            inside: inside.into_iter().map(Self::from).collect(),
        }
    }
}

/// Asks for `count` paths under the names `p0`, `p1` and so on. The paths themselves are variables.
fn objects_query(count: usize) -> String {
    use std::fmt::Write;
    let (mut variables, mut fields) = (String::new(), String::new());
    for n in 0..count {
        let _ = write!(variables, ", $e{n}: String!");
        let _ = write!(fields, " p{n}: object(expression: $e{n}) {{ ...it }}");
    }
    format!(
        "query($owner: String!, $name: String!{variables}) {{ repository(owner: $owner, name: $name) {{{fields} }} }} \
         fragment it on GitObject {{ __typename ... on Blob {{ text isTruncated }} \
         ... on Tree {{ entries {{ name type object {{ ... on Tree {{ entries {{ name type }} }} }} }} }} }}"
    )
}

/// The newest commit of a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The commit.
    pub sha: String,
    /// Its whole message.
    pub message: String,
    /// GitHub's own time when it said so, as its `Date` header has it.
    pub said_at: Option<String>,
}

impl<C: HttpClient> GitHubClient<C> {
    /// Reads several files and folders of a branch or commit in one request, in the order of `paths`.
    /// `None` for a path that is not there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`] also when GitHub answers 200 and names an error in the body.
    pub async fn objects(
        &self,
        token: &Secret,
        repo: &RepoName,
        reference: &str,
        paths: &[String],
    ) -> Result<Vec<Option<GitObject>>, Error> {
        #[derive(Deserialize)]
        struct Answer {
            data: Option<Data>,
            #[serde(default)]
            errors: Vec<Problem>,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: Option<BTreeMap<String, Option<RawObject>>>,
        }
        #[derive(Deserialize)]
        struct Problem {
            #[serde(default, rename = "type")]
            kind: Option<String>,
            message: String,
        }

        let mut variables: BTreeMap<String, String> = paths
            .iter()
            .enumerate()
            .map(|(n, path)| (format!("e{n}"), format!("{reference}:{path}")))
            .collect();
        variables.insert("owner".into(), repo.owner().into());
        variables.insert("name".into(), repo.name().into());
        let body = serde_json::json!({ "query": objects_query(paths.len()), "variables": variables });

        let mut request = self.request(Method::Post, self.url(&["graphql"], &[])?, Some(token.clone()));
        request.headers.push(("content-type", "application/json".to_owned()));
        request.body = Some(serde_json::to_vec(&body).map_err(Error::Encode)?);
        let response = self.http.send(request).await?;
        let answer: Answer = decode(&expect_status(response, 200)?)?;

        let repository = answer.data.and_then(|data| data.repository);
        let problem = answer.errors.into_iter().next();
        let (None, Some(mut found)) = (&problem, repository) else {
            let kind = problem.as_ref().and_then(|problem| problem.kind.as_deref());
            return Err(Error::Api {
                status: match kind {
                    Some("NOT_FOUND") => 404,
                    Some("RATE_LIMITED") => 429,
                    Some("FORBIDDEN") => 403,
                    _ => 502,
                },
                message: problem.map_or_else(
                    || "no message".to_owned(),
                    |problem| problem.message.chars().take(MAX_ERROR_MESSAGE).collect(),
                ),
            });
        };
        Ok((0..paths.len())
            .map(|n| match found.remove(&format!("p{n}"))?? {
                RawObject::Blob { text, is_truncated } => Some(GitObject::File(text.filter(|_| !is_truncated))),
                RawObject::Tree { entries } => Some(GitObject::Folder(entries.into_iter().map(Into::into).collect())),
                RawObject::Other => None,
            })
            .collect())
    }

    async fn page<T: DeserializeOwned>(&self, token: &Secret, path: &[&str], page: usize) -> Result<T, Error> {
        let url = self.url(
            path,
            &[("per_page", &PER_PAGE.to_string()), ("page", &page.to_string())],
        )?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        decode(&expect_status(response, 200)?)
    }

    /// Asks GitHub for the app itself (`GET /app`). `false`: GitHub does not know it, because its owner deleted it.
    pub async fn knows(&self, app: &AppAuth) -> Result<bool, Error> {
        let url = self.url(&["app"], &[])?;
        let response = self.http.send(self.request(Method::Get, url, Some(app.jwt()?))).await?;
        if response.status == 404 {
            return Ok(false);
        }
        expect_status(response, 200)?;
        Ok(true)
    }

    /// Reads the installation account, even if it grants access to no repositories.
    pub async fn installation(&self, app: &AppAuth, id: u64) -> Result<crate::webhook::Installation, Error> {
        let url = self.url(&["app", "installations", &id.to_string()], &[])?;
        let response = self.http.send(self.request(Method::Get, url, Some(app.jwt()?))).await?;
        decode(&expect_status(response, 200)?)
    }

    /// Lists every repository this installation token can access.
    pub async fn repositories(&self, token: &Secret) -> Result<Vec<AccessibleRepository>, Error> {
        #[derive(Deserialize)]
        struct Page {
            total_count: usize,
            repositories: Vec<AccessibleRepository>,
        }
        let mut repositories = Vec::new();
        let mut page = 1;
        loop {
            let batch: Page = self.page(token, &["installation", "repositories"], page).await?;
            let empty = batch.repositories.is_empty();
            repositories.extend(batch.repositories);
            if empty || repositories.len() >= batch.total_count {
                break;
            }
            page += 1;
        }
        repositories.sort_by(|a, b| b.pushed_at.cmp(&a.pushed_at).then(a.full_name.cmp(&b.full_name)));
        Ok(repositories)
    }

    /// Lists branch names across all pages.
    pub async fn branches(&self, token: &Secret, repo: &RepoName) -> Result<Vec<String>, Error> {
        #[derive(Deserialize)]
        struct Branch {
            name: String,
        }
        let mut branches = Vec::new();
        let mut page = 1;
        loop {
            let batch: Vec<Branch> = self
                .page(token, &["repos", repo.owner(), repo.name(), "branches"], page)
                .await?;
            let last = batch.len() < PER_PAGE;
            branches.extend(batch.into_iter().map(|b| b.name));
            if last {
                return Ok(branches);
            }
            page += 1;
        }
    }

    /// The newest commit of a branch (`GET /repos/{owner}/{repo}/branches/{branch}`). `None` when there is no
    /// such branch.
    pub async fn branch_head(&self, token: &Secret, repo: &RepoName, branch: &str) -> Result<Option<Head>, Error> {
        #[derive(Deserialize)]
        struct Branch {
            commit: Tip,
        }
        #[derive(Deserialize)]
        struct Tip {
            sha: String,
            commit: Details,
        }
        #[derive(Deserialize)]
        struct Details {
            message: String,
        }
        let url = self.url(&["repos", repo.owner(), repo.name(), "branches", branch], &[])?;
        let response = self
            .http
            .send(self.request(Method::Get, url, Some(token.clone())))
            .await?;
        if response.status == 404 {
            return Ok(None);
        }
        let response = expect_status(response, 200)?;
        let branch: Branch = decode(&response)?;
        Ok(Some(Head {
            sha: branch.commit.sha,
            message: branch.commit.commit.message,
            said_at: response.date,
        }))
    }

    async fn contents(
        &self,
        token: &Secret,
        repo: &RepoName,
        branch: &str,
        path: &[&str],
        raw: bool,
    ) -> Result<Option<HttpResponse>, Error> {
        let mut parts = vec!["repos", repo.owner(), repo.name(), "contents"];
        parts.extend_from_slice(path);
        let url = self.url(&parts, &[("ref", branch)])?;
        let mut request = self.request(Method::Get, url, Some(token.clone()));
        if raw {
            request.most = MOST_TEXT;
            request.headers.retain(|(name, _)| *name != "accept");
            request
                .headers
                .push(("accept", "application/vnd.github.raw+json".into()));
        }
        let response = self.http.send(request).await?;
        if response.status == 404 {
            return Ok(None);
        }
        expect_status(response, 200).map(Some)
    }

    /// Reads a directory at a branch. Missing directories have no entries.
    pub async fn directory(
        &self,
        token: &Secret,
        repo: &RepoName,
        branch: &str,
        path: &[&str],
    ) -> Result<Vec<ContentEntry>, Error> {
        match self.contents(token, repo, branch, path, false).await? {
            Some(response) => decode(&response),
            None => Ok(vec![]),
        }
    }

    /// Reads a small text file at a branch, without following download links.
    pub async fn text_file(
        &self,
        token: &Secret,
        repo: &RepoName,
        branch: &str,
        path: &[&str],
    ) -> Result<Option<String>, Error> {
        Ok(self
            .contents(token, repo, branch, path, true)
            .await?
            .filter(|response| response.body.len() <= MOST_TEXT)
            .and_then(|response| String::from_utf8(response.body).ok()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeHttpClient;
    use serde_json::json;

    #[tokio::test]
    async fn only_a_404_means_that_the_app_is_gone() -> Result<(), Error> {
        let client = GitHubClient::new(FakeHttpClient::new());
        let pem = Secret::new(include_str!("../../tests/fixtures/test-app-key.pem"));
        let app = AppAuth::from_pem("4242", &pem)?;
        client
            .http()
            .respond(200, "{}")
            .respond(404, r#"{"message":"Integration not found"}"#);
        assert!(client.knows(&app).await?);
        assert!(!client.knows(&app).await?);
        for status in [401, 403, 500] {
            client.http().respond(status, "{}");
            assert!(client.knows(&app).await.is_err(), "{status}");
        }
        client.http().fail("no route");
        assert!(client.knows(&app).await.is_err());
        assert!(client.http().requests()[0].url.ends_with("/app"));
        Ok(())
    }

    #[tokio::test]
    async fn discovery_follows_pages_and_encodes_branch_names() -> Result<(), Error> {
        let client = GitHubClient::new(FakeHttpClient::new());
        let http = client.http();
        let token = Secret::new("installation");
        for name in ["z", "a"] {
            http.respond(200,json!({"total_count":2,"repositories":[{"full_name":format!("team/{name}"),"default_branch":"dev","private":true}]}).to_string());
        }
        let rows = client.repositories(&token).await?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].full_name, "team/a");
        let repo = RepoName::parse(&rows[0].full_name)?;
        let branches: Vec<_> = (0..100).map(|n| json!({"name":n.to_string()})).collect();
        http.respond(200, json!(branches).to_string())
            .respond(200, r#"[{"name":"release/web"}]"#);
        assert_eq!(client.branches(&token, &repo).await?.len(), 101);
        http.respond(404, "").respond(200, "module example.org/team/api");
        assert!(
            client
                .directory(&token, &repo, "dev", &[".github", "workflows"])
                .await?
                .is_empty()
        );
        assert_eq!(
            client
                .text_file(&token, &repo, "release/web", &["go.mod"])
                .await?
                .as_deref(),
            Some("module example.org/team/api")
        );
        let requests = http.requests();
        assert!(
            requests
                .iter()
                .all(|req| req.method == Method::Get && req.bearer.as_ref() == Some(&token))
        );
        assert!(
            requests[1]
                .url
                .ends_with("/installation/repositories?per_page=100&page=2")
        );
        assert!(requests[3].url.ends_with("/repos/team/a/branches?per_page=100&page=2"));
        assert!(requests[5].url.ends_with("/contents/go.mod?ref=release%2Fweb"));
        assert_eq!(requests[5].header("accept"), Some("application/vnd.github.raw+json"));
        Ok(())
    }

    #[tokio::test]
    async fn several_paths_are_one_request() -> Result<(), Error> {
        let client = GitHubClient::new(FakeHttpClient::new());
        let http = client.http();
        let token = Secret::new("installation");
        let repo = RepoName::parse("team/a")?;
        let blob = |text: &str, cut: bool| json!({"__typename":"Blob","text":text,"isTruncated":cut});
        http.respond(
            200,
            json!({"data":{"repository":{
                "p0": blob("{}", false),
                "p1": blob("{", true),
                "p2": {"__typename":"Tree","entries":[
                    {"name":"shop","type":"tree","object":{"entries":[{"name":"artisan","type":"blob"}]}},
                    {"name":"README.md","type":"blob","object":{}},
                    {"name":"module","type":"commit","object":null},
                ]},
                "p3": null,
            }}})
            .to_string(),
        );
        let paths = ["composer.json", "composer.lock", "apps", "a\"}{b"].map(str::to_owned);
        let found = client.objects(&token, &repo, "release/web", &paths).await?;
        let entry = |name: &str, folder: bool, inside: Vec<TreeEntry>| TreeEntry {
            name: name.into(),
            folder,
            inside,
        };
        assert_eq!(
            found,
            [
                Some(GitObject::File(Some("{}".into()))),
                Some(GitObject::File(None)),
                Some(GitObject::Folder(vec![
                    entry("shop", true, vec![entry("artisan", false, vec![])]),
                    entry("README.md", false, vec![]),
                    entry("module", false, vec![]),
                ])),
                None,
            ]
        );
        let sent = &http.requests()[0];
        assert_eq!(
            (sent.method, sent.url.as_str()),
            (Method::Post, "https://api.github.com/graphql")
        );
        let body = sent.body.as_deref().unwrap_or_default();
        let body: serde_json::Value = serde_json::from_slice(body).map_err(Error::Decode)?;
        assert_eq!(body["variables"]["e3"], "release/web:a\"}{b");
        assert!(!body["query"].to_string().contains("release/web"));

        for (kind, status) in [("NOT_FOUND", 404), ("RATE_LIMITED", 429), ("SOMETHING", 502)] {
            let body = json!({"data":{"repository":null},"errors":[{"type":kind,"message":"No"}]});
            http.respond(200, body.to_string());
            let answer = client.objects(&token, &repo, "main", &paths).await;
            assert!(matches!(answer, Err(Error::Api { status: given, .. }) if given == status));
        }
        Ok(())
    }
}
