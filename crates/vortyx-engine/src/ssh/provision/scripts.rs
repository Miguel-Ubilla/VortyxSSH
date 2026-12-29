//! Remote shell scripts that authorise a key and harden sshd.

// ---------------------------------------------------------------------------
// Constant values
// ---------------------------------------------------------------------------

/// Builds the command that appends a public key to authorized_keys.
///
/// The command creates ~/.ssh when it is missing, appends the key (it never overwrites),
/// and applies the right permissions.
pub fn authorize_key_script(public_key: &str) -> String {
    // Check that the public key is one single line in the expected SSH format.
    let public_key = public_key.trim();
    if public_key.contains('\n') || public_key.contains('\r') || public_key.contains('\0') {
        panic!("Public key file contains invalid characters");
    }
    if !public_key.starts_with("ssh-ed25519 ")
        && !public_key.starts_with("ssh-rsa ")
        && !public_key.starts_with("ecdsa-sha2-")
    {
        panic!("Public key file has unrecognized key type");
    }

    // Escape the single quotes inside the public key.
    let escaped_key = public_key.replace('\'', "'\\''");

    format!(
        r#"mkdir -p ~/.ssh && chmod 700 ~/.ssh && \
           echo '{escaped_key}' >> ~/.ssh/authorized_keys && \
           chmod 600 ~/.ssh/authorized_keys"#
    )
}

/// Builds the command that disables password authentication in sshd_config.
///
/// What the command does:
/// - Checks that sudo access is available
/// - Makes a timestamped backup copy of sshd_config
/// - Comments out Include directives so sshd_config.d/* cannot override the settings
/// - Disables password authentication (PasswordAuthentication,
///   ChallengeResponseAuthentication, KbdInteractiveAuthentication)
/// - Disables UsePAM so PAM cannot get around the password auth restrictions
/// - Validates the resulting config with `sshd -t`
///
/// ## Security Note
/// Even with `PasswordAuthentication no`, PAM (Pluggable Authentication Modules) can offer
/// other authentication methods (keyboard-interactive) that accept passwords. Setting
/// `UsePAM no` guarantees that password authentication is fully disabled and cannot be
/// circumvented with flags such as `ssh -o PubkeyAuthentication=no`.
///
/// ## Include Directive Handling
/// Many cloud providers (AWS, DigitalOcean, etc.) rely on `/etc/ssh/sshd_config.d/*.conf`
/// files (e.g., `50-cloud-init.conf`) that override the main config. The Include directive
/// is commented out so those files cannot switch password authentication back on.
///
/// ## Missing Directives
/// `sed` rewrites only lines that already exist. A config that just leaves a directive out
/// would otherwise retain sshd's compiled-in default (e.g. `UsePAM yes`), so each
/// directive is also prepended when the file has no occurrence of it. Prepending makes it
/// the first — and hence effective — global value.
///
/// Returns the command string, or an error if sudo is needed but unavailable.
pub fn lock_password_script() -> String {
    let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
    let password = pin_sshd_directive("PasswordAuthentication", "no");
    let challenge = pin_sshd_directive("ChallengeResponseAuthentication", "no");
    let kbd = pin_sshd_directive("KbdInteractiveAuthentication", "no");
    let pam = pin_sshd_directive("UsePAM", "no");

    format!(
        r#"sudo -n true 2>/dev/null || {{ echo "VTX_NO_SUDO"; exit 1; }}; \
           sudo cp /etc/ssh/sshd_config /etc/ssh/sshd_config.vtx_backup.{timestamp} && \
           sudo sed -i.bak 's|^Include /etc/ssh/sshd_config.d/|#Include /etc/ssh/sshd_config.d/|' /etc/ssh/sshd_config && \
           {password} && \
           {challenge} && \
           {kbd} && \
           {pam} && \
           sudo sshd -t || {{ echo "VTX_CONFIG_ERROR"; sudo cp /etc/ssh/sshd_config.vtx_backup.{timestamp} /etc/ssh/sshd_config; exit 1; }}"#
    )
}

/// Builds the shell fragment that makes `sshd_config` set `directive value`.
///
/// It first rewrites every existing column-0 occurrence (commented or not) to the desired
/// value; then, if the file had none, it prepends the directive so that it becomes the
/// first global occurrence that sshd reads.
pub(super) fn pin_sshd_directive(directive: &str, value: &str) -> String {
    assert!(
        directive
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "directive contains unsafe characters: {directive}"
    );
    assert!(
        value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ' '),
        "value contains unsafe characters: {value}"
    );
    format!(
        r#"sudo sed -i.bak 's/^#\?{directive}.*/{directive} {value}/' /etc/ssh/sshd_config && \
           {{ sudo grep -qE '^{directive}[[:space:]]' /etc/ssh/sshd_config || \
              sudo sed -i '1i {directive} {value}' /etc/ssh/sshd_config; }}"#
    )
}

/// Builds the command that reloads the SSH daemon.
///
/// It uses `reload` rather than `restart` so existing connections are not killed.
pub fn reload_sshd_script() -> String {
    r#"if command -v systemctl &>/dev/null; then \
           sudo systemctl reload sshd 2>/dev/null || sudo systemctl reload ssh 2>/dev/null; \
       elif command -v service &>/dev/null; then \
           sudo service sshd reload 2>/dev/null || sudo service ssh reload 2>/dev/null; \
       else \
           echo "VTX_NO_INIT_SYSTEM"; exit 1; \
       fi"#
    .to_string()
}

/// Builds the command used for an emergency rollback.
///
/// Restores the latest Vortyx SSH backup of sshd_config and reloads the daemon. When no
/// backup exists it exits 0, so its marker reaches the caller: a checked run discards the
/// output of a command that fails.
pub fn undo_script() -> String {
    r#"BACKUP=$(find /etc/ssh -maxdepth 1 -name 'sshd_config.vtx_backup.*' 2>/dev/null | sort | tail -1); \
       if [ -n "$BACKUP" ]; then \
           sudo cp "$BACKUP" /etc/ssh/sshd_config && \
           (sudo systemctl reload sshd 2>/dev/null || sudo systemctl reload ssh 2>/dev/null || sudo service sshd reload 2>/dev/null || sudo service ssh reload); \
       else \
           echo "VTX_NO_BACKUP"; \
       fi"#
    .to_string()
}
