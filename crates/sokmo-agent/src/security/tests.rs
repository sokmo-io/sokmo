use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::bail;
use sokmo_engine::agent::SiteSpec;
use tempfile::TempDir;

use super::*;
use crate::host::Owner;

const SECRET: &str = "s3cret-word";
/// Two keys that belong to nobody.
const MARIA: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";
const PANEL: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIB8eHRwbGhkYFxYVFBMSERAPDg0MCwoJCAcGBQQDAgEA";

const PASSWD: &str = "root:x:0:0:root:/root:/bin/bash\n\
    daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n\
    sync:x:4:65534:sync:/bin:/bin/sync\n\
    systemd-resolve:x:991:991:systemd Resolver:/:/usr/sbin/nologin\n\
    _chrony:x:107:109:Chrony daemon,,,:/var/lib/chrony:/usr/sbin/nologin\n\
    nginx:x:109:111:nginx user,,,:/nonexistent:/bin/false\n\
    www-data:x:33:33:www-data:/var/www:/usr/sbin/nologin\n\
    postgres:x:110:112:PostgreSQL administrator,,,:/var/lib/postgresql:/bin/bash\n\
    sokmo:x:1000:1000::/home/sokmo:/bin/bash\n\
    site_1:x:1001:1001:sokmo-owner-1:/home/site_1:/usr/sbin/nologin\n\
    site_2:x:1002:1002:sokmo-owner-2:/home/site_2:/bin/bash\n";
const GROUP: &str = "root:x:0:\nsudo:x:27:\nwww-data:x:33:\npostgres:x:112:\nsokmo:x:1000:\n\
    sokmo-sites:x:1003:site_1,site_2\nsite_1:x:1001:\nsite_2:x:1002:\n";
const SUDOERS: &str = "# This file MUST be edited with the 'visudo' command as root.\n\
    Defaults\tenv_reset\nDefaults\tmail_badpass\n\
    # User privilege specification\nroot\tALL=(ALL:ALL) ALL\n\
    # Members of the admin group may gain root privileges\n%admin ALL=(ALL) ALL\n\
    # Allow members of group sudo to execute any command\n%sudo\tALL=(ALL:ALL) ALL\n\
    @includedir /etc/sudoers.d\n";

/// `sshd -T` of OpenSSH 9.6 for root, without the lists of algorithms and other lines that nobody reads.
const SSHD_24: &str = r#"port 22
addressfamily any
listenaddress [::]:22
listenaddress 0.0.0.0:22
usepam yes
logingracetime 30
maxauthtries 6
maxsessions 10
clientaliveinterval 300
clientalivecountmax 2
permitrootlogin without-password
ignorerhosts yes
ignoreuserknownhosts no
hostbasedauthentication no
hostbasedusesnamefrompacketonly no
pubkeyauthentication yes
passwordauthentication no
kbdinteractiveauthentication no
strictmodes yes
permitemptypasswords no
gatewayports no
allowtcpforwarding yes
allowagentforwarding no
disableforwarding no
allowstreamlocalforwarding yes
banner none
forcecommand none
chrootdirectory none
trustedusercakeys none
revokedkeys none
authorizedprincipalsfile none
authorizedkeyscommand none
authorizedkeyscommanduser none
authorizedprincipalscommand none
authorizedprincipalscommanduser none
authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2
authenticationmethods any
maxstartups 10:30:100
persourcemaxstartups none
persourcenetblocksize 32:128
permittunnel no
permitopen any
permitlisten any
permituserenvironment no
pubkeyauthoptions none
"#;
/// The same of OpenSSH 10.2, which has the limits for each address.
const SSHD_26: &str = r#"port 22
addressfamily any
listenaddress [::]:22
listenaddress 0.0.0.0:22
usepam yes
pamservicename sshd
logingracetime 30
maxauthtries 6
maxsessions 10
clientaliveinterval 300
clientalivecountmax 2
permitrootlogin prohibit-password
ignorerhosts yes
ignoreuserknownhosts no
hostbasedauthentication no
hostbasedusesnamefrompacketonly no
pubkeyauthentication yes
passwordauthentication no
kbdinteractiveauthentication no
strictmodes yes
permitemptypasswords no
gatewayports no
allowtcpforwarding yes
allowagentforwarding no
disableforwarding no
allowstreamlocalforwarding yes
refuseconnection no
banner none
forcecommand none
chrootdirectory none
trustedusercakeys none
revokedkeys none
authorizedprincipalsfile none
authorizedkeyscommand none
authorizedkeyscommanduser none
authorizedprincipalscommand none
authorizedprincipalscommanduser none
sshdsessionpath /usr/lib/openssh/sshd-session
sshdauthpath /usr/lib/openssh/sshd-auth
persourcepenaltyexemptlist none
authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2
authenticationmethods any
maxstartups 10:30:100
persourcemaxstartups none
persourcenetblocksize 32:128
permittunnel no
permitopen any
permitlisten any
permituserenvironment no
pubkeyauthoptions none
persourcepenalties crash:90 authfail:5 noauth:1 grace-exceeded:10 refuseconnection:10 max:600 min:15 max-sources4:65536 max-sources6:65536 overflow:permissive overflow6:permissive
"#;

