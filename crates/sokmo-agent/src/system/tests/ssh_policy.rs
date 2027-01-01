use super::*;

const PANEL: &str = "/etc/systemd/system/sokmo-web.service";
pub(super) const LOGIN: &str = "PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
HostbasedAuthentication no
GSSAPIAuthentication no
AuthenticationMethods any
AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
";

fn panel() -> Result<Machine> {
    let host = Machine::default();
    host.install(PANEL, Some("[Service]\n"))?;
    Ok(host)
}

#[test]
fn the_panel_leaves_every_other_login_alone() -> Result<()> {
    let host = panel()?;
    host.deny_root_keys.set(true);
    host.agent_login
        .replace(Some(LOGIN.replace("Methods any", "Methods publickey")));
    ssh(&host)?;
    let policy = host.config(SSH_KEYS_ONLY)?.unwrap();
    let settings: Vec<_> = policy
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .collect();
    assert_eq!(
        settings,
        [
            "Match User sokmo",
            "PubkeyAuthentication yes",
            "PasswordAuthentication no",
            "KbdInteractiveAuthentication no",
            "PermitEmptyPasswords no",
            "AuthenticationMethods publickey",
            "X11Forwarding no",
            "AllowAgentForwarding no",
            "ClientAliveInterval 300",
            "ClientAliveCountMax 2",
            "Match all",
        ]
    );
    assert_eq!(host.config(SSHD_CONF_PATH)?.unwrap(), SSHD_CONF);
    let history = host.calls.borrow().join("\n");
    assert!(!history.contains("user=root") && !history.contains("PermitRootLogin"));
    assert!(history.contains("sshd -t") && history.contains("sshd -T -C user=sokmo,"));
    assert!(history.contains("reload ssh.service"));
    Ok(())
}

#[test]
fn the_panel_keeps_an_existing_server_policy_even_when_root_was_disabled() -> Result<()> {
    let host = panel()?;
    let wide = format!("{SSH_POLICY}PermitRootLogin no\n");
    host.install(SSH_KEYS_ONLY, Some(&wide))?;
    host.calls.take();
    ssh(&host)?;
    assert_eq!(host.config(SSH_KEYS_ONLY)?.unwrap(), wide);
    let history = host.calls.borrow().join("\n");
    assert!(!history.contains(&format!("write {SSH_KEYS_ONLY}")));
    assert!(history.contains("sshd -T -C user=root,"));
    Ok(())
}

#[test]
fn configuring_the_panel_again_does_not_widen_the_rule_or_reload() -> Result<()> {
    let host = panel()?;
    ssh(&host)?;
    let before = host.files.borrow().clone();
    host.calls.take();
    host.root_login_no.set(true);
    ssh(&host)?;
    assert_eq!(*host.files.borrow(), before);
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|call| call.starts_with("write ") || call.contains("reload ssh"))
    );
    Ok(())
}

#[test]
fn an_override_of_the_agent_login_restores_the_previous_files() -> Result<()> {
    for (setting, other) in [
        ("PubkeyAuthentication yes", "PubkeyAuthentication no"),
        ("PasswordAuthentication no", "PasswordAuthentication yes"),
        ("KbdInteractiveAuthentication no", "KbdInteractiveAuthentication yes"),
        ("PermitEmptyPasswords no", "PermitEmptyPasswords yes"),
        ("AuthenticationMethods any", "AuthenticationMethods publickey,password"),
        ("HostbasedAuthentication no", "HostbasedAuthentication yes"),
        ("GSSAPIAuthentication no", "GSSAPIAuthentication yes"),
        (
            "AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u",
            "AuthorizedKeysFile .ssh/authorized_keys",
        ),
        ("PasswordAuthentication no", ""),
    ] {
        let host = panel()?;
        host.install(SSH_KEYS_ONLY, Some("\n"))?;
        host.install(SSHD_CONF_PATH, Some("# previous rule\n"))?;
        let before = host.files.borrow().clone();
        host.agent_login.replace(Some(LOGIN.replace(setting, other)));
        assert!(ssh(&host).is_err(), "{setting} -> {other}");
        assert_eq!(*host.files.borrow(), before);
        let history = host.calls.borrow().join("\n");
        assert!(history.contains("sshd -T -C user=sokmo,") && !history.contains("reload ssh"));
    }
    Ok(())
}

#[test]
fn without_the_panel_the_provision_file_and_the_checks_are_as_before() -> Result<()> {
    let host = Machine::default();
    host.agent_login.replace(Some(
        LOGIN.replace("GSSAPIAuthentication no", "GSSAPIAuthentication yes"),
    ));
    let step = include_str!("../../../../../ops/provision/04-ssh-keys-only.sh");
    let (_, policy) = step.split_once("desired='").unwrap();
    let (policy, _) = policy.split_once("'\n").unwrap();
    ssh(&host)?;
    assert_eq!(
        host.config(SSH_KEYS_ONLY)?.unwrap(),
        format!("{policy}\nPermitRootLogin prohibit-password\n")
    );
    assert!(host.calls.borrow().join("\n").contains("sshd -T -C user=sokmo,"));
    Ok(())
}

#[test]
fn the_rule_for_the_agent_stays_after_the_panel_is_gone_and_in_the_next_version() -> Result<()> {
    let host = panel()?;
    ssh(&host)?;
    let now = host.config(SSH_KEYS_ONLY)?.unwrap();
    host.install(
        SSH_KEYS_ONLY,
        Some(&now.replace("ClientAliveCountMax 2", "ClientAliveCountMax 3")),
    )?;
    ssh(&host)?;
    assert_eq!(host.config(SSH_KEYS_ONLY)?.unwrap(), now);
    host.install(PANEL, None)?;
    ssh(&host)?;
    assert_eq!(host.config(SSH_KEYS_ONLY)?.unwrap(), now);
    Ok(())
}

#[test]
fn an_unreadable_panel_unit_does_not_turn_off_passwords() -> Result<()> {
    let host = Machine::default();
    host.install(PANEL, Some("\u{FFFD}"))?;
    assert!(ssh(&host).is_err());
    assert!(!host.exists(SSH_KEYS_ONLY)?);
    Ok(())
}

#[test]
fn a_password_rule_for_somebody_else_is_not_a_server_policy() -> Result<()> {
    let host = panel()?;
    host.install(SSH_KEYS_ONLY, Some("Match User other\n    PasswordAuthentication no\n"))?;
    let before = host.files.borrow().clone();
    assert!(ssh(&host).is_err());
    assert_eq!(*host.files.borrow(), before);
    Ok(())
}
