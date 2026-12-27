//! A team with a site, its server, a bucket and the backup key, and what the agent does.

use std::io::{Read, Write};

use app::actions::backups;
use app::models::{
    AuditLog, Backup, BackupStatus, ProgramState, Server, ServerDatabase, SetupStatus, Site, SiteDatabase,
    StorageConnection, Team, User,
};
use app::services::public_http::Resolver;
use laravel::model::{create, update};
use laravel::queue::{self, QueueFake};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sokmo_engine::job::{JobRequest, JobWork, Upload};
use sokmo_engine::{FakeResponse, FakeRunner};

use super::FakeRemote;
use super::s3::{ACCESS_KEY, FakeS3, SECRET_KEY, send};

pub const MIB: usize = 1024 * 1024;

pub struct World {
    pub app: Application,
    pub s3: FakeS3,
    pub queue: QueueFake,
    pub owner: User,
    pub team: Team,
    pub site: Site,
    pub connection: StorageConnection,
}

impl World {
    pub async fn new(app: Application) -> laravel::Result<Self> {
        let queue = queue::fake();
        let s3 = FakeS3::start();
        let (owner, team) = super::owner().await?;
        let site = site(&team).await?;
        let connection = super::s3::connection(&team, &s3.endpoint).await?;
        Ok(Self {
            app,
            s3,
            queue,
            owner,
            team,
            site,
            connection,
        })
    }

    /// A world where the owner has the key.
    pub async fn ready(app: Application) -> laravel::Result<Self> {
        let world = Self::new(app).await?;
        world.save_key().await?;
        Ok(world)
    }

    pub async fn save_key(&self) -> laravel::Result<String> {
        let response = self
            .app
            .post("/backups/key")
            .acting_as(&self.owner)
            .with_session(confirmed())
            .json(json!({}))
            .await;
        response.assert_ok().assert_header("cache-control", "no-store");
        let body = response.json();
        assert_eq!(body["name"], "sokmo-backup-key.txt");
        self.has("/backups/key", &body["receipt"]).await.assert_ok();
        Ok(body["content"].as_str().unwrap().to_owned())
    }

    /// The browser says that it has a whole file.
    pub async fn has(&self, path: &str, receipt: &serde_json::Value) -> TestResponse {
        self.app
            .put(path)
            .acting_as(&self.owner)
            .json(json!({ "receipt": receipt }))
            .await
    }

    pub async fn request(&self) -> laravel::Result<Backup> {
        self.app
            .post(format!("/sites/{}/backups", self.site.public_id))
            .acting_as(&self.owner)
            .json(json!({ "storage": self.connection.public_id }))
            .await
            .assert_redirect();
        self.app.travel(1.minute());
        self.latest().await
    }

    pub async fn latest(&self) -> laravel::Result<Backup> {
        Backup::query()
            .filter(Backup::team_id.eq(self.team.id))
            .order_by(Backup::id.desc())
            .first_or_fail()
            .await
    }

    /// Lets the panel start the backup on a server that takes every job.
    pub async fn start(&self, backup: &Backup) -> laravel::Result<(FakeRunner, bool)> {
        let runner = server("0.12.0");
        runner.on_key("job.start", job(backup, "running", 0, "null"));
        let started = self.start_on(&runner, backup).await?;
        Ok((runner, started))
    }

    pub async fn start_on(&self, runner: &FakeRunner, backup: &Backup) -> laravel::Result<bool> {
        let remote = remote(runner);
        backups::start(&remote, &Resolver::default(), backup.id).await
    }

    pub async fn follow(&self, backup: &Backup, answer: FakeResponse) -> laravel::Result<(Backup, bool)> {
        let runner = FakeRunner::new();
        runner.on_key("job.status", answer);
        let running = backups::follow(&remote(&runner), &Resolver::default(), backup.id).await?;
        Ok((Backup::find_or_fail(backup.id).await?, running))
    }

    /// A backup whose server has sent every part.
    pub async fn sent(&self) -> laravel::Result<(Backup, Vec<u8>)> {
        let backup = self.request().await?;
        let (runner, _) = self.start(&backup).await?;
        let file = work(&upload(&runner), &dump());
        Ok((Backup::find_or_fail(backup.id).await?, file))
    }

    pub async fn finished(&self) -> laravel::Result<(Backup, Vec<u8>)> {
        let (backup, file) = self.sent().await?;
        let (backup, _) = self
            .follow(&backup, job(&backup, "succeeded", file.len(), "null"))
            .await?;
        assert_eq!(backup.status, BackupStatus::Succeeded, "{:?}", backup.error);
        Ok((backup, file))
    }
}