/// Ubuntu 24.04 with Nginx, PostgreSQL and a site: systemd holds the socket of SSH, and Nginx has a line for every process.
const SS_24: &str = r#"udp UNCONN 0      0         127.0.0.54:53   0.0.0.0:* users:(("systemd-resolve",pid=676,fd=16))               
udp UNCONN 0      0      127.0.0.53%lo:53   0.0.0.0:* users:(("systemd-resolve",pid=676,fd=14))               
tcp LISTEN 0      4096   127.0.0.53%lo:53   0.0.0.0:* users:(("systemd-resolve",pid=676,fd=15))               
tcp LISTEN 0      511          0.0.0.0:443  0.0.0.0:* users:(("nginx",pid=26051,fd=7),("nginx",pid=9921,fd=7))
tcp LISTEN 0      511          0.0.0.0:80   0.0.0.0:* users:(("nginx",pid=26051,fd=5),("nginx",pid=9921,fd=5))
tcp LISTEN 0      200        127.0.0.1:5432 0.0.0.0:* users:(("postgres",pid=25533,fd=8))                     
tcp LISTEN 0      128        127.0.0.1:8001 0.0.0.0:* users:(("shop",pid=14297,fd=9))                         
tcp LISTEN 0      4096         0.0.0.0:22   0.0.0.0:* users:(("sshd",pid=1842,fd=3),("systemd",pid=1,fd=207)) 
tcp LISTEN 0      4096      127.0.0.54:53   0.0.0.0:* users:(("systemd-resolve",pid=676,fd=17))               
tcp LISTEN 0      200            [::1]:5432    [::]:* users:(("postgres",pid=25533,fd=7))                     
tcp LISTEN 0      511             [::]:443     [::]:* users:(("nginx",pid=26051,fd=8),("nginx",pid=9921,fd=8))
tcp LISTEN 0      511             [::]:80      [::]:* users:(("nginx",pid=26051,fd=6),("nginx",pid=9921,fd=6))
tcp LISTEN 0      4096            [::]:22      [::]:* users:(("sshd",pid=1842,fd=4),("systemd",pid=1,fd=208)) 
"#;
/// Ubuntu 26.04 with Nginx, where chrony keeps the time.
const SS_26: &str = r#"udp UNCONN 0      0          127.0.0.1:323 0.0.0.0:* users:(("chronyd",pid=1280,fd=4))                        
udp UNCONN 0      0         127.0.0.54:53  0.0.0.0:* users:(("systemd-resolve",pid=619,fd=18))                
udp UNCONN 0      0      127.0.0.53%lo:53  0.0.0.0:* users:(("systemd-resolve",pid=619,fd=16))                
udp UNCONN 0      0              [::1]:323    [::]:* users:(("chronyd",pid=1280,fd=5))                        
tcp LISTEN 0      511          0.0.0.0:80  0.0.0.0:* users:(("nginx",pid=661101,fd=5),("nginx",pid=8101,fd=5))
tcp LISTEN 0      4096      127.0.0.54:53  0.0.0.0:* users:(("systemd-resolve",pid=619,fd=19))                
tcp LISTEN 0      4096         0.0.0.0:22  0.0.0.0:* users:(("sshd",pid=1252,fd=3),("systemd",pid=1,fd=351))  
tcp LISTEN 0      511          0.0.0.0:443 0.0.0.0:* users:(("nginx",pid=661101,fd=7),("nginx",pid=8101,fd=7))
tcp LISTEN 0      4096   127.0.0.53%lo:53  0.0.0.0:* users:(("systemd-resolve",pid=619,fd=17))                
tcp LISTEN 0      511             [::]:80     [::]:* users:(("nginx",pid=661101,fd=6),("nginx",pid=8101,fd=6))
tcp LISTEN 0      4096            [::]:22     [::]:* users:(("sshd",pid=1252,fd=4),("systemd",pid=1,fd=352))  
tcp LISTEN 0      511             [::]:443    [::]:* users:(("nginx",pid=661101,fd=8),("nginx",pid=8101,fd=8))
"#;

const UFW: &str = r#"Status: active
Logging: on (low)
Default: deny (incoming), allow (outgoing), disabled (routed)
New profiles: skip

To                         Action      From
--                         ------      ----
22/tcp                     ALLOW IN    Anywhere                   # SSH (Sokmo)
80/tcp                     ALLOW IN    Anywhere                   # HTTP (Sokmo)
443/tcp                    ALLOW IN    Anywhere                   # HTTPS (Sokmo)
443/udp                    ALLOW IN    Anywhere                   # HTTP/3 (Sokmo)
22/tcp (v6)                ALLOW IN    Anywhere (v6)              # SSH (Sokmo)
80/tcp (v6)                ALLOW IN    Anywhere (v6)              # HTTP (Sokmo)
443/tcp (v6)               ALLOW IN    Anywhere (v6)              # HTTPS (Sokmo)
443/udp (v6)               ALLOW IN    Anywhere (v6)              # HTTP/3 (Sokmo)

"#;

