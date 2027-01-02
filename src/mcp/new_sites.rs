//! What Sokmo finds in a repository, and a new site filled in from it: the same as the create page
//! does. What only a person can decide comes back as a question.

use std::collections::HashSet;

use sokmo_engine::database::DatabaseKind;
use sokmo_mcp::{
    AppPhp, BuildState, BuildWorkflow, Caller, DatabaseChoice, DatabaseKindChoice, FolderApp, Found, PanelError,
    RepositoryApp,
};

use super::{Result, allowed_sites, id, internal, lookup_error, signed, team, team_server};
use crate::actions::build_memory::Memory;
use crate::actions::build_memory::too_small;
use crate::actions::php_versions::cannot_host;
use crate::actions::server_builds::cannot_build;
use crate::actions::sites::usual_database;
use crate::models::{BuildsOn, ProgramState, Runtime, Server, ServerRole, ServerStatus, Site, SiteMove};
use crate::services::build_file::{self, program_of};
use crate::services::github::{Detection, GitHub, ONLY_THE_TOP};
use crate::services::recognise::{Answer, Apps, Certainty, Database, Feature, Kind, Project, Reason, plain_name};
use crate::support::site_name;

/// The form suggests the same for such an app, but an agent never has a program installed that nobody named.
const PHP_DATABASE: &str = "Which database? The app does not say. Most Laravel apps on PHP use MySQL. Pass mysql, \
                            mariadb, postgresql or sqlite as database_kind.";

/// How many servers a question names.
const NAMED: usize = 20;

pub(super) const fn runtime(runtime: Runtime) -> sokmo_mcp::Runtime {
    match runtime {
        Runtime::Unknown => sokmo_mcp::Runtime::Unknown,
        Runtime::Rust => sokmo_mcp::Runtime::Rust,
        Runtime::Go => sokmo_mcp::Runtime::Go,
        Runtime::Php => sokmo_mcp::Runtime::Php,
    }
}

/// The kind as `sites.database_kind` has it.
pub(super) const fn kind_key(kind: DatabaseKindChoice) -> &'static str {
    match kind {
        DatabaseKindChoice::Postgresql => "postgresql",
        DatabaseKindChoice::Mysql => "mysql",
        DatabaseKindChoice::Mariadb => "mariadb",
        DatabaseKindChoice::Sqlite => "sqlite",
    }
}

const fn choice_of(kind: DatabaseKind) -> DatabaseKindChoice {
    match kind {
        DatabaseKind::Postgresql => DatabaseKindChoice::Postgresql,
        DatabaseKind::Mysql => DatabaseKindChoice::Mysql,
        DatabaseKind::Mariadb => DatabaseKindChoice::Mariadb,
    }
}

const fn runtime_of(kind: Kind) -> Runtime {
    match kind {
        Kind::LaravelRust => Runtime::Rust,
        Kind::LaravelGo => Runtime::Go,
        Kind::LaravelPhp => Runtime::Php,
    }
}

const fn app_name(runtime: Runtime) -> &'static str {
    match runtime {
        Runtime::Unknown => "unknown language",
        Runtime::Rust => "Laravel for Rust",
        Runtime::Go => "Laravel for Go",
        Runtime::Php => "Laravel PHP",
    }
}

/// One app in a repository.
struct App {
    repository: String,
    branch: String,
    folder: Option<String>,
    found: Detection,
    /// The apps in the folders, when the top has none.
    apps: Option<Apps>,
    /// Apps of ours that `apps` leaves out, because the name of the folder is not a plain one.
    unnamed: usize,
}

/// Reads the app. When only one folder has an app that Sokmo runs, it is that one.
async fn read(caller: &Caller, repository: &str, branch: Option<&str>, folder: Option<&str>) -> Result<App> {
    let github = laravel::resolve::<GitHub>().await.map_err(internal)?;
    let team = team(caller);
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => {
            let catalog = github.repositories(team, false, "").await.map_err(lookup_error)?;
            let mut all = catalog.repositories.into_iter();
            all.find(|one| one.full_name.eq_ignore_ascii_case(repository))
                .map(|one| one.default_branch)
                .ok_or_else(|| PanelError::NotFound("Repository not available to this team.".into()))?
        }
    };
    let mut found = github
        .inspect(team, repository, &branch, folder)
        .await
        .map_err(lookup_error)?;
    let mut folder = folder.map(str::to_owned);
    let mut apps = found.apps.take();
    let mut unnamed = 0;
    if let Some(apps) = &mut apps {
        apps.list.retain(|app| {
            let plain = plain_name(&app.folder);
            unnamed += usize::from(!plain && app.kind.is_some());
            plain
        });
    }
    let only = apps.as_ref().filter(|_| unnamed == 0).and_then(|apps| {
        let mut ours = apps.list.iter().filter(|app| app.kind.is_some());
        ours.next().filter(|_| ours.next().is_none())
    });
    if let Some(app) = only {
        found = github
            .inspect(team, repository, &branch, Some(&app.folder))
            .await
            .map_err(lookup_error)?;
        folder = Some(app.folder.clone());
    }
    Ok(App {
        repository: repository.to_owned(),
        branch,
        folder,
        found,
        apps,
        unnamed,
    })
}

