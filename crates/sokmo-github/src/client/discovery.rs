use super::*;

/// Metadata visible to an installation, without credentials or repository contents.
#[derive(serde::Serialize, Deserialize, Clone, Debug)]
pub struct AccessibleRepository {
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

impl<C: HttpClient> GitHubClient<C> {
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
            .filter(|response| response.body.len() <= 1_048_576)
            .and_then(|response| String::from_utf8(response.body).ok()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeHttpClient;
    use serde_json::json;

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
}