/// Ubuntu 24.04.
const JAIL: &str = r#"Status for the jail: sshd
|- Filter
|  |- Currently failed:	0
|  |- Total failed:	6
|  `- Journal matches:	_SYSTEMD_UNIT=sshd.service + _COMM=sshd
`- Actions
   |- Currently banned:	1
   |- Total banned:	1
   `- Banned IP list:	198.51.100.8
"#;

/// Ubuntu 26.04, where nobody is banned.
const JAIL_26: &str = r#"Status for the jail: sshd
|- Filter
|  |- Currently failed:	1
|  |- Total failed:	1
|  `- Journal matches:	_SYSTEMD_UNIT=ssh.service + _COMM=sshd
`- Actions
   |- Currently banned:	0
   |- Total banned:	0
   `- Banned IP list:	
"#;

const PERIODIC: &str = r#"APT::Periodic "";
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Download-Upgradeable-Packages "0";
APT::Periodic::AutocleanInterval "7";
APT::Periodic::Unattended-Upgrade "1";
"#;

/// OpenSSL 3.0, as in Ubuntu 24.04.
const TLS_24: &str = r#"CONNECTED(00000003)
---
Certificate chain
 0 s:CN = shop.example.com
   i:C = US, O = Let's Encrypt, CN = YE1
   a:PKEY: id-ecPublicKey, 256 (bit); sigalg: ecdsa-with-SHA384
   v:NotBefore: Dec 24 07:15:08 2026 GMT; NotAfter: Mar 24 07:15:07 2027 GMT
 1 s:C = US, O = Let's Encrypt, CN = YE1
   i:C = US, O = ISRG, CN = Root YE
   v:NotBefore: Sep  3 00:00:00 2025 GMT; NotAfter: Sep  2 23:59:59 2028 GMT
 2 s:C = US, O = ISRG, CN = Root YE
   i:C = US, O = Internet Security Research Group, CN = ISRG Root X2
   v:NotBefore: Sep  3 00:00:00 2025 GMT; NotAfter: Sep  2 23:59:59 2032 GMT
---
Verification: OK
"#;
/// Newer ones leave out the spaces around `=`.
const TLS_26: &str = r#"CONNECTED(00000003)
---
Certificate chain
 0 s:CN=shop.example.com
   i:C=US, O=Let's Encrypt, CN=YE2
   a:PKEY: id-ecPublicKey, 256 (bit); sigalg: ecdsa-with-SHA384
   v:NotBefore: Dec 24 07:19:19 2026 GMT; NotAfter: Mar 24 07:19:18 2027 GMT
 1 s:C=US, O=Let's Encrypt, CN=YE2
   i:C=US, O=ISRG, CN=Root YE
   v:NotBefore: Sep  3 00:00:00 2025 GMT; NotAfter: Sep  2 23:59:59 2028 GMT
 2 s:C=US, O=ISRG, CN=Root YE
   i:C=US, O=Internet Security Research Group, CN=ISRG Root X2
   v:NotBefore: Sep  3 00:00:00 2025 GMT; NotAfter: Sep  2 23:59:59 2032 GMT
---
Verification: OK
"#;
const TLS_SELF_SIGNED: &str = "CONNECTED(00000003)\n---\nCertificate chain\n 0 s:CN=shop.example.com\n   \
    i:CN=shop.example.com\n   v:NotBefore: Dec 21 11:33:59 2026 GMT; NotAfter: Feb 29 10:33:56 2028 GMT\n---\n\
    Verification error: self-signed certificate\n";
/// Nginx has no site of this name.
const TLS_NONE: &str = r#"CONNECTED(00000003)
---
no peer certificate available
---
No client certificate CA names sent
---
SSL handshake has read 7 bytes and written 316 bytes
Verification: OK
---
New, (NONE), Cipher is (NONE)
Secure Renegotiation IS NOT supported
Compression: NONE
Expansion: NONE
No ALPN negotiated
Early data was not sent
Verify return code: 0 (ok)
---
"#;
const TLS_NONE_26: &str = r#"CONNECTED(00000003)
---
no peer certificate available
---
No client certificate CA names sent
Negotiated TLS1.3 group: <NULL>
---
SSL handshake has read 7 bytes and written 1556 bytes
Verification: OK
---
New, (NONE), Cipher is (NONE)
Protocol: TLSv1.3
This TLS version forbids renegotiation.
Compression: NONE
Expansion: NONE
No ALPN negotiated
Early data was not sent
Verify return code: 0 (ok)
---
"#;

struct Server {
    /// What each program says. `None` when it fails.
    says: BTreeMap<&'static str, Option<String>>,
    files: BTreeMap<String, String>,
    owners: BTreeMap<String, Owner>,
    calls: RefCell<Vec<String>>,
    proc: TempDir,
}