impl App {
    fn project(&self) -> Option<&Project> {
        self.found
            .project
            .as_ref()
            .filter(|project| project.kind.value.is_some())
    }

    fn runtime(&self) -> Option<Runtime> {
        Some(runtime_of(self.project()?.kind.value?))
    }

    /// Which app, when several folders have one.
    fn question(&self) -> Option<String> {
        let ours = self.apps.iter().flat_map(|apps| &apps.list);
        let ours: Vec<String> = ours
            .filter_map(|app| Some(format!("{} ({})", app.folder, app_name(runtime_of(app.kind?)))))
            .collect();
        if self.folder.is_none() && self.unnamed > 0 {
            let others = if ours.is_empty() {
                String::new()
            } else {
                format!(" Others are {}.", ours.join(", "))
            };
            return Some(format!(
                "Which app of {} is this site? A folder with an app has spaces or special characters in its name, so ask \
                 the person for it.{others} Pass the answer as folder.",
                self.repository,
            ));
        }
        (self.folder.is_none() && ours.len() > 1).then(|| {
            format!(
                "Which app of {} is this site? There are {}: {}. Pass the answer as folder.",
                self.repository,
                ours.len(),
                ours.join(", ")
            )
        })
    }

    /// Its build needs Node.js.
    fn has_a_frontend(&self) -> bool {
        self.found.server_build.frontend.is_some()
    }

    /// Why this server is not the one to build it.
    async fn wants_another(&self, server: &Server) -> Result<Option<String>> {
        let old = cannot_build(server, self.has_a_frontend());
        if old.is_some() || !self.has_a_frontend() {
            return Ok(old);
        }
        let memory = Memory::of(server.id).await.map_err(internal)?;
        let library = self
            .found
            .server_build
            .frontend
            .as_ref()
            .and_then(|found| found.library);
        Ok(too_small(server, memory, library))
    }

    /// Why there can be no site. `None` also when a file could not be read, because a person may know more.
    fn refusal(&self) -> Option<String> {
        const RUNS: &str = "Sokmo runs Laravel apps, in PHP, Rust and Go.";
        if self.project().is_some() {
            return self
                .folder
                .as_ref()
                .filter(|_| self.found.workflow == Some(false))
                .map(|folder| {
                    format!(
                        "Sokmo cannot build an app from a folder yet. It can deploy {folder} when the repository has a \
                         GitHub Actions workflow of its own that packs only that folder and uploads it as the artifact \
                         sokmo-<commit sha>."
                    )
                });
        }
        let project = self
            .found
            .project
            .as_ref()
            .filter(|project| project.unread.is_empty())?;
        if self.question().is_some() {
            return None;
        }
        Some(match (project.other, &project.lacking[..], project.looks_like) {
            (Some(other), ..) => format!("This app is not Laravel but {}. {RUNS}", other.replace('_', " ")),
            (_, [lack, ..], _) => format!("The {} here has no {} in it. {RUNS}", lack.file, lack.needs),
            (.., Some(language)) => format!("This looks like {language}, not a Laravel app. {RUNS}"),
            _ => format!("There is no Laravel app at the top of {}. {RUNS}", self.branch),
        })
    }

    fn workflow_file(&self) -> Option<&str> {
        self.found.workflow_file.as_deref().filter(|name| plain_name(name))
    }

    fn binary(&self) -> String {
        let found = self.found.binary.clone();
        found.unwrap_or_else(|| program_of(&self.repository))
    }

    fn laravel_php(&self) -> Option<u32> {
        self.project()?.laravel_major
    }