/// The panel's database does not answer the next read of a row in `table` that has a job. Only that one.
pub async fn next_read_fails(table: &str) -> laravel::Result<()> {
    let sql = [
        "CREATE SEQUENCE reads_with_a_job".to_owned(),
        "CREATE FUNCTION panel_answers() RETURNS boolean LANGUAGE plpgsql AS $$ BEGIN
            IF nextval('reads_with_a_job') = 1 THEN RAISE EXCEPTION 'the database is away'; END IF;
            RETURN true;
         END $$"
            .to_owned(),
        format!("ALTER TABLE {table} RENAME TO {table}_behind"),
        format!("CREATE VIEW {table} AS SELECT * FROM {table}_behind WHERE job_id IS NULL OR panel_answers()"),
    ];
    for sql in sql {
        statement(sql).await?;
    }
    Ok(())
}

/// Ends [`next_read_fails`], and returns whether a read did fail.
pub async fn reads_work_again(table: &str) -> laravel::Result<bool> {
    let failed = laravel::db::query!("SELECT is_called FROM reads_with_a_job")
        .scalar::<bool>()
        .await?
        .unwrap_or_default();
    for sql in [
        format!("DROP VIEW {table}"),
        format!("ALTER TABLE {table}_behind RENAME TO {table}"),
        "DROP FUNCTION panel_answers".to_owned(),
        "DROP SEQUENCE reads_with_a_job".to_owned(),
    ] {
        statement(sql).await?;
    }
    Ok(failed)
}

/// The panel's database refuses every change of the rows in `table` whose `column` is `id`.
pub async fn refuses_changes(table: &str, column: &str, id: u64) -> laravel::Result<()> {
    statement(
        "CREATE FUNCTION refuse_it() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN RAISE EXCEPTION 'this row cannot change'; END $$"
            .to_owned(),
    )
    .await?;
    statement(format!(
        "CREATE TRIGGER refuse_it BEFORE INSERT OR UPDATE ON {table} FOR EACH ROW
         WHEN (NEW.{column} = {id}) EXECUTE FUNCTION refuse_it()"
    ))
    .await
}

async fn statement(sql: String) -> laravel::Result<()> {
    let sql: &'static str = sql.leak();
    laravel::db::default_connection()?.query(sql).statement().await?;
    Ok(())
}

/// The session of someone who just confirmed who they are.
pub fn confirmed() -> serde_json::Value {
    json!({ "security.confirmed_at": laravel::now().timestamp().as_second() })
}

pub async fn site(team: &Team) -> laravel::Result<Site> {
    let mut site = Site::factory().recycle(team).create().await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "the fake never reads it"
    })
    .await?;
    update!(site {
        setup_status: SetupStatus::Ok
    })
    .await?;
    let name = site.database_name();
    create!(SiteDatabase {
        site: &site,
        name: &name,
        username: &name
    })
    .await?;
    Ok(site)
}

/// Moves the site's database into MySQL of this version, before it has backups.
pub async fn in_mysql(world: &World, version: &str) -> laravel::Result<()> {
    in_program(world, "mysql", version).await
}

/// The same for MySQL or MariaDB.
pub async fn in_program(world: &World, kind: &str, version: &str) -> laravel::Result<()> {
    let mut site = Site::find_or_fail(world.site.id).await?;
    update!(site { database_kind: kind }).await?;
    create!(ServerDatabase {
        server_id: site.server_id,
        kind,
        version,
        state: ProgramState::Ready,
        actor: "Acme",
    })
    .await?;
    Ok(())
}

/// The end of a backup of MySQL, as the agent tells it.
pub fn mysql_job(backup: &Backup, bytes: usize, release: &str, unsteady: &str) -> FakeResponse {
    program_job(backup, "mysql", bytes, release, unsteady)
}

/// The same for MySQL or MariaDB.
pub fn program_job(backup: &Backup, kind: &str, bytes: usize, release: &str, unsteady: &str) -> FakeResponse {
    let id = backup.job_id.unwrap();
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"{id}","kind":"back_up","state":"succeeded","step":"uploading","started_at":1,"updated_at":9,"finished_at":9,"bytes":{bytes},"problem":null,"database":"{kind}","release":"{release}","unsteady":{unsteady}}}"#
    ))
}