impl Server {
    fn ubuntu_24() -> Self {
        let proc = tempfile::tempdir().unwrap();
        // Both servers of the recorded answers.
        for (pid, uid) in [
            (676, 991),
            (26051, 109),
            (9921, 0),
            (25533, 110),
            (14297, 1001),
            (1842, 0),
            (1280, 107),
            (619, 991),
            (661_101, 109),
            (8101, 0),
            (1252, 0),
        ] {
            let folder = proc.path().join(pid.to_string());
            std::fs::create_dir(&folder).unwrap();
            let status = format!("Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n");
            std::fs::write(folder.join("status"), status).unwrap();
        }
        let says = [
            ("sshd -T", SSHD_24),
            ("/usr/bin/ss ", SS_24),
            ("ufw status", UFW),
            ("fail2ban-client", JAIL),
            ("apt-config", PERIODIC),
            ("is-enabled", "enabled\n"),
            ("journalctl", ""),
            ("s_client", TLS_24),
        ];
        let owner = |uid, mode| Owner {
            uid,
            gid: uid,
            mode,
            changed: 1_798_000_000,
        };
        let mut owners = BTreeMap::new();
        let mut files = BTreeMap::from(
            [
                ("/etc/passwd", PASSWD.to_owned()),
                ("/etc/group", GROUP.to_owned()),
                ("/etc/sudoers", SUDOERS.to_owned()),
                ("/etc/sudoers.d/sokmo", crate::system::SUDOERS.to_owned()),
                (
                    "/etc/sudoers.d/90-cloud-init-users",
                    "# User rules for root\nroot ALL=(ALL) NOPASSWD:ALL\n".to_owned(),
                ),
                ("/usr/sbin/ufw", String::new()),
                ("/usr/bin/fail2ban-client", String::new()),
                ("/usr/bin/unattended-upgrade", String::new()),
                (
                    "/etc/fail2ban/jail.d/sokmo.local",
                    "[sshd]\nenabled = true\nmaxretry = 5\nfindtime = 10m\nbantime = 1h\nbantime.increment = true\n"
                        .to_owned(),
                ),
                (
                    "/root/.ssh/authorized_keys",
                    format!("# mine\n\nssh-ed25519 {MARIA} laptop@example.com\n"),
                ),
                (
                    "/etc/ssh/sokmo/authorized_keys/sokmo",
                    format!("restrict,command=\"/bin/x \\\"{SECRET} y\\\"\" ssh-ed25519 {PANEL}\n"),
                ),
            ]
            .map(|(path, text)| (path.to_owned(), text)),
        );
        for (user, uid, slug) in [("site_1", 1001, "app-1"), ("site_2", 1002, "app-2")] {
            let base = format!("/home/{user}/{slug}");
            owners.insert(format!("/home/{user}"), owner(uid, 0o750));
            owners.insert(base.clone(), owner(uid, 0o750));
            owners.insert(format!("{base}/shared/.env"), owner(uid, 0o600));
            files.insert(
                format!("{base}/shared/.env"),
                format!("APP_KEY={SECRET}\nAPP_DEBUG=false\nDB_PASSWORD={SECRET}\n"),
            );
        }
        Self {
            says: says.map(|(program, said)| (program, Some(said.to_owned()))).into(),
            files,
            owners,
            calls: RefCell::default(),
            proc,
        }
    }

    fn ubuntu_26() -> Self {
        Self::ubuntu_24()
            .says("sshd -T", SSHD_26)
            .says("/usr/bin/ss ", SS_26)
            .says("fail2ban-client", JAIL_26)
            .says("s_client", TLS_26)
    }

    fn says(mut self, program: &'static str, said: &str) -> Self {
        self.says.insert(program, Some(said.to_owned()));
        self
    }

    fn fails(mut self, program: &'static str) -> Self {
        self.says.insert(program, None);
        self
    }

    fn file(mut self, path: &str, text: &str) -> Self {
        self.files.insert(path.into(), text.into());
        self
    }

    fn look(&self) -> SecurityFacts {
        look(self, 1_798_000_000, true).unwrap()
    }
}

impl Host for Server {
    fn run(&self, program: &str, args: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        assert_eq!(program, TIMEOUT, "every program has a limit");
        let call = args.join(" ");
        self.calls.borrow_mut().push(call.clone());
        for (name, said) in &self.says {
            if call.contains(name) {
                return said.clone().context("exit status: 124");
            }
        }
        bail!("unexpected {call}")
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.files.contains_key(path))
    }

    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(self.files.get(path).cloned())
    }

    fn read_from_home(&self, path: &str, _: u32, _: u64) -> Result<Option<String>> {
        Ok(self.files.get(path).cloned())
    }

    fn owner(&self, path: &str) -> Result<Option<Owner>> {
        Ok(self.owners.get(path).copied())
    }

    fn names(&self, folder: &str) -> Result<Vec<String>> {
        let names = self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix(folder)?.strip_prefix('/'));
        Ok(names.map(Into::into).collect())
    }

    fn proc(&self) -> PathBuf {
        self.proc.path().into()
    }

    fn records(&self) -> Result<Vec<Record>> {
        Ok([1, 2].map(record).into())
    }
}

fn record(id: u64) -> Record {
    let site: SiteSpec = serde_json::from_value(serde_json::json!({
        "id": id, "owner": format!("owner-{id}"), "slug": format!("app-{id}"),
        "domain": if id == 1 { "shop.example.com" } else { "blog.example.com" },
        "aliases": [], "www_redirect": false, "port": 8000 + id, "binary_name": "app",
        "workers": 1, "queues": ["default"],
    }))
    .unwrap();
    Record {
        user: format!("site_{id}"),
        uid: 1000 + u32::try_from(id).unwrap(),
        site,
        installed: BTreeMap::new(),
        coming: BTreeMap::new(),
        asleep: false,
    }
}