    /// The database that its files name.
    fn named_database(&self) -> Option<DatabaseKindChoice> {
        let database = &self.project()?.database;
        match database.value? {
            Database::Postgresql => Some(DatabaseKindChoice::Postgresql),
            Database::Mysql => Some(DatabaseKindChoice::Mysql),
            Database::Mariadb => Some(DatabaseKindChoice::Mariadb),
            Database::Sqlite if database.certainty == Certainty::Found => Some(DatabaseKindChoice::Sqlite),
            Database::Sqlite | Database::Sqlserver => None,
        }
    }

    /// Laravel answers on `/up` from version 11. An older app has only its own pages.
    fn health_path(&self) -> &'static str {
        if self.laravel_php().is_some_and(|major| major < 11) {
            "/"
        } else {
            "/up"
        }
    }

    /// Laravel has a driver of its own for MariaDB from version 11, and Sokmo writes its name.
    fn too_old_for(&self, kind: DatabaseKindChoice) -> Option<String> {
        let major = self.laravel_php().filter(|major| *major < 11)?;
        (kind == DatabaseKindChoice::Mariadb).then(|| {
            format!("Laravel {major} has no driver for MariaDB. Pass mysql, or update the app to Laravel 11 first.")
        })
    }

    /// The database that the app is made for, when that is not the one of `kind`.
    fn other_database(&self, kind: DatabaseKindChoice) -> Option<String> {
        let database = &self.project()?.database;
        let value = database.value?;
        let same = matches!(
            (value, kind),
            (Database::Postgresql, DatabaseKindChoice::Postgresql)
                | (Database::Mysql, DatabaseKindChoice::Mysql)
                | (Database::Mariadb, DatabaseKindChoice::Mariadb)
                | (Database::Sqlite, DatabaseKindChoice::Sqlite)
        );
        // One driver of Rust and Go talks to both.
        let same = same
            || self.runtime() != Some(Runtime::Php)
                && matches!(value, Database::Mysql | Database::Mariadb)
                && matches!(kind, DatabaseKindChoice::Mysql | DatabaseKindChoice::Mariadb);
        let sure = database.certainty == Certainty::Found;
        (!same).then(|| {
            let how = if sure { "is built for" } else { "probably uses" };
            format!("The app {how} {}.", database_name(value))
        })
    }

    /// Which database, when the app is made for another one than PostgreSQL, or is PHP and does not say.
    /// SQLite in `.env.example` is only what every new Laravel app starts with.
    fn database_question(&self) -> Option<String> {
        let database = &self.project()?.database;
        let kinds = match database.value {
            Some(Database::Mysql) => "mysql or postgresql",
            Some(Database::Mariadb) => "mariadb or postgresql",
            Some(Database::Sqlite) if database.certainty == Certainty::Found => "sqlite or postgresql",
            Some(Database::Postgresql) => return None,
            _ if self.runtime() == Some(Runtime::Php) => return Some(PHP_DATABASE.to_owned()),
            _ => return None,
        };
        let uses = self.other_database(DatabaseKindChoice::Postgresql)?;
        Some(format!("Which database? {uses} Pass {kinds} as database_kind."))
    }

    /// What a person has to do or to know. `php` is the version of the site, and `kind` its database, or
    /// nothing when it gets none. `on` is who builds it, once that is chosen.
    fn notes(&self, php: Option<&str>, kind: Option<DatabaseKindChoice>, on: Option<BuildsOn>) -> Vec<String> {
        let mut notes = Vec::new();
        if self.found.project.is_none() {
            notes.push(format!(
                "Sokmo could not read {} on {}. Try again.",
                self.repository, self.branch
            ));
        }
        if let Some(project) = self.found.project.as_ref().filter(|project| !project.unread.is_empty()) {
            notes.push(format!(
                "Sokmo could not read {}, so check these answers.",
                project.unread.join(", ")
            ));
        }
        let Some(project) = self.project() else { return notes };
        match self.found.workflow {
            Some(false) if on == Some(BuildsOn::Server) => notes.push(format!(
                "Nothing is deployed yet. Push to {}, or call deploy_site with its newest commit, and the server builds \
                 it. A build runs the app's own code and that of its packages on the server, so only build code you trust.",
                self.branch
            )),
            Some(false) if self.folder.is_none() => notes.push(format!(
                "The repository has no build workflow, so nothing is deployed yet. inspect_repository has the file to add \
                 as {}.{}",
                build_file::PATH,
                if on.is_none() && self.found.server_build.possible {
                    " Or let the server of the site build it, with builds_on."
                } else {
                    ""
                }
            )),
            None => notes.push("GitHub did not say whether there is a build workflow.".into()),
            _ => {}
        }
        let workflow = self.workflow_file().unwrap_or("the build workflow");
        if self.found.builds_branch == Some(false) {
            notes.push(format!("{workflow} does not build pushes to {}.", self.branch));
        }
        if let (Some(built), Some(php)) = (&self.found.workflow_php, php)
            && built != php
        {
            notes.push(format!(
                "{workflow} builds with PHP {built}. Set PHP_VERSION to {php} in it."
            ));
        }
        // Sokmo's own workflow gives a Go program its name.
        let named = self.found.workflow == Some(false) && self.runtime() == Some(Runtime::Go);
        if self.runtime() != Some(Runtime::Php) && !named && self.found.program.certainty != Certainty::Found {
            notes.push(format!(
                "The program is probably called {}. The first deploy fails with a wrong name, so check it.",
                self.binary()
            ));
        }
        if let Some(add) = project.php.as_ref().map(|php| &php.addable_extensions)
            && !add.is_empty()
        {
            notes.push(format!(
                "The app needs these PHP extensions: {}. A person adds them on the PHP page of the site, before the first \
                 deploy.",
                add.join(", ")
            ));
        }
        if let Some(missing) = project.php.as_ref().map(|php| &php.missing_extensions)
            && !missing.is_empty()
        {
            notes.push(format!(
                "The app needs PHP extensions that Sokmo does not offer: {}. A deploy stops without them.",
                missing.join(", ")
            ));
        }
        if let Some(kind) = kind
            && let Some(uses) = self.other_database(kind)
        {
            notes.push(format!("{uses} Sokmo sets up {}.", kind_name(kind)));
        }
        let cannot: Vec<&str> = project
            .running
            .iter()
            .filter(|running| !running.supported)
            .map(|running| feature_name(running.feature))
            .collect();
        if !cannot.is_empty() {
            notes.push(format!("Sokmo cannot run {} yet.", cannot.join(" and ")));
        }
        if let Some(environment) = project
            .environment
            .as_ref()
            .filter(|environment| !environment.asked.is_empty())
        {
            let more = if environment.more > 0 {
                format!(" and {} more", environment.more)
            } else {
                String::new()
            };
            notes.push(format!(
                "Only a person knows the values of {}{more}. Set them before the first deploy.",
                environment.asked.join(", ")
            ));
        }
        notes
    }

    fn php(&self) -> Option<AppPhp> {
        let php = self.project()?.php.as_ref()?;
        Some(AppPhp {
            asked: php.asked.value.clone(),
            suggested: php.suggested.map(|version| version.to_string()),
            reason: self.php_reason()?,
            accepted: php
                .choices
                .iter()
                .filter(|choice| choice.allowed)
                .map(|choice| choice.version.to_string())
                .collect(),
            missing_extensions: php.missing_extensions.clone(),
        })
    }

    fn php_reason(&self) -> Option<String> {
        let php = self.project()?.php.as_ref()?;
        let asked = php.asked.value.as_deref().unwrap_or("another version");
        Some(match (php.suggested, php.reason) {
            (None, reason) => format!(
                "{} accepts none of the PHP versions that Sokmo installs.",
                match (&php.package, reason) {
                    (Some(package), Reason::Package) => format!("The package {package}"),
                    _ => "The app".into(),
                }
            ),
            (_, Reason::Newest) => "The newest that Laravel and its usual extensions fully support.".into(),
            (_, Reason::Platform) => "composer.json is made for it, in config.platform.php.".into(),
            (_, Reason::App) => format!("The newest that the app accepts. It asks for {asked}."),
            (_, Reason::Package) => "The newest that every package of the app accepts.".into(),
            (_, Reason::Only) => format!("The app asks for {asked}. It is new, so some extensions may not work yet."),
            (_, Reason::Unknown) => "The one for new sites. The app does not say which versions it accepts.".into(),
        })
    }

    fn build(&self) -> BuildWorkflow {
        let file = self
            .found
            .build_files
            .iter()
            .find(|file| Some(file.runtime) == self.runtime());
        BuildWorkflow {
            state: match self.found.workflow {
                Some(true) => BuildState::Ready,
                Some(false) => BuildState::Missing,
                None => BuildState::Unknown,
            },
            path: match &self.found.workflow_file {
                Some(_) => self.workflow_file().map(|name| format!(".github/workflows/{name}")),
                None => file.map(|_| build_file::PATH.to_owned()),
            },
            text: file.map(|file| file.text.clone()),
        }
    }
}

