use crate::actions::connect::{self, Report};
use crate::models::{AccessToken, ConnectToken, POSTGRES_DEFAULT, Provider, Server, ServerPolicy, ServerStatus, User};
use crate::services::ssh_keys;
use laravel::prelude::*;
use laravel::validation::invalid;
use std::net::IpAddr;

#[laravel::input]
#[validate(authorize(ServerPolicy::create))]
pub struct Draft {
    #[validate(max_length(64), regex(r"\A[a-z0-9][a-z0-9-]*\z").message("Use lowercase letters, digits and dashes."))]
    name: Option<String>,
    provider: Option<Provider>,
    #[validate(between(17, 19))]
    postgres_version: Option<i16>,
}

pub async fn store(Authenticated(user): Authenticated<User>, Valid(input): Valid<Draft>) -> laravel::Result<Response> {
    if connect::origin().is_err() {
        invalid!(name => "Set APP_URL to the panel’s HTTPS domain first.");
    }
    let command = connect::draft(
        &user,
        input.name.as_deref(),
        input.postgres_version.unwrap_or(POSTGRES_DEFAULT),
        input.provider,
    )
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
        || server.status != ServerStatus::Waiting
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

pub async fn show(Params(secret): Params<String>, request: Request) -> laravel::Result<Response> {
    if !request.is_secure() || !valid_secret(&secret) {
        return Ok(missing());
    }
    let Some((_, server, _)) = lookup(&secret, false).await? else {
        return Ok(missing());
    };
    let script = render(
        &connect::origin()?,
        &secret,
        request.ip(),
        &server.public_id.to_string(),
        server.ssh_public_key.as_deref().or_abort(404)?,
    )?;
    Ok(script
        .with_header("content-type", "text/x-shellscript")
        .with_header("cache-control", "no-store")
        .with_header("x-content-type-options", "nosniff"))
}

fn render(panel: &str, secret: &str, source: IpAddr, id: &str, key: &str) -> laravel::Result<String> {
    if !valid_secret(secret) || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(laravel::abort(404));
    }
    let key = ssh_keys::known_host_key(&format!("host {key}")).or_abort(404)?;
    let (_, mirrors) = include_str!("../../../ops/provision/01-connect.sh")
        .split_once("# BEGIN APT MIRRORS\n")
        .expect("missing apt mirror check");
    let (mirrors, _) = mirrors
        .split_once("# END APT MIRRORS")
        .expect("unterminated apt mirror check");
    Ok(include_str!("../../../ops/connect.sh")
        .replace("# @APT_MIRRORS@", mirrors)
        .replace("@PANEL@", panel)
        .replace("@TOKEN@", secret)
        .replace("@SOURCE@", &source.to_string())
        .replace("@SERVER@", id)
        .replace("@KEY@", &format!("{key} sokmo@bootstrap")))
}

pub mod reports {
    use super::*;
    pub async fn store(Params(secret): Params<String>, request: Request) -> laravel::Result<Response> {
        if !request.is_secure() || !valid_secret(&secret) {
            return Ok(missing());
        }
        laravel::db::transaction(async |_| {
            let Some((token, server, user)) = lookup(&secret, true).await? else {
                return Ok(missing());
            };
            if request.content().is_none_or(|body| body.len() > 32768) {
                return Err(laravel::abort(422));
            }
            if request.header("content-type").and_then(|v| v.split(';').next()) != Some("application/json") {
                return Err(laravel::abort(415));
            }
            let report: Report =
                serde_json::from_slice(request.content().or_abort(422)?).map_err(|_| laravel::abort(422))?;
            Ok(Json(connect::record(report, token, server, &user, request.ip()).await?)
                .with_header("cache-control", "no-store"))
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
        let script = render(&panel, &secret, source, "abc-123", &key.public_key).unwrap();
        assert!(script.contains(&format!("endpoint=\"$panel_url/connect/{secret}\"")));
        assert!(script.contains("server_url='https://panel.test:8443/servers/abc-123'"));
        assert!(script.contains("source_ip='203.0.113.9'"));
        assert!(!script.contains("touch bad") && !script.contains("PRIVATE KEY"));
        assert!(render(&panel, "';id;", source, "abc-123", &key.public_key).is_err());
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
        let owner = ssh_keys::generate("owner").unwrap().public_key;
        fs::write(&keys, &owner).unwrap();
        fs::write(root.join("host.pub"), ssh_keys::generate("host").unwrap().public_key).unwrap();
        fs::write(root.join("os"), "ID=ubuntu\nVERSION_ID=24.04\nVERSION_CODENAME=noble\n").unwrap();
        fs::write(root.join("init"), "systemd\n").unwrap();
        fs::write(root.join("sys_vendor"), "DigitalOcean\n").unwrap();
        fs::write(
            root.join("ubuntu.sources"),
            "Types: deb
URIs: http://mirrors.digitalocean.com/ubuntu/ https://user:password@backup.test/ubuntu
 https://extra.test/ubuntu
Suites: noble noble-updates

Types: deb
URIs: https://disabled.test/ubuntu
Enabled: no

# URIs: https://commented.test/ubuntu
",
        )
        .unwrap();
        fs::write(
            root.join("sources.list"),
            "# deb https://ignored.test/ubuntu noble main
deb http://mirrors.digitalocean.com/ubuntu noble main
deb [arch=amd64 signed-by=/etc/apt/key] http://security.ubuntu.com/ubuntu/ noble-security main
",
        )
        .unwrap();
        let secret = "z".repeat(48);
        let panel = ssh_keys::generate("sokmo@bootstrap").unwrap().public_key;
        let script = render(
            "https://panel.test",
            &secret,
            "203.0.113.9".parse().unwrap(),
            "abc-123",
            &panel,
        )
        .unwrap()
        .replace("/root/.ssh", "./.ssh")
        .replace("/sys/class/dmi/id", ".")
        .replace("/etc/ssh/ssh_host_ed25519_key.pub", "host.pub")
        .replace("/etc/os-release", "./os")
        .replace("/etc/apt/sources.list.d/ubuntu.sources", "ubuntu.sources")
        .replace("/etc/apt/sources.list", "sources.list")
        .replace("/proc/1/comm", "init")
        .replace("/proc/meminfo", "mem")
        .replace("/proc/vz", "vz")
        .replace("/.dockerenv", "container")
        .replace("/usr/sbin/sshd", "fake_sshd")
        .replace("systemd-detect-virt", "false")
        .replace("cloud-init", "no_cloud");
        let commands = r#"
id() { echo 0; }
chown() { :; }
uname() { echo x86_64; }
nproc() { echo 2; }
df() { printf 'filesystem\n/ 10000 1000 9000 10%% /\n'; }
systemctl() { return 1; }
hostname() { echo server; }
ip() { printf '1: eth0 inet 203.0.113.8/24\n1: eth0 inet 203.0.113.9/24\n1: eth0 inet6 2001:db8::1/64\n'; }
fake_sshd() { printf 'port 2222\nport 22\npermitrootlogin %s\npubkeyauthentication yes\n' "$LOGIN"; }
curl() {
    case "$*" in
        *--data-binary*) cat > report; cat <&3 > url; printf '{"connected":%s,"retryable":true}' "$installed" ;;
        *'-K -') cat >/dev/null ;;
        *)
            for arg do last=$arg; done
            echo "$last" >> requests
            case "$*" in *"--proto =http,https"*) ;; *) return 1 ;; esac
            [ "$last" != "$DOWN" ] ;;
    esac
}
if [ "$CLIENT" = wget ]; then
    command() { [ "$*" = "-v wget" ]; }
    curl() { exit 1; }
    timeout() { shift; "$@"; }
    wget() {
        for arg do last=$arg; done
        case "$last" in
            https://*|http://*) echo "$last" >> requests; return 0 ;;
        esac
        case "$*" in *'--max-redirect=0 -i -'*) ;; *) return 1 ;; esac
        read -r target
        case "$target" in
            "$panel_url/up") ;;
            "$endpoint") touch revalidated ;;
            "$endpoint/report")
                [ -f revalidated ] || return 1
                cat "${last#--post-file=}" > report || return 1
                echo "$target" > url
                printf '{"connected":%s,"retryable":true}' "$installed" ;;
            *) return 1 ;;
        esac
    }