fn debug(runtime: Option<sokmo_engine::Runtime>, file: &str) -> Option<bool> {
    let host = Server::ubuntu_24().file("/home/site_1/app-1/shared/.env", file);
    let mut record = record(1);
    if runtime.is_some() {
        record.site.runtime = runtime;
    }
    if runtime == Some(sokmo_engine::Runtime::Php) {
        record.site.php = Some("8.5".parse().unwrap());
    }
    sites(&host, &Accounts::read(&host).unwrap(), &[record]).unwrap()[0].debug
}

#[test]
fn the_site_runtime_decides_which_debug_setting_counts() {
    use sokmo_engine::Runtime;
    let file = "APP_DEBUG=false\nAPP_DEBUG=true\n";
    assert_eq!(debug(Some(Runtime::Rust), file), Some(false));
    assert_eq!(debug(Some(Runtime::Go), file), Some(true));
    assert_eq!(debug(Some(Runtime::Php), file), Some(true));
}

#[test]
fn without_a_site_runtime_the_last_debug_setting_counts() {
    assert_eq!(debug(None, "APP_DEBUG=false\nAPP_DEBUG=true\n"), Some(true));
    assert_eq!(debug(None, "APP_DEBUG=true\nAPP_DEBUG=false\n"), Some(false));
    assert_eq!(debug(None, "APP_DEBUG=true\nAPP_DEBUG=true\n"), Some(true));
    assert_eq!(debug(None, "APP_DEBUG=false\n"), Some(false));
}

#[test]
fn the_site_runtime_matters_when_the_same_reference_changes_value() {
    let file = "FLAG=false\nAPP_DEBUG=${FLAG}\nFLAG=true\nAPP_DEBUG=${FLAG}\n";
    assert_eq!(debug(Some(sokmo_engine::Runtime::Rust), file), Some(false));
    assert_eq!(debug(None, file), Some(true));
}

#[test]
fn debug_counts_a_tab_after_export() {
    assert_eq!(debug(None, "export\tAPP_DEBUG=false\n"), Some(false));
}

fn listeners_of(facts: &SecurityFacts) -> Vec<String> {
    let listeners = facts.listeners.as_ref().unwrap().iter();
    listeners
        .map(|one| {
            format!(
                "{} {}:{} {} {}",
                if one.udp { "udp" } else { "tcp" },
                one.address,
                one.port,
                one.program.as_deref().unwrap_or("?"),
                one.user.as_deref().unwrap_or("?")
            )
        })
        .collect()
}

#[test]
fn a_server_with_ubuntu_24_04_is_read_whole() {
    let server = Server::ubuntu_24().says(
        "journalctl",
        "1798000900.613708 fra-app-1 sshd[26225]: Accepted publickey for root from 198.51.100.4 port 56182 ssh2: ED25519 SHA256:ZkAslGjFiUHdGf/WUL8rQvkib4PTvQatUV0OUQSncCA\n\
         1798000500.596849 fra-app-1 sshd[24483]: Accepted publickey for sokmo from 198.51.100.7 port 53508 ssh2: ED25519 SHA256:panel\n\
         1798000100.265694 fra-app-1 sshd[24437]: Accepted publickey for root from 198.51.100.4 port 53507 ssh2: ED25519 SHA256:ZkAslGjFiUHdGf/WUL8rQvkib4PTvQatUV0OUQSncCA\n",
    );
    let facts = server.look();
    crate::kept_answers::keep("security-look", &facts);
    let sign_in = facts.sign_in.as_ref().unwrap();
    assert_eq!((&*sign_in.ports, sign_in.penalties), (&[22][..], false));
    let users: Vec<_> = sign_in
        .users
        .iter()
        .map(|user| (&*user.user, user.password || user.keyboard, user.root.as_deref()))
        .collect();
    // One site stands for both, and accounts without a shell are not asked for.
    assert_eq!(
        users,
        [
            ("root", false, Some("without-password")),
            ("sokmo", false, None),
            ("site_1", false, None),
            ("postgres", false, None)
        ]
    );
    assert_eq!(
        listeners_of(&facts),
        [
            "udp 127.0.0.54:53 systemd-resolve systemd-resolve",
            "udp 127.0.0.53:53 systemd-resolve systemd-resolve",
            "tcp 127.0.0.53:53 systemd-resolve systemd-resolve",
            "tcp 0.0.0.0:443 nginx nginx",
            "tcp 0.0.0.0:80 nginx nginx",
            "tcp 127.0.0.1:5432 postgres postgres",
            "tcp 127.0.0.1:8001 shop site_1",
            "tcp 0.0.0.0:22 sshd root",
            "tcp 127.0.0.54:53 systemd-resolve systemd-resolve",
            "tcp ::1:5432 postgres postgres",
            "tcp :::443 nginx nginx",
            "tcp :::80 nginx nginx",
            "tcp :::22 sshd root",
        ]
    );
    let firewall = facts.firewall.as_ref().unwrap();
    assert!(firewall.active && firewall.closed);
    let open: Vec<_> = firewall
        .rules
        .iter()
        .map(|rule| (rule.ports.unwrap().0, rule.protocol.as_deref().unwrap(), rule.v6))
        .collect();
    assert_eq!(
        open,
        [
            (22, "tcp", false),
            (80, "tcp", false),
            (443, "tcp", false),
            (443, "udp", false),
            (22, "tcp", true),
            (80, "tcp", true),
            (443, "tcp", true),
            (443, "udp", true)
        ]
    );
    assert_eq!(
        facts.blocking,
        Some(Blocking {
            running: true,
            banned: Some(1),
            tries: Some(5),
            seconds: Some(3600)
        })
    );
    assert_eq!(facts.automatic_updates, Some(true));
    assert_eq!(facts.restart, Some(Restart::default()));
    let uses: Vec<_> = facts
        .key_uses
        .iter()
        .flatten()
        .map(|one| (&*one.fingerprint, one.at))
        .collect();
    assert_eq!(
        uses,
        [
            ("SHA256:ZkAslGjFiUHdGf/WUL8rQvkib4PTvQatUV0OUQSncCA", 1_798_000_900),
            ("SHA256:panel", 1_798_000_500)
        ]
    );
    assert_eq!(
        facts.full_rights,
        Some(vec![FullRights {
            user: "root".into(),
            through: vec![
                Through::UserId,
                Through::File("/etc/sudoers".into()),
                Through::File("/etc/sudoers.d/90-cloud-init-users".into())
            ],
        }])
    );
    let site = &facts.sites.as_ref().unwrap()[0];
    assert_eq!(site.home.as_ref().unwrap().mode, 0o750);
    assert_eq!(site.env.as_ref().unwrap().user, "site_1");
    assert_eq!(
        (site.debug, &*site.groups),
        (Some(false), &["sokmo-sites".to_owned()][..])
    );
    let certificate = &facts.certificates.as_ref().unwrap()[0];
    assert_eq!(certificate.name, "shop.example.com");
    assert_eq!(
        (certificate.from, certificate.until),
        (Some(1_798_096_508), Some(1_805_872_507))
    );
    assert_eq!(
        (certificate.issuer.as_deref(), certificate.trusted),
        (Some("Let's Encrypt"), true)
    );
}