const fn database_name(database: Database) -> &'static str {
    match database {
        Database::Postgresql => "PostgreSQL",
        Database::Mysql => "MySQL",
        Database::Mariadb => "MariaDB",
        Database::Sqlite => "SQLite",
        Database::Sqlserver => "SQL Server",
    }
}

const fn kind_name(kind: DatabaseKindChoice) -> &'static str {
    match kind {
        DatabaseKindChoice::Postgresql => "PostgreSQL",
        DatabaseKindChoice::Mysql => "MySQL",
        DatabaseKindChoice::Mariadb => "MariaDB",
        DatabaseKindChoice::Sqlite => "SQLite",
    }
}

const fn feature_name(feature: Feature) -> &'static str {
    match feature {
        Feature::Queue => "Queue worker",
        Feature::Scheduler => "Scheduler",
        Feature::Horizon => "Horizon",
        Feature::Octane => "Octane",
        Feature::Reverb => "Reverb",
    }
}

pub(super) async fn inspect(
    caller: &Caller,
    repository: &str,
    branch: Option<&str>,
    folder: Option<&str>,
) -> Result<RepositoryApp> {
    let app = read(caller, repository, branch, folder).await?;
    let project = app.project();
    let version = |answer: fn(&Project) -> &Answer<String>| project.and_then(|project| answer(project).value.clone());
    let running = |features: &[Feature]| {
        let mut running = project?.running.iter();
        let one = running.find(|running| features.contains(&running.feature))?;
        Some(Found {
            name: feature_name(one.feature).into(),
            certain: one.certainty == Certainty::Found,
            file: Some(one.file.clone()),
        })
    };
    let runs = app.runtime();
    let php = app.php();
    let folders = app.apps.iter().flat_map(|apps| &apps.list).map(|one| FolderApp {
        folder: one.folder.clone(),
        app: one
            .kind
            .map(|kind| app_name(runtime_of(kind)).to_owned())
            .or_else(|| one.other.map(|other| other.replace('_', " ")))
            .unwrap_or_else(|| "unknown".into()),
        supported: one.kind.is_some(),
    });
    Ok(RepositoryApp {
        app: runs.map(|runtime| app_name(runtime).to_owned()),
        runtime: runs.map(runtime),
        laravel_version: version(|project| &project.laravel),
        language_version: version(|project| &project.language),
        binary_name: runs.filter(|runtime| *runtime != Runtime::Php).map(|_| app.binary()),
        health_path: runs.map(|_| app.health_path().to_owned()),
        database: project.and_then(|project| {
            Some(Found {
                name: database_name(project.database.value?).into(),
                certain: project.database.certainty == Certainty::Found,
                file: project.database.file.clone(),
            })
        }),
        queue: running(&[Feature::Queue, Feature::Horizon]),
        scheduler: running(&[Feature::Scheduler]),
        keys_to_fill_in: project
            .and_then(|project| Some(project.environment.as_ref()?.asked.clone()))
            .unwrap_or_default(),
        folders: folders.collect(),
        build: app.build(),
        server_cannot_build: app.found.server_build.reason.map(str::to_owned),
        missing: app
            .refusal()
            .into_iter()
            .chain(
                app.notes(
                    php.as_ref().and_then(|php| php.suggested.as_deref()),
                    // The question says it already.
                    app.database_question()
                        .is_none()
                        .then_some(DatabaseKindChoice::Postgresql),
                    None,
                ),
            )
            .collect(),
        questions: app.question().into_iter().chain(app.database_question()).collect(),
        php,
        repository: app.repository,
        branch: app.branch,
        folder: app.folder,
    })
}