/// Remote's test double needs a key it can read; the fake never uses it.
pub fn remote(runner: &FakeRunner) -> FakeRemote {
    let mut remote = FakeRemote::new();
    remote.runner = runner.clone();
    remote
}

pub fn server(version: &str) -> FakeRunner {
    let runner = FakeRunner::new();
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured")),
    );
    runner.on_key(
        "site.database.status",
        FakeResponse::ok().stdout(r#"{"version":18,"bytes":2048,"connections":1,"tables":2,"largest":[]}"#),
    );
    runner
}

pub fn job(backup: &Backup, state: &str, bytes: usize, problem: &str) -> FakeResponse {
    let id = backup.job_id.unwrap_or_else(laravel::str::uuid7);
    FakeResponse::ok().stdout(format!(
        r#"{{"answer":"job","id":"{id}","kind":"back_up","state":"{state}","step":"dumping","started_at":1,"updated_at":9,"finished_at":null,"bytes":{bytes},"postgres":18,"problem":{problem}}}"#
    ))
}

/// The number of the job that this server was sent, if it was sent one.
pub fn sent_job(runner: &FakeRunner) -> Option<String> {
    let history = runner.history();
    let start = history.iter().rfind(|command| command.key == "job.start")?;
    let request: JobRequest = serde_json::from_slice(start.stdin.as_deref()?).ok()?;
    Some(request.id)
}

/// Says this about the job with this number, as `JOB` in the answer. A server does not know any other one.
pub fn knows_only(runner: &FakeRunner, job: &str, mut answer: FakeResponse) {
    for line in &mut answer.output {
        line.text = line.text.replace("JOB", job);
    }
    let job = job.to_owned();
    runner.on(
        move |command| command.key == "job.status" && !job.is_empty() && command.script.contains(&job),
        answer,
    );
    runner.on_key("job.status", unknown());
}

pub fn unknown() -> FakeResponse {
    FakeResponse::ok().stdout(r#"{"answer":"unknown"}"#)
}

/// A kind of answer that only a newer agent has.
pub fn from_the_future() -> FakeResponse {
    FakeResponse::ok().stdout(r#"{"answer":"queued","place":2}"#)
}

pub fn sent_request(runner: &FakeRunner) -> JobRequest {
    let history = runner.history();
    let start = history.iter().find(|command| command.key == "job.start").unwrap();
    serde_json::from_slice(start.stdin.as_deref().unwrap()).unwrap()
}

pub fn upload(runner: &FakeRunner) -> Upload {
    match sent_request(runner).work {
        JobWork::BackUp { upload, .. } => upload,
        _ => panic!("not a backup"),
    }
}

/// Three parts, so the list of parts has two pages.
pub fn dump() -> Vec<u8> {
    (0..33 * MIB).map(|n| (n % 251) as u8).collect()
}

/// What the agent does, with nothing but the request: encrypt, cut into parts, send.
pub fn work(upload: &Upload, dump: &[u8]) -> Vec<u8> {
    #[expect(deprecated)]
    let recipient: age::x25519::Recipient = upload.recipient.parse().unwrap();
    let mut file = Vec::new();
    let mut writer = age::Encryptor::with_recipients(std::iter::once(&recipient as _))
        .unwrap()
        .wrap_output(&mut file)
        .unwrap();
    writer.write_all(dump).unwrap();
    writer.finish().unwrap();
    send_parts(upload, &file);
    file
}

pub fn send_parts(upload: &Upload, file: &[u8]) {
    for (part, number) in file.chunks(upload.part_mib as usize * MIB).zip(1..) {
        assert_eq!(send("PUT", &upload.part_url(number).unwrap(), part).0, 200);
    }
}

pub fn open(key: &str, file: &[u8]) -> Vec<u8> {
    let identity = age::IdentityFile::from_buffer(key.as_bytes()).unwrap();
    let identities = identity.into_identities().unwrap();
    let mut data = Vec::new();
    age::Decryptor::new(file)
        .unwrap()
        .decrypt(identities.iter().map(|identity| identity.as_ref() as _))
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    data
}

pub async fn diary() -> laravel::Result<Vec<String>> {
    let entries = AuditLog::query().order_by(AuditLog::id).get().await?;
    let text = json!(entries).to_string();
    for secret in [ACCESS_KEY, SECRET_KEY, "AGE-SECRET-KEY", "X-Amz"] {
        assert!(!text.contains(secret), "a secret reached the Diary");
    }
    Ok(entries
        .into_iter()
        .map(|entry| format!("{} {}", entry.action, entry.result))
        .collect())
}