#[test]
fn a_server_with_ubuntu_26_04_is_read_whole() {
    let server = Server::ubuntu_26().says(
        "journalctl",
        "1798000368.564430 fra-app-1 sshd-session[690425]: Accepted publickey for sokmo from 198.51.100.7 port 56078 ssh2: ED25519 SHA256:panel\n",
    );
    let facts = server.look();
    let sign_in = facts.sign_in.as_ref().unwrap();
    assert_eq!((&*sign_in.ports, sign_in.penalties), (&[22][..], true));
    assert_eq!(sign_in.users[0].root.as_deref(), Some("prohibit-password"));
    assert_eq!(facts.key_uses.as_ref().unwrap()[0].at, 1_798_000_368);
    assert_eq!(facts.blocking.as_ref().unwrap().banned, Some(0));
    assert_eq!(
        listeners_of(&facts),
        [
            "udp 127.0.0.1:323 chronyd _chrony",
            "udp 127.0.0.54:53 systemd-resolve systemd-resolve",
            "udp 127.0.0.53:53 systemd-resolve systemd-resolve",
            "udp ::1:323 chronyd _chrony",
            "tcp 0.0.0.0:80 nginx nginx",
            "tcp 127.0.0.54:53 systemd-resolve systemd-resolve",
            "tcp 0.0.0.0:22 sshd root",
            "tcp 0.0.0.0:443 nginx nginx",
            "tcp 127.0.0.53:53 systemd-resolve systemd-resolve",
            "tcp :::80 nginx nginx",
            "tcp :::22 sshd root",
            "tcp :::443 nginx nginx",
        ]
    );
    let certificate = &facts.certificates.as_ref().unwrap()[0];
    assert_eq!(
        (certificate.issuer.as_deref(), certificate.trusted),
        (Some("Let's Encrypt"), true)
    );
}

#[test]
fn other_programs_and_addresses_that_can_listen() {
    let facts = Server::ubuntu_24()
        .says(
            "/usr/bin/ss ",
            "udp UNCONN 0 0 203.0.113.9%eth0:68 0.0.0.0:* users:((\"systemd-network\",pid=301,fd=22))\n\
             udp UNCONN 0 0 [fe80::1]%eth0:546 [::]:* users:((\"systemd-network\",pid=301,fd=23))\n\
             udp UNCONN 0 0 *:443 *:* users:((\"caddy\",pid=9921,fd=8))\n\
             tcp LISTEN 0 4096 *:443 *:* users:((\"caddy\",pid=9921,fd=7))\n\
             tcp LISTEN 0 4096 0.0.0.0:2049 0.0.0.0:*\n",
        )
        .look();
    assert_eq!(
        listeners_of(&facts),
        [
            "udp 203.0.113.9:68 systemd-network ?",
            "udp fe80::1:546 systemd-network ?",
            "udp *:443 caddy root",
            "tcp *:443 caddy root",
            "tcp 0.0.0.0:2049 ? ?",
        ]
    );
}

#[test]
fn nothing_secret_leaves_the_server() {
    let answer = serde_json::to_string(&Server::ubuntu_24().look()).unwrap();
    for secret in [SECRET, MARIA, PANEL, "command=", "APP_KEY", "198.51.100.8"] {
        assert!(!answer.contains(secret), "{secret} in {answer}");
    }
}