/// A site with everything that its form needs.
pub(super) struct Whole {
    pub server: Server,
    pub name: String,
    pub branch: String,
    pub runtime: Runtime,
    pub php_version: Option<String>,
    pub binary_name: Option<String>,
    pub health_path: Option<String>,
    pub builds_on: BuildsOn,
    pub database_server_id: Option<i64>,
    /// What the answer speaks of, so the site gets nothing else. Nothing when it has no database.
    pub database_kind: Option<DatabaseKindChoice>,
    pub to_do: Vec<String>,
}

fn database_choice(
    site: &sokmo_mcp::NewSite,
    app: Option<&App>,
    runtime: Runtime,
    without: bool,
) -> Option<DatabaseKindChoice> {
    if without {
        return None;
    }
    site.database_kind
        .or_else(|| app.and_then(App::named_database))
        .or_else(|| usual_database(runtime).map(choice_of))
}

/// Fills in what the caller left out. GitHub is asked only when something is missing.
pub(super) async fn fill_in(caller: &Caller, site: &sokmo_mcp::NewSite) -> Result<Whole> {
    let asked = match site.runtime.as_deref() {
        None => None,
        Some("rust") => Some(Runtime::Rust),
        Some("go") => Some(Runtime::Go),
        Some("php") => Some(Runtime::Php),
        Some(_) => return Err(PanelError::InvalidInput("Use rust, go or php.".into())),
    };
    let php = asked == Some(Runtime::Php);
    let needed = site.branch.is_none() || asked.is_none() || (!php && site.binary_name.is_none());
    let without = matches!(site.database, Some(DatabaseChoice::None));
    // Only its files say whether this Laravel has a driver for it.
    let mariadb = !without && site.database_kind == Some(DatabaseKindChoice::Mariadb);
    // And whether its server can build it.
    let on_github = site.builds_on == Some(sokmo_mcp::BuildsOn::Github);
    let useful = php && (site.php_version.is_none() || site.health_path.is_none() || !on_github || mariadb);
    let app = if needed || useful {
        match read(caller, &site.repository, site.branch.as_deref(), site.folder.as_deref()).await {
            Ok(app) => Some(app),
            Err(error) if needed => return Err(error),
            // The caller said what it is, so a site can start with the usual values.
            Err(_) => None,
        }
    } else {
        None
    };
    if let Some(refusal) = app.as_ref().and_then(App::refusal) {
        return Err(PanelError::InvalidInput(refusal));
    }

    if site.builds_on == Some(sokmo_mcp::BuildsOn::Server) {
        let folder = app.as_ref().map_or(&site.folder, |app| &app.folder);
        let refusal = app.as_ref().and_then(|app| app.found.server_refusal());
        if let Some(reason) = refusal.or(folder.as_ref().map(|_| ONLY_THE_TOP)) {
            return Err(PanelError::InvalidInput(reason.to_owned()));
        }
    }
    if let Some(reason) = app.as_ref().and_then(|app| app.too_old_for(site.database_kind?)) {
        return Err(PanelError::InvalidInput(reason));
    }

    let mut questions: Vec<String> = app.iter().filter_map(App::question).collect();
    let found = app.as_ref().and_then(App::runtime);
    if let (Some(asked), Some(found)) = (asked, found)
        && asked != found
    {
        return Err(PanelError::InvalidInput(format!(
            "The repository has a {} app. Leave out runtime.",
            app_name(found)
        )));
    }
    let runtime = asked.or(found);
    let server = match site.server_id {
        Some(id) => Some(team_server(caller, id).await?),
        None => pick_server(caller, runtime, &mut questions).await?,
    };
    if let Some(reason) = server.as_ref().filter(|it| it.role.can_create_site()).and_then(refusal) {
        return Err(PanelError::Conflict(reason));
    }
    let database_server_id = match &server {
        Some(server) => pick_database(caller, site, server, &mut questions).await?,
        None => None,
    };
    if site.database_kind.is_none() && !without {
        let unread = app.as_ref().is_none_or(|app| app.project().is_none());
        questions.extend(match &app {
            Some(app) if !unread => app.database_question(),
            _ => (runtime == Some(Runtime::Php)).then(|| PHP_DATABASE.to_owned()),
        });
    }
    if runtime.is_none() && questions.is_empty() {
        questions.push(format!(
            "What is the app in {}? Sokmo could not read it. Try again, or pass runtime, and binary_name for rust and go.",
            site.repository
        ));
    }
    let (Some(server), Some(runtime), true) = (server, runtime, questions.is_empty()) else {
        let questions = questions.join("\n");
        return Err(PanelError::InvalidInput(format!(
            "A person has to choose first. Ask them, then call create_site again.\n{questions}"
        )));
    };

    let php_version = match (&site.php_version, runtime) {
        (Some(version), _) => Some(version.clone()),
        (None, Runtime::Php) => match app.as_ref().and_then(App::php) {
            Some(AppPhp {
                suggested: None,
                reason,
                ..
            }) => return Err(PanelError::InvalidInput(reason)),
            Some(php) => php.suggested,
            None => Some(sokmo_engine::php::PhpVersion::SUGGESTED.to_string()),
        },
        _ => None,
    };
    let binary_name = match (&site.binary_name, runtime) {
        (None, Runtime::Rust | Runtime::Go) => app.as_ref().map(App::binary),
        (given, _) => given.clone(),
    };
    let name = match &site.name {
        Some(name) => name.trim().to_owned(),
        None => {
            let folder = app
                .as_ref()
                .and_then(|app| app.folder.as_deref())
                .or(site.folder.as_deref());
            free_name(caller, &server, folder.unwrap_or(&site.repository)).await?
        }
    };
    let database_kind = database_choice(site, app.as_ref(), runtime, without);
    let builds_on = match (site.builds_on, &app) {
        (Some(sokmo_mcp::BuildsOn::Server), Some(app))
            if let Some(reason) = cannot_build(&server, app.has_a_frontend()) =>
        {
            return Err(PanelError::InvalidInput(reason));
        }
        (Some(chosen), _) => super::builds::builds_on(chosen),
        // As the form suggests it.
        (None, Some(app))
            if runtime == Runtime::Php
                && app.found.workflow == Some(false)
                && app.found.server_build.possible
                && app.wants_another(&server).await?.is_none() =>
        {
            BuildsOn::Server
        }
        _ => BuildsOn::Github,
    };
    let mut to_do = app
        .as_ref()
        .map(|app| app.notes(php_version.as_deref(), database_kind, Some(builds_on)))
        .unwrap_or_default();
    let unread = app.as_ref().is_none_or(|app| app.project().is_none());
    if unread && mariadb && runtime == Runtime::Php {
        to_do.push(format!(
            "Sokmo could not read {} to check its version of Laravel. MariaDB needs Laravel 11 or newer.",
            site.repository
        ));
    }
    if database_kind == Some(DatabaseKindChoice::Sqlite) {
        to_do.push("Sokmo does not back up SQLite yet. Make copies of the data in another way.".into());
    }
    if let Some(program) = database_kind.and_then(|kind| DatabaseKind::from_key(kind_key(kind))) {
        to_do.extend(installs_first(caller, &server, database_server_id, program).await?);
    }
    Ok(Whole {
        to_do,
        branch: match (&site.branch, &app) {
            (Some(branch), _) => branch.clone(),
            (None, Some(app)) => app.branch.clone(),
            (None, None) => return Err(PanelError::InvalidInput("Give the branch.".into())),
        },
        health_path: site
            .health_path
            .clone()
            .or_else(|| app.as_ref().map(|app| app.health_path().to_owned())),
        server,
        name,
        runtime,
        php_version,
        binary_name,
        builds_on,
        database_server_id,
        // One that is given beside "none" is refused like in the form.
        database_kind: database_kind.or(site.database_kind),
    })
}