fi
"#;
        for (shell, client, login, ram, down) in [
            ("sh", "curl", "no", 961, ""),
            (
                "bash",
                "curl",
                "yes",
                961,
                "https://user:password@backup.test/ubuntu/dists/noble/Release",
            ),
            ("sh", "curl", "yes", 899, ""),
            ("bash", "wget", "yes", 961, ""),
            ("bash", "curl", "yes", 961, ""),
            ("sh", "curl", "yes", 900, ""),
        ] {
            fs::write(root.join("mem"), format!("MemTotal: {} kB\n", ram * 1024)).unwrap();
            fs::write(root.join("requests"), "").unwrap();
            fs::write(root.join("report"), "").unwrap();
            let result = Command::new(shell)
                .current_dir(root)
                .env("CLIENT", client)
                .env("LOGIN", login)
                .env("DOWN", down)
                .args(["-c", &format!("{commands}\n{script}")])
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(!output.contains(&secret) && !String::from_utf8_lossy(&result.stderr).contains(&secret));
            let passed = login == "yes" && ram >= 900 && down.is_empty();
            assert_eq!(result.status.success(), passed, "{output} {:?}", result.stderr);
            if ram >= 900 {
                assert!(output.contains(&format!("[ok] {ram} MB RAM")));
            } else {
                assert!(output.contains("[fail] Needs at least 1 GB of RAM (found 899 MB)"));
            }
            assert_eq!(
                fs::read_to_string(root.join("requests"))
                    .unwrap()
                    .lines()
                    .collect::<Vec<_>>(),
                [
                    "http://mirrors.digitalocean.com/ubuntu/dists/noble/Release",
                    "https://user:password@backup.test/ubuntu/dists/noble/Release",
                    "https://extra.test/ubuntu/dists/noble/Release",
                    "http://security.ubuntu.com/ubuntu/dists/noble/Release",
                ]
            );
            if !down.is_empty() {
                assert!(output.contains("[fail] Cannot reach apt mirror https://backup.test/ubuntu"));
                assert!(output.contains("rerun this command"));
            }
            let report: Report = serde_json::from_slice(&fs::read(root.join("report")).unwrap()).unwrap();
            report.validate().unwrap();
            if !down.is_empty() {
                assert!(!output.contains("user:password"));
                assert_eq!(
                    report.failures(),
                    ["Cannot reach apt mirror https://backup.test/ubuntu."]
                );
            }
            assert_eq!(report.failures().is_empty(), passed);
            let report = serde_json::to_value(&report).unwrap();
            assert_eq!(report["provider"], "digitalocean");
            assert_eq!(report["mirrors"], down.is_empty());
            assert_eq!(report["ram_mb"], ram);
            assert_eq!(
                report["root_keys"],
                serde_json::json!([ssh_keys::fingerprint(&owner).unwrap()])
            );
            assert_eq!(report["ports"], serde_json::json!([2222, 22]));
            assert_eq!(report["ipv4"], "203.0.113.9");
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
    }
}