#[test]
fn keys_are_read_where_sshd_reads_them() {
    let of_sites = SSHD_24.replace(
        ".ssh/authorized_keys .ssh/authorized_keys2",
        "/etc/ssh/sokmo/authorized_keys/%u",
    );
    let mut server = Server::ubuntu_24()
        .says("user=sokmo", &of_sites)
        .says("user=site_1", &of_sites)
        .file(
            "/etc/ssh/sokmo/authorized_keys/site_2",
            &format!("ssh-ed25519 {MARIA} Maria Chen\n"),
        )
        // Nobody signs in with this one: sshd does not look there for a site.
        .file(
            "/home/site_2/.ssh/authorized_keys",
            &format!("ssh-ed25519 {PANEL} hidden\n"),
        );
    // The names stand in alphabetical order, and "sshd -T" is in each of these commands.
    let general = server.says.remove("sshd -T").unwrap().unwrap();
    server = server.says("user=root", &general).says("user=postgres", &general);
    let facts = server.look();
    let keys: Vec<_> = facts
        .keys
        .iter()
        .flatten()
        .map(|key| (&*key.user, &*key.comment, &*key.file))
        .collect();
    assert_eq!(
        keys,
        [
            ("root", "laptop@example.com", "/root/.ssh/authorized_keys"),
            ("sokmo", "", "/etc/ssh/sokmo/authorized_keys/sokmo"),
            ("site_2", "Maria Chen", "/etc/ssh/sokmo/authorized_keys/site_2"),
        ]
    );
}

#[test]
fn a_fingerprint_is_the_one_that_ssh_keygen_prints() {
    let found = key(&format!(
        "no-pty,from=\"10.0.0.1, 10.0.0.2\" ssh-ed25519 {MARIA} a b\u{7}"
    ))
    .unwrap();
    // ssh-keygen -lf of the same line.
    assert_eq!(found.fingerprint, "SHA256:ZkAslGjFiUHdGf/WUL8rQvkib4PTvQatUV0OUQSncCA");
    assert_eq!((&*found.kind, &*found.comment), ("ssh-ed25519", "a b"));
    for line in [
        "",
        "# ssh-ed25519 AAAA",
        "ssh-ed25519",
        "ssh-ed25519 ???",
        "words that are no key",
    ] {
        assert_eq!(key(line), None, "{line}");
    }
}