pub(super) async fn listed_servers(caller: &Caller) -> Result<Vec<Server>> {
    let team = team(caller);
    let mut query = Server::query().filter(Server::team_id.eq(team));
    if let Some(sites) = allowed_sites(caller) {
        let hosts = Site::query()
            .filter(Site::team_id.eq(team) & Site::id.is_in(sites))
            .get()
            .await
            .map_err(internal)?;
        query = query.filter(Server::id.is_in(hosts.iter().map(|site| site.server_id).collect::<Vec<_>>()));
    }
    query
        .with(Server::project)
        .order_by(Server::name)
        .get()
        .await
        .map_err(internal)
}

const CLOSED: &str =
    "New sites are turned off on this server. Turn them on in this server’s settings or add another server.";

/// The setting comes first: waiting for the server to answer would not help.
pub(super) fn refusal(server: &Server) -> Option<String> {
    let closed = server.new_site_refusal().map(|_| CLOSED.to_owned());
    closed.or_else(|| server.unreachable_refusal())
}

/// The only server that can take the site. With several, a person has to say which.
async fn pick_server(caller: &Caller, runtime: Option<Runtime>, questions: &mut Vec<String>) -> Result<Option<Server>> {
    let servers = Server::query()
        .filter(Server::team_id.eq(team(caller)) & Server::with_status(ServerStatus::Ready))
        .order_by(Server::name)
        .get()
        .await
        .map_err(internal)?;
    let mut fit: Vec<Server> = servers
        .into_iter()
        .filter(|server| server.role.can_create_site())
        .collect();
    if fit.is_empty() {
        return Err(PanelError::Conflict(
            "No server is ready for a site. Add one with create_connect_command, or wait for its setup.".into(),
        ));
    }
    fit.retain(|server| server.new_site_refusal().is_none());
    if fit.is_empty() {
        return Err(PanelError::Conflict(CLOSED.into()));
    }
    if runtime == Some(Runtime::Php) {
        let refusal = fit.iter().find_map(cannot_host);
        fit.retain(|server| cannot_host(server).is_none());
        if let (true, Some(refusal)) = (fit.is_empty(), refusal) {
            return Err(PanelError::Conflict(refusal));
        }
    }
    if fit.len() == 1 {
        return Ok(fit.pop());
    }
    if fit.iter().all(|server| server.unreachable_since().is_some()) {
        return Err(PanelError::Conflict(
            "None of the servers for this site answers now. Try again when one does.".into(),
        ));
    }
    questions.push(format!(
        "On which server? {}. Pass the answer as server_id.",
        numbered(&fit)
    ));
    Ok(None)
}

