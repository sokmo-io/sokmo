use crate::actions::connect::{self, Report};
use crate::models::{
    AccessToken, ConnectToken, PostgresVersion, Provider, Server, ServerPolicy, ServerRole, ServerStatus, User,
    WebServer,
};
use crate::services::public_http::is_own_public;
use crate::services::remote::Remote;
use crate::services::{commands, ssh_keys};
use laravel::container::Inject;
use laravel::prelude::*;
use laravel::validation::invalid;
use std::net::IpAddr;

#[laravel::input]
#[validate(authorize(ServerPolicy::create))]
pub struct Draft {
    project_id: Option<laravel::str::Uuid>,
    #[validate(max_length(64), regex(r"\A[a-z0-9][a-z0-9-]*\z").message("Use lowercase letters, digits and dashes."))]
    name: Option<String>,
    provider: Option<String>,
    #[validate(not_one_of([ServerRole::Unknown]))]
    #[serde(default)]
    role: ServerRole,
    #[validate(not_one_of([WebServer::Unknown]))]
    #[serde(default = "WebServer::suggested")]
    web_server: WebServer,
    #[validate(PostgresVersion)]
    postgres_version: Option<i16>,
}

pub async fn store(Authenticated(user): Authenticated<User>, Valid(input): Valid<Draft>) -> laravel::Result<Response> {
    if connect::origin().is_err() {
        invalid!(panel => "Give this panel an HTTPS address first.");
    }
    let command = Box::pin(connect::draft(
        &user,
        input.name.as_deref(),
        input.postgres_version,
        input.provider.map(Provider::choice).transpose()?,
        input.role,
        input.web_server,
        input.project_id,
    ))
    .await?;
    Ok(Json(command).with_header("cache-control", "no-store"))
}

pub async fn update(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Response> {
    user.authorize(ServerPolicy::provision, &server).await?;
    Ok(Json(connect::renew(&user, &server).await?).with_header("cache-control", "no-store"))
}

fn valid_secret(secret: &str) -> bool {
    secret.len() == 48 && secret.bytes().all(|b| b.is_ascii_alphanumeric())
}

// Lock the server first, in the same order as a renewal, edit or manual start.
async fn lookup(secret: &str, lock: bool) -> laravel::Result<Option<(ConnectToken, Server, User)>> {
    let hash = AccessToken::hash(secret);
    let Some(mut token) = ConnectToken::first_where(ConnectToken::token_hash.eq(&hash)).await? else {
        return Ok(None);
    };
    let query = Server::query().filter(Server::id.eq(token.server_id));
    let Some(server) = (if lock {
        query.lock_for_update().first().await?
    } else {
        query.first().await?
    }) else {
        return Ok(None);
    };
    if lock {
        let Some(current) = ConnectToken::first_where(ConnectToken::token_hash.eq(&hash)).await? else {
            return Ok(None);
        };
        token = current;
    }
    if token.used_at.is_some()
        || token.expires_at <= laravel::now().timestamp()
        || token.team_id != server.team_id
        || token.server_id != server.id
        || server.known_status() != ServerStatus::Waiting
    {
        return Ok(None);
    }
    let Some(user) = User::find(token.user_id).await? else {
        return Ok(None);
    };
    if !user.can(ServerPolicy::provision, &server).await? {
        return Ok(None);
    }
    Ok(Some((token, server, user)))
}

fn missing() -> Response {
    "Not found".with_status(404).with_header("cache-control", "no-store")
}

/// In place of a command that expired, was used or never was, and the same for all of them. curl and wget pass
/// nothing of an answer with an error on, so `sudo bash` would end well without a word.
const REFUSED: &str = "echo '[fail] The panel did not accept this command. See the state of this server, or get a new \
                       command, in the panel.'\nexit 1\n";

fn script(body: String) -> Response {
    body.with_header("content-type", "text/x-shellscript")
        .with_header("cache-control", "no-store")
        .with_header("x-content-type-options", "nosniff")
}

pub async fn show(Params(secret): Params<String>, request: Request) -> laravel::Result<Response> {
    if !request.is_secure() {
        return Ok(missing());
    }
    if !valid_secret(&secret) {
        return Ok(script(REFUSED.to_owned()));
    }
    let Some((token, server, _)) = lookup(&secret, false).await? else {
        return Ok(script(REFUSED.to_owned()));
    };
    Ok(script(render(
        &connect::origin()?,
        &secret,
        request.ip(),
        &server.public_id.to_string(),
        server.ssh_public_key.as_deref().or_abort(404)?,
        server.web_server,
        ((!token.use_hostname).then_some(server.name.as_str()), server.role),
    )?))
}

fn render(
    panel: &str,
    secret: &str,
    source: IpAddr,
    id: &str,
    key: &str,
    web_server: WebServer,
    (name, role): (Option<&str>, ServerRole),
) -> laravel::Result<String> {
    // The rule of every form that names a server.
    let safe = |name: &&str| name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let name = name.filter(safe).unwrap_or_default();
    let role = match role {
        ServerRole::AppDatabase => "an app and database server",
        ServerRole::App => "an app server",
        ServerRole::Database => "a database server",
        ServerRole::Unknown => return Err(laravel::abort(404)),
    };
    if !valid_secret(secret) || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(laravel::abort(404));
    }
    let key = ssh_keys::known_host_key(&format!("host {key}")).or_abort(404)?;
    Ok(include_str!("../../../ops/connect.sh")
        .replace("# @CONNECT_CHECKS@", commands::connect_checks())
        .replace("@PANEL@", panel)
        .replace("@TOKEN@", secret)
        .replace("@SOURCE@", &source.to_string())
        .replace(
            "@SEEN@",
            &Some(source)
                .filter(|address| is_own_public(*address))
                .map_or_else(String::new, |address| address.to_string()),
        )
        .replace("@SERVER@", id)
        .replace("@NAME@", name)
        .replace("@ROLE@", role)
        .replace("@WEB_SERVER@", web_server.engine()?.as_str())
        .replace("@KEY@", &format!("{key} sokmo@bootstrap")))
}