#[test]
fn a_part_that_fails_or_hangs_leaves_the_others_alone() {
    type Missing = fn(&SecurityFacts) -> bool;
    let parts: [(&'static str, Missing); 8] = [
        ("sshd -T", |f| f.sign_in.is_none() && f.keys.is_none()),
        ("/usr/bin/ss ", |f| f.listeners.is_none()),
        ("ufw status", |f| f.firewall.is_none()),
        ("fail2ban-client", |f| f.blocking.is_none()),
        ("apt-config", |f| f.automatic_updates.is_none()),
        ("journalctl", |f| f.key_uses.is_none()),
        ("s_client", |f| f.certificates == Some(Vec::new())),
        ("is-enabled", |f| f.automatic_updates.is_none()),
    ];
    for (program, missing) in parts {
        let facts = Server::ubuntu_24().fails(program).look();
        assert!(missing(&facts), "{program}");
        let whole = Server::ubuntu_24().look();
        assert_eq!(facts.full_rights, whole.full_rights);
        assert_eq!(facts.sites, whole.sites);
        if program != "ufw status" {
            assert_eq!(facts.firewall, whole.firewall);
        }
    }
    // Words that nobody knows are not taken for a good answer.
    for (program, said) in [
        ("sshd -T", "something new\n"),
        ("/usr/bin/ss ", "something new\n"),
        ("ufw status", "ERROR: problem running iptables\n"),
    ] {
        let facts = Server::ubuntu_24().says(program, said).look();
        assert!(
            facts.sign_in.is_none() || facts.listeners.is_none() || facts.firewall.is_none(),
            "{program}"
        );
    }
}

#[test]
fn without_the_accounts_nothing_about_users_is_said() {
    let mut server = Server::ubuntu_24();
    server.files.remove("/etc/passwd");
    let facts = server.look();
    assert!(facts.sign_in.is_none() && facts.keys.is_none() && facts.full_rights.is_none() && facts.sites.is_none());
    assert!(facts.firewall.is_some());
}

#[test]
fn certificates_are_asked_for_only_when_told() {
    let server = Server::ubuntu_24();
    assert_eq!(look(&server, 1, false).unwrap().certificates, None);
    assert!(!server.calls.borrow().iter().any(|call| call.contains("s_client")));
    for said in [TLS_NONE, TLS_NONE_26] {
        let none = Server::ubuntu_24().says("s_client", said).look();
        assert_eq!(none.certificates.unwrap()[0].until, None);
    }
    let own = Server::ubuntu_26().says("s_client", TLS_SELF_SIGNED).look();
    let own = &own.certificates.unwrap()[0];
    assert_eq!((own.issuer.as_deref(), own.trusted), (Some("shop.example.com"), false));
    assert_eq!(own.until, Some(1_835_433_236));
    // The web server does not run, which is not the same as no certificate.
    let silent = Server::ubuntu_24().says("s_client", "connect:errno=111\n").look();
    assert_eq!(silent.certificates, Some(Vec::new()));
}

#[test]
fn whoever_can_do_everything_is_found_by_every_way() {
    let server = Server::ubuntu_24()
        .file(
            "/etc/passwd",
            &format!("{PASSWD}second:x:0:0::/root:/bin/bash\nanna:x:1010:27::/home/anna:/bin/bash\n"),
        )
        .file(
            "/etc/group",
            &GROUP.replace("sudo:x:27:", "sudo:x:27:ben\ndocker:x:999:site_2"),
        )
        .file(
            "/etc/sudoers.d/team",
            "User_Alias ADMINS = carl, \\\n  dora\nADMINS ALL = (ALL) NOPASSWD: ALL\n\
             erik ALL=(ALL) NOPASSWD: /usr/bin/systemctl restart x\n#1010 ALL=(root) SETENV: ALL\n",
        )
        .file("/etc/sudoers.d/old.bak", "nobody ALL=(ALL) ALL\n");
    let found = server.look().full_rights.unwrap();
    let names: Vec<_> = found.iter().map(|one| &*one.user).collect();
    assert_eq!(names, ["anna", "ben", "carl", "dora", "root", "second", "site_2"]);
    assert_eq!(
        found[0].through,
        [
            Through::Group("sudo".into()),
            Through::File("/etc/sudoers.d/team".into())
        ]
    );
    assert_eq!(found[6].through, [Through::Group("docker".into())]);
}

#[test]
fn rules_of_the_firewall_that_people_write() {
    let one = |line: &str| {
        let rules = rule(line).unwrap_or_else(|| panic!("{line}"));
        rules
            .iter()
            .map(|rule| {
                format!(
                    "{} {:?} {} from {} on {}{}",
                    if rule.allow { "allow" } else { "refuse" },
                    rule.ports.unwrap_or_default(),
                    rule.protocol.as_deref().unwrap_or("any"),
                    rule.from.as_deref().unwrap_or("all"),
                    rule.only_on.as_deref().unwrap_or("all"),
                    if rule.v6 { " v6" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };
    for (line, read) in [
        (
            "8080                       ALLOW IN    Anywhere",
            "allow (8080, 8080) any from all on all",
        ),
        (
            "8000:8010/tcp              ALLOW IN    Anywhere",
            "allow (8000, 8010) tcp from all on all",
        ),
        (
            "80,443/tcp (Nginx Full)    ALLOW IN    Anywhere",
            "allow (80, 80) tcp from all on all | allow (443, 443) tcp from all on all",
        ),
        (
            "22/tcp (OpenSSH (v6))      LIMIT IN    Anywhere (v6)",
            "allow (22, 22) tcp from all on all v6",
        ),
        (
            "5432/tcp                   ALLOW IN    10.0.0.7                   # PostgreSQL (Sokmo)",
            "allow (5432, 5432) tcp from 10.0.0.7 on all",
        ),
        (
            "203.0.113.9 5432/tcp       ALLOW IN    198.51.100.0/24",
            "allow (5432, 5432) tcp from 198.51.100.0/24 on 203.0.113.9",
        ),
        (
            "Anywhere on tailscale0     ALLOW IN    Anywhere",
            "allow (0, 0) any from all on tailscale0",
        ),
        (
            "Anywhere                   DENY IN     192.0.2.1",
            "refuse (0, 0) any from 192.0.2.1 on all",
        ),
        (
            "3306                       REJECT IN   Anywhere (log)",
            "refuse (3306, 3306) any from all on all",
        ),
        ("53                         ALLOW OUT   Anywhere", ""),
        (
            "443 (v6)                   ALLOW IN    2001:db8::/32",
            "allow (443, 443) any from 2001:db8::/32 on all v6",
        ),
    ] {
        assert_eq!(one(line), read, "{line}");
    }
    assert!(rule("no rule at all").is_none());
}

#[test]
fn updates_need_the_setting_and_the_timer() {
    let on = |config: &str, timer: &str| {
        Server::ubuntu_24()
            .says("apt-config", config)
            .says("is-enabled", timer)
            .look()
            .automatic_updates
    };
    let yes = "APT::Periodic::Unattended-Upgrade \"1\";\n";
    assert_eq!(on(yes, "enabled\n"), Some(true));
    assert_eq!(on(yes, "disabled\n"), Some(false));
    assert_eq!(on(yes, "masked\n"), Some(false));
    assert_eq!(
        on("APT::Periodic::Unattended-Upgrade \"0\";\n", "enabled\n"),
        Some(false)
    );
    assert_eq!(on("APT::Periodic \"\";\n", "enabled\n"), Some(false));
    assert_eq!(
        on(&format!("APT::Periodic::Enable \"0\";\n{yes}"), "enabled\n"),
        Some(false)
    );
}

#[test]
fn a_file_in_a_home_is_read_only_when_it_is_the_users_own() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let folder = tempfile::tempdir().unwrap();
    let at = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
    std::fs::write(at("own"), "a line that is longer").unwrap();
    symlink(at("own"), at("link")).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(at("pipe"))
            .status()
            .unwrap()
            .success()
    );
    let uid = std::fs::metadata(at("own")).unwrap().uid();
    let read = |name: &str, uid| crate::host::System.read_from_home(&at(name), uid, 6);
    assert_eq!(read("own", uid).unwrap().as_deref(), Some("a line"));
    assert!(read("none", uid).unwrap().is_none());
    assert!(read("link", uid).is_err());
    assert!(read("pipe", uid).is_err());
    assert!(read("own", uid + 1).is_err());
}