fn server_choice(server: &Server) -> String {
    let name = format!("{} (id {})", server.name, server.id);
    if server.unreachable_since().is_some() {
        format!("{name} {}", Server::NO_ANSWER)
    } else {
        name
    }
}

/// What happens first when the server of the database does not have the program yet. Setup brings PostgreSQL.
async fn installs_first(
    caller: &Caller,
    server: &Server,
    host: Option<i64>,
    program: DatabaseKind,
) -> Result<Option<String>> {
    if program == DatabaseKind::Postgresql {
        return Ok(None);
    }
    let host = match host {
        Some(id) => Some(team_server(caller, id).await?),
        None => None,
    };
    let keeper = host.as_ref().unwrap_or(server);
    let programs = keeper.programs().await.map_err(internal)?;
    if programs.iter().any(|one| one.state == ProgramState::Unknown) {
        return Ok(Some(ProgramState::UPDATE.to_owned()));
    }
    let there = programs
        .iter()
        .any(|one| one.kind == program && one.state == ProgramState::Ready);
    Ok((!there).then(|| {
        format!(
            "Sokmo installs {} on {} first. site_status has setup until the site is ready for a deploy.",
            program.name(),
            keeper.name
        )
    }))
}

/// An app server keeps its data on another server of its project.
async fn pick_database(
    caller: &Caller,
    site: &sokmo_mcp::NewSite,
    server: &Server,
    questions: &mut Vec<String>,
) -> Result<Option<i64>> {
    let file = site.database_kind == Some(DatabaseKindChoice::Sqlite);
    let wanted = !file && matches!(site.database, None | Some(DatabaseChoice::Server));
    if site.database_server_id.is_some() || !wanted || server.role != ServerRole::App {
        return Ok(site.database_server_id);
    }
    let hosts = Server::in_project(team(caller), Some(server.project_id))
        .filter(Server::with_status(ServerStatus::Ready) & Server::role.eq(ServerRole::Database))
        .order_by(Server::name)
        .get()
        .await
        .map_err(internal)?;
    if hosts.len() > 1 {
        questions.push(format!(
            "On which database server? {}. Pass the answer as database_server_id, or database as none.",
            numbered(&hosts)
        ));
        return Ok(None);
    }
    Ok(hosts.first().map(|host| signed(host.id)))
}