pub mod confirmations {
    use super::*;

    #[laravel::input]
    #[validate(authorize(ServerPolicy::confirm_report, route))]
    pub struct Confirmation {
        #[validate(required, max_length(32))]
        nonce: String,
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        server: Server,
        remote: Inject<dyn Remote>,
        Valid(input): Valid<Confirmation>,
    ) -> laravel::Result<Redirect> {
        // SSH takes a while, so it is not in the transaction. The same nonce there means the same report.
        let token = ConnectToken::for_server(server.id).await?.or_abort(404)?;
        if server.known_status() == ServerStatus::Waiting
            && token.team_id == server.team_id
            && token
                .confirmation()
                .is_some_and(|confirmation| confirmation["nonce"] == input.nonce)
            && let Some(problem) = connect::wrong_address(&server, &token, &*remote).await?
        {
            invalid!(address => problem);
        }
        laravel::db::transaction(async |_| {
            let current = Server::query()
                .filter(Server::id.eq(server.id) & Server::team_id.eq(user.current_team_id))
                .lock_for_update()
                .first_or_fail()
                .await?;
            let token = ConnectToken::for_server(current.id).await?.or_abort(404)?;
            let report = token.report.as_ref().or_abort(409)?;
            let Some(confirmation) = token.confirmation() else {
                invalid!(address => "This report no longer needs confirmation.");
            };
            if current.known_status() != ServerStatus::Waiting
                || token.team_id != current.team_id
                || confirmation["nonce"] != input.nonce
            {
                invalid!(address => "The report changed. Reload before confirming.");
            }
            let source = serde_json::from_value(confirmation["source"].clone())?;
            let facts = serde_json::from_value(report["facts"].clone())?;
            connect::record(facts, token, current, &user, source, source, true).await?;
            Ok(())
        })
        .await?;
        Ok(redirect!(crate::http::handlers::servers::show, &server))
    }
}

pub mod reports {
    use super::*;
    pub async fn store(
        Params(secret): Params<String>,
        remote: Inject<dyn Remote>,
        request: Request,
    ) -> laravel::Result<Response> {
        if !request.is_secure() || !valid_secret(&secret) || lookup(&secret, false).await?.is_none() {
            return Ok(missing());
        }
        if request.content().is_none_or(|body| body.len() > 32768) {
            return Err(laravel::abort(422));
        }
        if request.header("content-type").and_then(|v| v.split(';').next()) != Some("application/json") {
            return Err(laravel::abort(415));
        }
        let report: Report =
            serde_json::from_slice(request.content().or_abort(422)?).map_err(|_| laravel::abort(422))?;
        let source = request.ip();
        let main = connect::main_address(&report, source, &*remote).await;
        laravel::db::transaction(async |_| {
            let Some((token, server, user)) = lookup(&secret, true).await? else {
                return Ok(missing());
            };
            Ok(
                Json(connect::record(report, token, server, &user, source, main, false).await?)
                    .with_header("cache-control", "no-store"),
            )
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_only_safe_shell_literals() {
        let secret = "a".repeat(48);
        let source = IpAddr::from([203, 0, 113, 9]);
        let key = ssh_keys::generate("$(touch bad)").unwrap();
        let panel = connect::validated_origin("https://panel.test:8443/").unwrap();
        let script = render(
            &panel,
            &secret,
            source,
            "abc-123",
            &key.public_key,
            WebServer::Nginx,
            (Some("web-1"), ServerRole::Database),
        )
        .unwrap();
        assert!(script.contains("web_server='nginx'"));
        assert!(script.contains(&format!("endpoint=\"$panel_url/connect/{secret}\"")));
        assert!(script.contains("server_url='https://panel.test:8443/servers/abc-123'"));
        assert!(script.contains("source_ip='203.0.113.9'"));
        assert!(!script.contains("touch bad") && !script.contains("PRIVATE KEY"));
        assert!(script.contains("server_name='web-1'\nserver_role='a database server'"));
        let odd = render(
            &panel,
            &secret,
            source,
            "abc-123",
            &key.public_key,
            WebServer::Caddy,
            (Some("a'$(id)"), ServerRole::App),
        );
        assert!(odd.unwrap().contains("server_name=''\n"));
        assert!(
            render(
                &panel,
                "';id;",
                source,
                "abc-123",
                &key.public_key,
                WebServer::Caddy,
                (None, ServerRole::App),
            )
            .is_err()
        );
        for url in [
            "http://panel.test",
            "https://panel.test/$(id)",
            "https://user@panel.test",
            "https://panel.test?x=1",
        ] {
            assert!(connect::validated_origin(url).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn provider_detection_reads_only_local_dmi_fields() {
        let script = include_str!("../../../ops/connect.sh")
            .strip_suffix("main\n")
            .unwrap()
            .replace("/sys/class/dmi/id", ".");
        for (field, vendor, expected) in [
            ("sys_vendor", "DigitalOcean", "digitalocean"),
            ("product_name", "Hetzner Cloud", "hetzner"),
            ("sys_vendor", "Amazon EC2", "aws"),
            ("bios_vendor", "Amazon", "aws"),
            ("sys_vendor", "Vultr", "vultr"),
            ("sys_vendor", "Linode", "akamai"),
            ("product_name", "Akamai", "akamai"),
            ("product_name", "Google Compute Engine", "google"),
            ("sys_vendor", "UpCloud", "upcloud"),
            ("sys_vendor", "Alibaba Cloud", "alibaba"),
            ("sys_vendor", "QEMU", "custom"),
            ("", "", "custom"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            if !field.is_empty() {
                std::fs::write(dir.path().join(field), vendor).unwrap();
            }
            let output = std::process::Command::new("sh")
                .current_dir(dir.path())
                .args(["-c", &format!("{script}\ndetect_provider")])
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected, "{vendor}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn rendered_script_checks_droplet_memory_and_apt_mirrors_before_installing_once() {
        use std::{fs, process::Command};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join(".ssh")).unwrap();
        let keys = root.join(".ssh/authorized_keys");
        let owner = ssh_keys::generate(r#"owner's "work" \ laptop"#).unwrap().public_key;
        let restricted = ssh_keys::generate("restricted").unwrap().public_key;
        fs::write(
            &keys,
            format!("{owner}\nrestrict {restricted}\nfrom=\"*\" {restricted}\ncommand=\"true\" {restricted}\n"),
        )
        .unwrap();
        fs::write(root.join("host.pub"), ssh_keys::generate("host").unwrap().public_key).unwrap();
        fs::write(root.join("init"), "systemd\n").unwrap();
        let used = [&owner, &restricted].map(|key| ssh_keys::fingerprint(key).unwrap());
        let from = "from 198.51.100.4 port 56182 ssh2: ED25519";
        fs::write(
            root.join("journal"),
            format!(
                "Accepted publickey for root {from} {0}\nAccepted publickey for ada {from} {1}\n\
                 Accepted publickey for root {from} {0}\nAccepted publickey for root {from} SHA256:short\n\
                 Accepted publickey for root {from}-CERT {1} ID ada (serial 0) CA ED25519 SHA256:{2}\n",
                used[0],
                used[1],
                "a".repeat(43)
            ),
        )
        .unwrap();
        fs::write(root.join("sys_vendor"), "DigitalOcean\n").unwrap();
        let secret = "z".repeat(48);
        let panel = ssh_keys::generate("sokmo@bootstrap").unwrap().public_key;
        let script = render(
            "https://panel.test",
            &secret,
            "203.0.113.9".parse().unwrap(),
            "abc-123",
            &panel,
            WebServer::Caddy,
            (Some("web-1"), ServerRole::AppDatabase),
        )
        .unwrap()
        .replace("/root/.ssh", "./.ssh")
        .replace("/sys/class/dmi/id", ".")
        .replace("/etc/ssh/ssh_host_ed25519_key.pub", "host.pub")
        .replace("/etc/os-release", "./os")
        // The machine that runs this test can have them.
        .replace("/etc/postgresql/", "./postgresql/")
        .replace("/etc/nginx/", "./nginx/")
        .replace("/etc/caddy/", "./caddy/")
        .replace("/etc/apt/sources.list.d/ubuntu.sources", "ubuntu.sources")
        .replace("/etc/apt/sources.list", "sources.list")
        .replace("/proc/1/comm", "init")
        .replace("/proc/meminfo", "mem")
        .replace("/proc/vz", "vz")
        .replace("/.dockerenv", "container")
        .replace("/usr/sbin/sshd", "fake_sshd")
        .replace("systemd-detect-virt", "false")
        // Not every `sh` takes a function with that name.
        .replace("dpkg-query -W", "installed_packages")
        .replace("cloud-init", "no_cloud");
        let commands = r#"
id() { echo 0; }
chown() { :; }
uname() { echo x86_64; }
nproc() { echo 2; }
df() { printf 'filesystem\n/ 10000 1000 9000 10%% /\n'; }
ss() { cat sockets; }
ps() { cat processes; }
installed_packages() { return "${PACKAGES:-1}"; }
hostname() { echo server; }
ip() {
    case "$*" in
        *"route show default") echo 'default via 10.1.0.1 dev eth0' ;;
        *) [ -n "${INSIDE:-}" ] && printf '1: eth0 inet 10.1.0.2/24\n1: eth0 inet6 fd00::2/64\n' ||
            printf '1: eth0 inet 10.1.0.2/24\n1: eth0 inet 203.0.113.8/24\n1: eth0 inet 203.0.113.9/24\n1: eth0 inet6 2001:db8::1/64\n2: eth1 inet 172.32.1.1/24\n2: eth1 inet 172.31.1.2/24\n' ;;
    esac
}
fake_sshd() { printf 'port 2222\nport 22\npermitrootlogin %s\npubkeyauthentication yes\n' "$LOGIN"; }
timeout() { shift; "$@"; }
journalctl() { cat journal; }
curl() {
    case "$*" in
        *--data-binary*)
            cat > report
            cat <&3 > url
            fails || answer
            case "$*" in *http_code*) printf '\nHTTP %s\n' "$(status)" ;; esac
            case "$(status)" in 200) ;; 000) return 28 ;; *) return 22 ;; esac ;;
        *'-K -') cat >/dev/null ;;
        *https://apt.sokmo.io/*) packages ;;
        *)
            for arg do last=$arg; done
            echo "$last" >> requests
            case "$*" in *"--proto =http,https"*) ;; *) return 1 ;; esac
            [ "$last" != "$DOWN" ] ;;
    esac
}
# STATUS is the answer to the first report, or to the second one, after the key is on the server.
fails() { [ "${STATUS:-200}" != 200 ] && [ "$asks" = "${FIRST:-true}" ]; }
status() { if fails; then echo "$STATUS"; else echo 200; fi; }
answer() {
    if [ "$asks" = true ]; then
        cp report question
        printf '%s' "$ANSWER"
    else
        printf '{"connected":%s,"retryable":true}' "$installed"
    fi
}
packages() {
    [ -n "$AGENT" ] || return 1
    printf 'Package: sokmo-agent\nVersion: %s\n\nPackage: sokmo-agent\nVersion: 0.9.0\n\nPackage: other\nVersion: 9.0.0\n' "$AGENT"
}
if [ "$CLIENT" = wget ]; then
    command() { [ "$*" = "-v wget" ]; }
    curl() { exit 1; }
    timeout() { shift; "$@"; }
    wget() {
        for arg do last=$arg; done
        case "$last" in
            https://apt.sokmo.io/*) packages; return ;;
            https://*|http://*) echo "$last" >> requests; return 0 ;;
        esac
        case "$*" in *'--max-redirect=0 -i -'*) ;; *) return 1 ;; esac
        read -r target
        case "$target" in
            "$panel_url/up") ;;
            "$endpoint/report")
                cat "${last#--post-file=}" > report || return 1
                echo "$target" > url
                # Quiet, it prints the headers of an answer only when it is asked to.
                case "$(status) $*" in 000*) ;; *' -S '*) printf '  HTTP/1.1 %s Words\n  Server: x\n' "$(status)" >&2 ;; esac
                fails || answer
                case "$(status)" in 200) ;; 000) return 4 ;; *) return 8 ;; esac ;;
            *) return 1 ;;
        esac
    }