fn numbered(servers: &[Server]) -> String {
    let names = servers.iter().take(NAMED);
    let names: Vec<String> = names.map(server_choice).collect();
    let more = servers.len().saturating_sub(NAMED);
    let more = if more > 0 {
        format!(" and {more} more in list_servers")
    } else {
        String::new()
    };
    format!("{}{more}", names.join(", "))
}

/// The last part of a repository or folder as a name that is free in the team and on the server.
async fn free_name(caller: &Caller, server: &Server, path: &str) -> Result<String> {
    let rows = Site::query()
        .filter(Site::team_id.eq(team(caller)) | Site::server_id.eq(server.id))
        .get()
        .await
        .map_err(internal)?;
    let own = id(caller.team_id);
    let left = SiteMove::left_on(server.id).await.map_err(internal)?;
    let taken: HashSet<String> = rows
        .into_iter()
        .flat_map(|site| {
            let slug = (site.server_id == server.id).then_some(site.slug);
            slug.into_iter().chain((site.team_id == own).then_some(site.name))
        })
        // The agent keeps the folders that a move left there.
        .chain(left.into_iter().map(|copy| copy.slug))
        .collect();
    let last = path.rsplit('/').next().unwrap_or_default();
    Ok(site_name::suggest(last, &taken))
}