fi
"#;
        for (version, codename, shell, client, login, ram, down, web_server, agent) in [
            ("22.04", "jammy", "sh", "curl", "yes", 961, "", "caddy", ""),
            ("25.10", "questing", "bash", "curl", "yes", 961, "", "caddy", ""),
            ("24.04", "noble", "sh", "curl", "no", 961, "", "caddy", ""),
            (
                "24.04",
                "noble",
                "bash",
                "curl",
                "yes",
                961,
                "https://user:password@backup.test/ubuntu/dists/noble/Release",
                "caddy",
                "",
            ),
            (
                "26.04",
                "resolute",
                "bash",
                "curl",
                "yes",
                961,
                "https://user:password@backup.test/ubuntu/dists/resolute-updates/Release",
                "caddy",
                "",
            ),
            ("24.04", "noble", "sh", "curl", "yes", 899, "", "caddy", ""),
            // Only another web server than Caddy asks for the agent.
            ("24.04", "noble", "bash", "curl", "yes", 961, "", "nginx", "0.14.9"),
            ("26.04", "resolute", "sh", "curl", "yes", 961, "", "nginx", ""),
            ("24.04", "noble", "bash", "wget", "yes", 961, "", "caddy", ""),
            ("26.04", "resolute", "bash", "curl", "yes", 961, "", "caddy", ""),
            (
                "26.04",
                "resolute",
                "sh",
                "wget",
                "prohibit-password",
                900,
                "",
                "caddy",
                "",
            ),
            ("26.04", "resolute", "sh", "curl", "yes", 961, "", "nginx", "0.15.0"),
            ("24.04", "noble", "sh", "wget", "yes", 961, "", "nginx", "1.0.0"),
        ] {
            let os = format!(
                "ID=ubuntu\nVERSION_ID=\"{version}\"\nVERSION_CODENAME={codename}\nPRETTY_NAME=\"Ubuntu {version}\"\n"
            );
            fs::write(root.join("os"), os).unwrap();
            fs::write(
                root.join("ubuntu.sources"),
                format!(
                    "Types: deb
URIs: http://mirrors.digitalocean.com/ubuntu/ https://user:password@backup.test/ubuntu
 https://extra.test/ubuntu
Suites: {codename}
 {codename}-updates

Types: deb
Suites: {codename}-security
URIs: http://security.ubuntu.com/ubuntu/

Types: deb
URIs: https://disabled.test/ubuntu
Suites: {codename}
Enabled: no

# URIs: https://commented.test/ubuntu
"
                ),
            )
            .unwrap();
            fs::write(
                root.join("sources.list"),
                format!(
                    "# deb https://ignored.test/ubuntu {codename} main
deb http://mirrors.digitalocean.com/ubuntu {codename} main
deb [arch=amd64 signed-by=/etc/apt/key] http://legacy.test/ubuntu/ {codename}-security main
"
                ),
            )
            .unwrap();
            fs::write(root.join("mem"), format!("MemTotal: {} kB\n", ram * 1024)).unwrap();
            fs::write(root.join("requests"), "").unwrap();
            fs::write(root.join("sockets"), SOCKETS).unwrap();
            fs::write(root.join("processes"), "systemd\nsshd\nnginx\nnginx\nmysqld\n").unwrap();
            fs::write(root.join("report"), "").unwrap();
            let result = Command::new(shell)
                .current_dir(root)
                .env("CLIENT", client)
                .env("LOGIN", login)
                .env("DOWN", down)
                .env("AGENT", agent)
                .env("ANSWER", r#"{"add_key":true,"retryable":true}"#)
                .args([
                    "-c",
                    &format!(
                        "{commands}\n{}",
                        script.replace("web_server='caddy'", &format!("web_server='{web_server}'"))
                    ),
                ])
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(!output.contains(&secret) && !String::from_utf8_lossy(&result.stderr).contains(&secret));
            assert!(output.starts_with(
                "This command connects this server to Sokmo with the name web-1, as an app and database server.\n"
            ));
            assert!(output.contains("[found] nginx runs here already, on port 443,80.\n[found] mysql runs here already, on port 3306.\n[found] node runs here already, on port 3000."), "{output} {}", String::from_utf8_lossy(&result.stderr));
            let supported = matches!(version, "24.04" | "26.04");
            let agent_ok = web_server == "caddy" || matches!(agent, "0.15.0" | "1.0.0");
            let passed = supported && login != "no" && ram >= 900 && down.is_empty() && agent_ok;
            assert!(output.contains("Ubuntu 24.04 or 26.04"));
            assert_eq!(result.status.success(), passed, "{output} {:?}", result.stderr);
            if ram >= 900 {
                assert!(output.contains(&format!("[ok] {ram} MiB RAM")));
            } else {
                assert!(output.contains("[fail] Needs at least 1 GB of RAM (found 899 MiB)"));
            }
            assert_eq!(
                fs::read_to_string(root.join("requests"))
                    .unwrap()
                    .lines()
                    .collect::<Vec<_>>(),
                [
                    format!("http://mirrors.digitalocean.com/ubuntu/dists/{codename}/Release"),
                    format!("http://mirrors.digitalocean.com/ubuntu/dists/{codename}-updates/Release"),
                    format!("https://user:password@backup.test/ubuntu/dists/{codename}/Release"),
                    format!("https://user:password@backup.test/ubuntu/dists/{codename}-updates/Release"),
                    format!("https://extra.test/ubuntu/dists/{codename}/Release"),
                    format!("https://extra.test/ubuntu/dists/{codename}-updates/Release"),
                    format!("http://security.ubuntu.com/ubuntu/dists/{codename}-security/Release"),
                    format!("http://legacy.test/ubuntu/dists/{codename}-security/Release"),
                ]
            );
            if !down.is_empty() {
                assert!(output.contains("[fail] Cannot reach apt mirror https://backup.test/ubuntu"));
                assert!(output.contains("rerun this command"));
            }
            let report: Report = serde_json::from_slice(&fs::read(root.join("report")).unwrap()).unwrap();
            report.validate().unwrap();
            assert_eq!(report.checks(&serde_json::json!({}))[0].0, "Ubuntu 24.04 or 26.04");
            if !supported {
                let reason = format!("Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs Ubuntu {version}.");
                assert!(String::from_utf8_lossy(&result.stderr).contains(&reason));
                assert_eq!(
                    report.failures(),
                    [format!(
                        "Sokmo supports Ubuntu 24.04 and 26.04 LTS, and this server runs Ubuntu {version}. Use a server \
                         with one of these versions."
                    )]
                );
            }
            if !down.is_empty() {
                assert!(!output.contains("user:password"));
                assert_eq!(
                    report.failures(),
                    ["Cannot reach apt mirror https://backup.test/ubuntu."]
                );
            }
            if !agent_ok {
                assert!(output.contains("[fail] Sokmo agent for this web server. "), "{output}");
                let reason = if agent.is_empty() {
                    "Cannot read apt.sokmo.io, where the Sokmo agent comes from. Check the network and DNS."
                } else {
                    "The web server you picked needs Sokmo agent 0.15.0, which is not released yet. Pick Caddy under Server options, or run the command again later."
                };
                assert_eq!(report.failures(), [reason]);
            }
            assert_eq!(
                output.contains("Sokmo agent for this web server"),
                web_server != "caddy"
            );
            assert_eq!(report.failures().is_empty(), passed);
            let report = serde_json::to_value(&report).unwrap();
            assert_eq!(report["asks"], false);
            assert_eq!(
                report["programs"],
                serde_json::json!([
                    {"name":"nginx","kind":"web","running":true,"ports":[443,80]},
                    {"name":"mysql","kind":"database","running":true,"ports":[3306]},
                    {"name":"node","kind":"other","running":true,"ports":[3000]},
                ])
            );
            assert_eq!(report["provider"], "digitalocean");
            assert_eq!(report["mirrors"], down.is_empty());
            assert_eq!(report["ram_mb"], ram);
            assert_eq!(
                report["root_keys"],
                serde_json::json!([ssh_keys::fingerprint(&owner).unwrap()])
            );
            assert_eq!(report["root_public_keys"], serde_json::json!([owner]));
            assert_eq!(report["signed_in_keys"], serde_json::json!(used));
            assert_eq!(report["ports"], serde_json::json!([2222, 22]));
            assert_eq!(report["ipv4"], "203.0.113.9");
            assert_eq!(report["private_ipv4"], "172.31.1.2");
            assert!(report["ipv6"].is_string());
            assert!(
                fs::read_to_string(root.join("url"))
                    .unwrap()
                    .contains(&format!("/connect/{secret}/report"))
            );
            let contents = fs::read_to_string(&keys).unwrap();
            assert_eq!(contents.matches(&panel).count(), usize::from(passed));
            assert!(contents.starts_with(&owner));
        }

        // The panel says no before the key is on the server.
        let run = |answer: &str| {
            fs::write(root.join("mem"), "MemTotal: 2000000 kB\n").unwrap();
            fs::write(&keys, format!("{owner}\n")).unwrap();
            Command::new("sh")
                .current_dir(root)
                .envs([("LOGIN", "yes"), ("DOWN", ""), ("CLIENT", "curl"), ("ANSWER", answer)])
                .args(["-c", &format!("{commands}\n{script}")])
                .output()
                .unwrap()
        };
        let sentence = "This machine is in Sokmo already, as web-1. Run the command on another server.";
        let refused = run(&format!(
            r#"{{"connected":false,"message":"{sentence}","proceed":false,"retryable":true}}"#
        ));
        let output = String::from_utf8_lossy(&refused.stdout);
        assert!(!refused.status.success());
        assert!(output.contains(&format!("[fail] {sentence}\n")), "{output}");
        assert_eq!(fs::read_to_string(&keys).unwrap(), format!("{owner}\n"));
        let question: Report = serde_json::from_slice(&fs::read(root.join("question")).unwrap()).unwrap();
        question.validate().unwrap();
        assert!(question.failures().is_empty());

        // Port 5432 for the server itself only, and a question that failed.
        fs::write(
            root.join("sockets"),
            format!("{SOCKETS}LISTEN 0 1 127.0.0.1:5432 *:* users:((\"docker-proxy\",pid=8,fd=1))\n"),
        )
        .unwrap();
        let looked = |shell: &str, packages: &str| {
            fs::write(root.join("report"), "").unwrap();
            fs::write(root.join("question"), "").unwrap();
            fs::write(&keys, format!("{owner}\n")).unwrap();
            let result = Command::new(shell)
                .current_dir(root)
                .envs([
                    ("LOGIN", "yes"),
                    ("DOWN", ""),
                    ("CLIENT", "curl"),
                    ("PACKAGES", packages),
                ])
                .env("ANSWER", r#"{"add_key":true,"retryable":true}"#)
                .args(["-c", &format!("{commands}\n{script}")])
                .output()
                .unwrap();
            let report: Report = serde_json::from_slice(&fs::read(root.join("report")).unwrap()).unwrap();
            report.validate().unwrap();
            (String::from_utf8_lossy(&result.stdout).into_owned(), report)
        };
        for shell in ["sh", "bash"] {
            let (output, report) = looked(shell, "1");
            assert!(
                output.contains("[found] docker-proxy runs here already, on port 5432 for this server only.\n"),
                "{output}"
            );
            assert!(report.failures().is_empty());
            assert_eq!(
                serde_json::to_value(&report).unwrap()["programs"][2],
                serde_json::json!({"name":"docker-proxy","kind":"other","running":true,"ports":[],"local_ports":[5432]})
            );
            let (output, report) = looked(shell, "2");
            assert!(
                output.contains(
                    "[fail] Programs on this server. Sokmo could not read the list of installed packages. See why \
                     with: dpkg --audit\n"
                ),
                "{output}"
            );
            assert_eq!(
                report.failures(),
                ["Sokmo could not see which programs run on this server. The command says how to find out why."]
            );
            assert_eq!(fs::read_to_string(&keys).unwrap(), format!("{owner}\n"));
        }

        // The public address is translated outside the server, and the panel saw it.
        let inside = |source: &str, seen: &str| {
            fs::write(root.join("mem"), "MemTotal: 2000000 kB\n").unwrap();
            fs::write(&keys, format!("{owner}\n")).unwrap();
            fs::write(root.join("report"), "").unwrap();
            let script = script
                .replace("source_ip='203.0.113.9'", &format!("source_ip='{source}'"))
                .replace("seen_ip='203.0.113.9'", &format!("seen_ip='{seen}'"));
            let result = Command::new("sh")
                .current_dir(root)
                .envs([
                    ("LOGIN", "yes"),
                    ("DOWN", ""),
                    ("CLIENT", "curl"),
                    ("INSIDE", "yes"),
                    ("ANSWER", r#"{"add_key":true,"retryable":true}"#),
                ])
                .args(["-c", &format!("{commands}\n{script}")])
                .output()
                .unwrap();
            let report: serde_json::Value = serde_json::from_slice(&fs::read(root.join("report")).unwrap()).unwrap();
            assert_eq!(
                (&report["ipv4"], &report["ipv6"]),
                (&serde_json::Value::Null, &serde_json::Value::Null)
            );
            assert_eq!(report["addresses"], serde_json::json!(["10.1.0.2", "fd00::2"]));
            let facts: Report = serde_json::from_value(report).unwrap();
            facts.validate().unwrap();
            (
                result.status.success(),
                String::from_utf8_lossy(&result.stdout).into_owned(),
            )
        };
        let (passed, output) = inside("198.51.100.7", "198.51.100.7");
        assert!(passed, "{output}");
        assert!(
            output.contains(
                "[ok] Public IP: Sokmo sees this server at 198.51.100.7. The server itself has only 10.1.0.2, fd00::2\n"
            ),
            "{output}"
        );
        let (passed, output) = inside("10.1.0.7", "");
        assert!(!passed);
        assert!(
            output.contains(
                "[fail] Public IP. Found only 10.1.0.2, fd00::2. Assign a public IP, or enter the server details by hand \
                 in the panel: https://panel.test/servers/abc-123\n"
            ),
            "{output}"
        );
        assert_eq!(fs::read_to_string(&keys).unwrap(), format!("{owner}\n"));

        // Only the panel's own refusal says that the command is of no use any more. A gateway can lose the answer
        // to a report that arrived.
        for (client, first, status) in [
            ("curl", "true", "404"),
            ("curl", "false", "422"),
            ("curl", "true", "429"),
            ("curl", "true", "502"),
            ("curl", "false", "502"),
            ("curl", "false", "000"),
            ("wget", "true", "404"),
            ("wget", "false", "502"),
            ("wget", "true", "000"),
        ] {
            let refused = matches!(status, "404" | "422");
            let reason = if refused {
                "The panel did not accept the report."
            } else {
                "The panel did not confirm that it got the report."
            };
            fs::write(&keys, format!("{owner}\n")).unwrap();
            let stopped = Command::new("sh")
                .current_dir(root)
                .envs([("LOGIN", "yes"), ("DOWN", ""), ("CLIENT", client)])
                .env("ANSWER", r#"{"add_key":true,"retryable":true}"#)
                .envs([("FIRST", first), ("STATUS", status)])
                .args(["-c", &format!("{commands}\n{script}")])
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&stopped.stdout);
            assert!(!stopped.status.success());
            assert!(
                output.contains(&format!("[fail] {reason}")),
                "{client} {first} {status}: {output}"
            );
            assert_eq!(output.contains("get a new command"), refused, "{output}");
            assert!(!output.contains(&secret), "{output}");
            let contents = fs::read_to_string(&keys).unwrap();
            assert_eq!(contents.contains(&panel), first == "false", "{client} {status}");
        }
    }

    #[cfg(unix)]
    const SOCKETS: &str = r#"LISTEN 0 4096 127.0.0.53%lo:53 0.0.0.0:* users:(("systemd-resolve",pid=1,fd=1))
LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:(("sshd",pid=2,fd=3))
LISTEN 0 511 0.0.0.0:80 0.0.0.0:* users:(("nginx",pid=3,fd=6),("nginx",pid=4,fd=6))
LISTEN 0 511 [::]:80 [::]:* users:(("nginx",pid=3,fd=7))
LISTEN 0 511 0.0.0.0:443 0.0.0.0:* users:(("nginx",pid=3,fd=8))
LISTEN 0 70 127.0.0.1:33060 0.0.0.0:* users:(("mysqld",pid=5,fd=21))
LISTEN 0 151 *:3306 *:* users:(("mysqld",pid=5,fd=23))
LISTEN 0 244 [::1]:5432 [::]:* users:(("postgres",pid=6,fd=5))
LISTEN 0 511 *:3000 *:* users:(("node",pid=7,fd=18))
"#;
}
