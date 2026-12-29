//! SSH sessions built on russh for the multi-session terminal.
//!
//! A session is a tokio task that owns a russh [`Channel`] having a PTY allocated by
//! the server (through `request_pty` + `request_shell`), drives a
//! [`vt100::Parser`], and multiplexes I/O over a control channel. The state of the
//! parsed screen is exposed through an `Arc<Mutex<vt100::Parser>>` which the render
//! loop can snapshot without blocking. Using russh on a plain TCP socket
//! avoids the local pseudo-console altogether, so one code path works on every OS
//! (which notably revives the formerly dead Windows terminal).
//!
//! [`ShellRegistry`] owns every active session and gives the application layer a
//! simple API.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use async_trait::async_trait;
use russh::ChannelMsg;
use tokio::sync::mpsc;

use crate::notices::EngineEvent;
use crate::ssh::entry::HostEntry;
use crate::ssh::keyring;
use crate::ssh::remote::{
    LinkChain, PasswordPlan, dial_for_shell, lends_agent_to, needs_passphrase,
};
use crate::ssh::secrets::{AskRequest, SecretSource, Unanswered};

/// Numeric identifier of a PTY session that never changes
/// (mirrors [`crate::notices::SessionId`]).
pub type ShellSessionId = u64;

// ---------------------------------------------------------------------------
// Control messages — from the main thread to the session task
// ---------------------------------------------------------------------------

/// A command that is sent to the task owning a session.
enum ShellCtl {
    /// Keystrokes, or pasted bytes, destined for the remote shell.
    Input(Vec<u8>),
    /// Window resize; passed on to the server as `window_change`.
    Resize { cols: u16, rows: u16 },
    /// Asks the task to finish and to close the connection.
    Close,
}

// ---------------------------------------------------------------------------
// PtySession — a handle for a session task that is running
// ---------------------------------------------------------------------------

/// Handle for a session task. It keeps the shared parser used for rendering and the
/// control sender; the task ends (and closes the russh connection) when the sender is
/// dropped or [`ShellCtl::Close`] is sent.
struct ShellHandle {
    /// Identifier of this session, unique among sessions.
    id: ShellSessionId,
    /// VT100 parser that is shared. The task writes into it, while the render loop takes
    /// a snapshot from the read side. It is held for microseconds only, to avoid blocking.
    parser: Arc<Mutex<vt100::Parser>>,
    /// Control channel towards the session task (input / resize / close).
    ctrl_tx: mpsc::UnboundedSender<ShellCtl>,
}

impl std::fmt::Debug for ShellHandle {
    /// The parser is skipped: nobody wants a whole terminal screen dumped into a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtySession")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Passes bytes to the parser in sub-chunks of 256 bytes, letting go of the lock between
/// chunks so that a large burst cannot starve the render loop.
fn feed_screen(parser: &Arc<Mutex<vt100::Parser>>, data: &[u8]) {
    const READ_BLOCK: usize = 256;
    let mut off = 0;
    while off < data.len() {
        let end = (off + READ_BLOCK).min(data.len());
        if let Ok(mut p) = parser.lock() {
            p.process(&data[off..end]);
        }
        off = end;
    }
}

/// Tells whether a locale value names the UTF-8 codeset, e.g. `en_US.UTF-8`, `ru_RU.utf8`
/// or `de_DE.UTF-8@euro`.
fn is_utf8_tag(value: &str) -> bool {
    match value.rsplit_once('.') {
        Some((_, codeset)) => {
            let codeset = codeset.split('@').next().unwrap_or(codeset);
            codeset.eq_ignore_ascii_case("utf-8") || codeset.eq_ignore_ascii_case("utf8")
        }
        None => false,
    }
}

/// Builds the locale environment to forward to a remote shell: all the `LANG`/`LC_*`
/// variables found in `vars`, together with an `LC_CTYPE=C.UTF-8` fallback *only* if the
/// forwarded set does not already resolve the character type to UTF-8. It mirrors an
/// ssh client's `SendEnv LANG LC_*` and also guarantees a UTF-8 character type for
/// a process lacking any locale env (a GUI launched from Finder) — without overwriting
/// a `LANG` that is already UTF-8 with a `C.UTF-8` the server might lack. It is pure, so
/// it can be unit-tested; [`export_locale`] merely relays the result.
fn utf8_env<I>(vars: I) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut out = Vec::new();
    let (mut lc_all, mut lc_ctype, mut lang) = (None, None, None);
    for (name, value) in vars {
        if name == "LANG" || name.starts_with("LC_") {
            match name.as_str() {
                "LC_ALL" => lc_all = Some(value.clone()),
                "LC_CTYPE" => lc_ctype = Some(value.clone()),
                "LANG" => lang = Some(value.clone()),
                _ => {}
            }
            out.push((name, value));
        }
    }
    // `LC_ALL` takes precedence over every category, so the user's explicit choice is kept
    // verbatim. In other cases the character type is resolved from `LC_CTYPE` and then
    // `LANG`; UTF-8 is forced only if neither already supplies it, and a non-UTF-8
    // `LC_CTYPE` is replaced instead of a duplicate being sent.
    let force_utf8 = match lc_all {
        Some(_) => false,
        None => !lc_ctype
            .as_deref()
            .or(lang.as_deref())
            .is_some_and(is_utf8_tag),
    };
    if force_utf8 {
        out.retain(|(name, _)| name != "LC_CTYPE");
        out.push(("LC_CTYPE".to_string(), "C.UTF-8".to_string()));
    }
    out
}

/// Sends a UTF-8 locale on to the remote shell, mirroring the default
/// `SendEnv LANG LC_*` of an ssh client. Best-effort: servers lacking `AcceptEnv`
/// ignore it, so nothing changes in their behaviour.
async fn export_locale(channel: &russh::Channel<russh::client::Msg>) {
    // `vars_os` is used (and not `vars`) so that a non-UTF-8 variable elsewhere in the
    // environment cannot panic this session task; locale values are ASCII, so discarding
    // any entry that cannot be decoded is safe.
    let vars = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
    for (name, value) in utf8_env(vars) {
        let _ = channel.set_env(false, name, value).await;
    }
}

/// Opens a channel and asks for a remote PTY + shell (equivalent to `ssh -t`).
async fn start_shell(
    handle: &LinkChain,
    lends_agent: bool,
    cols: u16,
    rows: u16,
) -> Result<russh::Channel<russh::client::Msg>> {
    let channel = handle
        .channel_open_session()
        .await
        .context("open terminal channel")?;
    // It goes out ahead of the shell starting, so the shell inherits the locale.
    export_locale(&channel).await;
    // The same goes for `SSH_AUTH_SOCK`.
    if lends_agent {
        channel
            .agent_forward(false)
            .await
            .context("request agent forwarding")?;
    }
    // IUTF8 informs the line discipline of the server that input is UTF-8, which makes
    // multibyte (e.g. Cyrillic) editing work in canonical mode. Modes it does not know are ignored.
    channel
        .request_pty(
            false,
            "xterm-256color",
            cols as u32,
            rows as u32,
            0,
            0,
            &[(russh::Pty::IUTF8, 1)],
        )
        .await
        .context("request remote pty")?;
    channel
        .request_shell(false)
        .await
        .context("request remote shell")?;
    Ok(channel)
}

/// Owns the russh channel of a session and multiplexes I/O until close/EOF.
#[allow(clippy::too_many_arguments)] // additive raw-output sink is the 8th
async fn shell_task(
    id: ShellSessionId,
    host: HostEntry,
    cols: u16,
    rows: u16,
    parser: Arc<Mutex<vt100::Parser>>,
    mut ctrl_rx: mpsc::UnboundedReceiver<ShellCtl>,
    tx: mpsc::Sender<EngineEvent>,
    raw_output: Option<mpsc::Sender<(ShellSessionId, Vec<u8>)>>,
) {
    // Phase A/B: connect, authenticate — prompting for a password in the tab if
    // the keys are not accepted — and open the remote shell. Failures show up in
    // the status bar and tear the tab down through PtyExited.
    let mut prompt = InlineAsk {
        id,
        parser: &parser,
        tx: &tx,
        raw_output: raw_output.as_ref(),
        ctrl_rx: &mut ctrl_rx,
        size: (cols, rows),
        asked: false,
        closed: false,
    };
    // Checked a single time: the connection that accepts agent channels and the request
    // that invites them have to agree, even when the agent appears or vanishes mid-login.
    let lends_agent = lends_agent_to(&host);
    let connected = dial_for_shell(&host, PasswordPlan::Ask(&mut prompt), lends_agent).await;
    // Keys typed beyond a password prompt must not get to the new shell (a password
    // entered twice would be echoed there). If there was no prompt they are the
    // user's first command, and they stay queued.
    if prompt.asked {
        prompt.emit();
    }
    let ((cols, rows), closed) = (prompt.size, prompt.closed);
    if closed && connected.is_ok() {
        // Closed while at the prompt: a tab that is gone gets no shell.
        let _ = tx.send(EngineEvent::ShellClosed(id)).await;
        return;
    }
    let result = match connected {
        Ok(handle) => start_shell(&handle, lends_agent, cols, rows)
            .await
            .map(|ch| (handle, ch)),
        Err(e) => Err(e),
    };
    let (_handle, mut channel) = match result {
        Ok(pair) => pair,
        Err(e) => {
            // The tab is closed first: the frontend displays the last message once a tab
            // is gone, so the reason for the failure has to be the one that remains.
            let _ = tx.send(EngineEvent::ShellClosed(id)).await;
            // No error is needed for a tab closed at the password prompt.
            if !closed {
                let _ = tx.send(EngineEvent::Fault(format!("Terminal: {e}"))).await;
            }
            if let Some(path) = needs_passphrase(&e) {
                keyring::request_passphrase(&tx, &host.name, path).await;
            }
            return;
        }
    };

    // Phase C: the pump loop (the official russh interactive idiom). `wait` is the sole
    // &mut method, so one owning task can select over it and the control
    // receiver at once, with no aliasing.
    loop {
        tokio::select! {
            msg = channel.wait() => match msg {
                // In a real terminal stdout and remote stderr are both rendered.
                Some(ChannelMsg::Data { data })
                | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    feed_screen(&parser, &data);
                    let _ = tx.send(EngineEvent::ShellOutput(id)).await;
                    // Optional tap: copy the raw bytes to the frontend channel if
                    // one has been configured.
                    if let Some(raw) = &raw_output {
                        let _ = raw.send((id, data.to_vec())).await;
                    }
                }
                Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                _ => {} // ExitStatus etc.: skip them and wait for Close.
            },
            cmd = ctrl_rx.recv() => match cmd {
                Some(ShellCtl::Input(bytes)) => {
                    let _ = channel.data(&bytes[..]).await;
                }
                Some(ShellCtl::Resize { cols, rows }) => {
                    let _ = channel.window_change(cols as u32, rows as u32, 0, 0).await;
                }
                Some(ShellCtl::Close) | None => break,
            },
        }
    }

    let _ = channel.eof().await;
    let _ = tx.send(EngineEvent::ShellClosed(id)).await;
    // _handle is dropped here → russh then closes the TCP connection.
}

/// Prompts for the login password within the tab, as ssh(1) does: the prompt is
/// drawn as terminal output, and keystrokes are read without echo up to
/// Enter. Nothing typed at this point gets to the server as shell input.
struct InlineAsk<'a> {
    id: ShellSessionId,
    parser: &'a Arc<Mutex<vt100::Parser>>,
    tx: &'a mpsc::Sender<EngineEvent>,
    raw_output: Option<&'a mpsc::Sender<(ShellSessionId, Vec<u8>)>>,
    ctrl_rx: &'a mut mpsc::UnboundedReceiver<ShellCtl>,
    /// Most recent window size, used for the shell that opens after the login finishes.
    size: (u16, u16),
    /// A password prompt has been displayed.
    asked: bool,
    /// The tab got closed at the prompt.
    closed: bool,
}

impl InlineAsk<'_> {
    /// Discards keystrokes typed in advance, like ssh(1) does around a password
    /// prompt, while a resize and a close are kept.
    fn emit(&mut self) {
        while let Ok(ctrl) = self.ctrl_rx.try_recv() {
            match ctrl {
                ShellCtl::Input(_) => {}
                ShellCtl::Resize { cols, rows } => self.size = (cols, rows),
                ShellCtl::Close => self.closed = true,
            }
        }
    }

    async fn write_text(&self, text: &str) {
        feed_screen(self.parser, text.as_bytes());
        let _ = self.tx.send(EngineEvent::ShellOutput(self.id)).await;
        if let Some(raw) = self.raw_output {
            let _ = raw.send((self.id, text.as_bytes().to_vec())).await;
        }
    }
}

#[async_trait]
impl<'a> SecretSource for InlineAsk<'a> {
    async fn request(&mut self, prompt: AskRequest<'_>) -> Result<String, Unanswered> {
        self.asked = true;
        self.emit();
        if self.closed {
            return Err(Unanswered::Cancelled);
        }
        if prompt.retry {
            self.write_text("Permission denied, please try again.\r\n")
                .await;
        } else if let Some(key) = prompt.new_host_key {
            // For a server met for the first time on this connection: its key is shown
            // before the password is sent to it.
            self.write_text(&format!("New host key recorded: {key}\r\n"))
                .await;
        }
        self.write_text(&format!("{}'s password: ", prompt.login))
            .await;
        let mut line = SecretLine::default();
        let typed = loop {
            match self.ctrl_rx.recv().await {
                Some(ShellCtl::Input(bytes)) => {
                    if let Some(typed) = line.push_key(&bytes) {
                        break typed;
                    }
                }
                Some(ShellCtl::Resize { cols, rows }) => self.size = (cols, rows),
                Some(ShellCtl::Close) | None => {
                    self.closed = true;
                    return Err(Unanswered::Cancelled);
                }
            }
        };
        self.write_text("\r\n").await;
        typed.ok_or(Unanswered::Cancelled)
    }
}

/// A password that is being typed at the inline prompt.
#[derive(Default)]
struct SecretLine {
    bytes: Vec<u8>,
    escape: EscState,
}

/// The position of the prompt within a terminal escape sequence (arrow keys, function
/// keys, paste markers), all of which are dropped.
#[derive(Default, Clone, Copy)]
enum EscState {
    #[default]
    None,
    Started,
    Sequence,
}

impl SecretLine {
    /// Consumes keystrokes. It yields `Some` when the line is complete: the password on
    /// Enter, `None` on Ctrl+C (or Ctrl+D on an empty line). Input following Enter is
    /// dropped and never forwarded.
    fn push_key(&mut self, input: &[u8]) -> Option<Option<String>> {
        for &byte in input {
            match self.escape {
                EscState::Started if matches!(byte, b'[' | b'O') => {
                    self.escape = EscState::Sequence;
                    continue;
                }
                // An Esc on its own: discard it and keep whatever follows.
                EscState::Started => self.escape = EscState::None,
                // Parameters and intermediates span 0x20..=0x3f; the final byte terminates it.
                EscState::Sequence => {
                    if !(0x20..=0x3f).contains(&byte) {
                        self.escape = EscState::None;
                    }
                    continue;
                }
                EscState::None => {}
            }
            match byte {
                0x1b => self.escape = EscState::Started,
                b'\r' | b'\n' => {
                    return Some(Some(String::from_utf8_lossy(&self.bytes).into_owned()));
                }
                0x03 => return Some(None),
                0x04 if self.bytes.is_empty() => return Some(None),
                0x15 => self.bytes.clear(),
                // A single character, rather than a single byte.
                0x08 | 0x7f => {
                    while let Some(last) = self.bytes.pop() {
                        if last & 0xc0 != 0x80 {
                            break;
                        }
                    }
                }
                byte if byte < 0x20 => {}
                byte => self.bytes.push(byte),
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// PtyManager (the manager of terminal sessions)
// ---------------------------------------------------------------------------

/// Manager of every active terminal session.
///
/// The frontend keeps it outside its shared state, in order to avoid reference cycles.
/// Dropping `ShellRegistry`, or calling [`ShellRegistry::shutdown`], closes all
/// the sessions gracefully.
#[derive(Debug)]
pub struct ShellRegistry {
    sessions: Vec<ShellHandle>,
    next_id: u64,
    /// Raw-output tap, optional. If set, every session task also sends each data
    /// chunk here, labelled with its [`SessionId`], in addition to feeding the parser and
    /// sending the `ShellOutput` nudge.
    raw_output: Option<mpsc::Sender<(ShellSessionId, Vec<u8>)>>,
}

impl ShellRegistry {
    /// Makes an empty manager that has no raw-output tap.
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            next_id: 1,
            raw_output: None,
        }
    }

    /// Makes an empty manager that additionally copies the raw bytes of every session into
    /// `raw_output`, keyed by [`SessionId`] (the terminal tap). The sessions and the id
    /// space match [`ShellRegistry::new`]; the extra sink is the only difference.
    pub fn with_byte_tap(raw_output: mpsc::Sender<(ShellSessionId, Vec<u8>)>) -> Self {
        Self {
            sessions: Vec::new(),
            next_id: 1,
            raw_output: Some(raw_output),
        }
    }

    /// Opens a terminal tab for `host` and gives back the [`SessionId`] assigned to it.
    ///
    /// It returns right away; the connection proceeds in a background task. Errors in
    /// connecting or authenticating come up afterwards through `EngineEvent::Error`
    /// + `ShellClosed`.
    ///
    /// # Errors
    /// For now it cannot fail, but it remains fallible so that the error handling of the
    /// caller (and the public API) stays as it was.
    pub fn spawn(
        &mut self,
        host: &HostEntry,
        cols: u16,
        rows: u16,
        tx: mpsc::Sender<EngineEvent>,
    ) -> Result<ShellSessionId> {
        let id = self.next_id;
        self.next_id += 1;
        let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 1000)));
        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        tokio::spawn(shell_task(
            id,
            host.clone(),
            cols,
            rows,
            Arc::clone(&parser),
            ctrl_rx,
            tx,
            self.raw_output.clone(),
        ));
        self.sessions.push(ShellHandle {
            id,
            parser,
            ctrl_tx,
        });
        tracing::info!("terminal session {} opened for host '{}'", id, host.name);
        Ok(id)
    }

    /// Sends raw bytes to the session identified by `id`. An unknown id does nothing.
    ///
    /// # Errors
    /// In practice it cannot fail; a dropped task is treated like a closed session and
    /// ignored.
    pub fn send_input(&mut self, id: ShellSessionId, data: &[u8]) -> Result<()> {
        if let Some(s) = self.sessions.iter().find(|s| s.id == id) {
            let _ = s.ctrl_tx.send(ShellCtl::Input(data.to_vec()));
        }
        Ok(())
    }

    /// Passes a resize on to the session identified by `id`. Nothing happens if the id
    /// is not found.
    ///
    /// Resizing the vt100 parser is up to the app layer; the task only forwards a
    /// `window_change` request to the server.
    ///
    /// # Errors
    /// It cannot fail; it stays fallible so the public signature is preserved.
    pub fn set_size(&mut self, id: ShellSessionId, cols: u16, rows: u16) -> Result<()> {
        if let Some(s) = self.sessions.iter().find(|s| s.id == id) {
            let _ = s.ctrl_tx.send(ShellCtl::Resize { cols, rows });
        }
        Ok(())
    }

    /// Closes the session having the given `id` and removes it.
    pub fn terminate(&mut self, id: ShellSessionId) {
        if let Some(pos) = self.sessions.iter().position(|s| s.id == id) {
            let s = self.sessions.remove(pos);
            let _ = s.ctrl_tx.send(ShellCtl::Close);
            tracing::info!("terminal session {} closed", id);
        }
    }

    /// Shuts down every session in a graceful way.
    pub fn terminate_all(self) {
        for s in self.sessions {
            let _ = s.ctrl_tx.send(ShellCtl::Close);
        }
        // As a fallback, dropping each ctrl_tx ends its task too.
    }

    /// Gives the parser `Arc` of the session with the given `id`, when there is one.
    pub fn screen_for(&self, id: ShellSessionId) -> Option<Arc<Mutex<vt100::Parser>>> {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| Arc::clone(&s.parser))
    }
}

impl Default for ShellRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(chunks: &[&[u8]]) -> Option<Option<String>> {
        let mut line = SecretLine::default();
        chunks.iter().find_map(|chunk| line.push_key(chunk))
    }

    #[test]
    fn case_password_is_whatever_was_typed_before_enter() {
        assert_eq!(
            typed(&[b"se", b"cret\r"]),
            Some(Some(String::from("secret")))
        );
        assert_eq!(typed(&[b"secret\n"]), Some(Some(String::from("secret"))));
        assert_eq!(typed(&[b"\r"]), Some(Some(String::new())));
        assert_eq!(typed(&[b"secret"]), None, "not done before Enter");
    }

    #[test]
    fn case_prompt_edits_like_a_line() {
        assert_eq!(
            typed(&["pässw\x7fword\r".as_bytes()]),
            Some(Some(String::from("pässword")))
        );
        assert_eq!(
            typed(&["pä\x7f\x7fx\r".as_bytes()]),
            Some(Some(String::from("x"))),
            "backspace removes a whole character"
        );
        assert_eq!(
            typed(&[b"wrong\x15right\r"]),
            Some(Some(String::from("right")))
        );
    }

    #[test]
    fn verifies_escape_sequences_are_not_part_of_the_password() {
        // Arrow keys, one SS3 function key and bracketed-paste markers.
        let keys: &[u8] = b"\x1b[Ase\x1bOPcr\x1b[1;5Det\x1b[200~!\x1b[201~\r";
        assert_eq!(typed(&[keys]), Some(Some(String::from("secret!"))));
    }

    #[test]
    fn case_lone_escape_keeps_the_next_key() {
        assert_eq!(
            typed(&[b"\x1bsecret\r"]),
            Some(Some(String::from("secret")))
        );
    }

    #[test]
    fn verifies_ctrl_c_or_ctrl_d_on_an_empty_line_cancels() {
        assert_eq!(typed(&[b"secr\x03"]), Some(None));
        assert_eq!(typed(&[b"\x04"]), Some(None));
        assert_eq!(typed(&[b"a\x04b\r"]), Some(Some(String::from("ab"))));
    }

    #[test]
    fn verifies_nothing_after_enter_is_kept() {
        let mut line = SecretLine::default();
        assert_eq!(
            line.push_key(b"secret\rls -la\r"),
            Some(Some(String::from("secret")))
        );
    }

    fn detached_sender() -> mpsc::Sender<EngineEvent> {
        mpsc::channel(1).0
    }

    #[test]
    fn verifies_default_construction_has_no_raw_tap() {
        // There is no sink unless a caller opts in through `with_byte_tap`.
        assert!(ShellRegistry::new().raw_output.is_none());
        assert!(ShellRegistry::default().raw_output.is_none());
    }

    #[test]
    fn verifies_with_raw_output_installs_the_tap() {
        let (raw_tx, _raw_rx) = mpsc::channel::<(ShellSessionId, Vec<u8>)>(1);
        assert!(ShellRegistry::with_byte_tap(raw_tx).raw_output.is_some());
    }

    #[tokio::test]
    async fn verifies_open_assigns_incrementing_ids() {
        let mut mgr = ShellRegistry::new();
        let host = HostEntry::default();
        let a = mgr.spawn(&host, 80, 24, detached_sender()).unwrap();
        let b = mgr.spawn(&host, 80, 24, detached_sender()).unwrap();
        assert_eq!((a, b), (1, 2));
        assert_eq!(mgr.sessions.len(), 2);
    }

    #[tokio::test]
    async fn verifies_close_removes_only_the_target() {
        let mut mgr = ShellRegistry::new();
        let host = HostEntry::default();
        let a = mgr.spawn(&host, 80, 24, detached_sender()).unwrap();
        let b = mgr.spawn(&host, 80, 24, detached_sender()).unwrap();
        mgr.terminate(a);
        assert_eq!(mgr.sessions.len(), 1);
        assert_eq!(mgr.sessions[0].id, b);
    }

    #[tokio::test]
    async fn verifies_write_and_resize_unknown_id_are_noops() {
        let mut mgr = ShellRegistry::new();
        assert!(mgr.send_input(999, b"x").is_ok());
        assert!(mgr.set_size(999, 80, 24).is_ok());
    }

    #[tokio::test]
    async fn verifies_parser_for_returns_open_session_only() {
        let mut mgr = ShellRegistry::new();
        let id = mgr
            .spawn(&HostEntry::default(), 80, 24, detached_sender())
            .unwrap();
        assert!(mgr.screen_for(id).is_some());
        assert!(mgr.screen_for(id + 1).is_none());
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn verifies_is_utf8_locale_recognizes_common_forms() {
        assert!(is_utf8_tag("en_US.UTF-8"));
        assert!(is_utf8_tag("ru_RU.utf8"));
        assert!(is_utf8_tag("de_DE.UTF-8@euro"));
        assert!(!is_utf8_tag("C"));
        assert!(!is_utf8_tag("POSIX"));
        assert!(!is_utf8_tag("en_US.ISO8859-1"));
    }

    #[test]
    fn verifies_locale_env_defaults_ctype_to_utf8_when_no_locale_env() {
        // Even a process without any locale env (e.g. a GUI launched from Finder)
        // has a UTF-8 character type forwarded.
        let got = utf8_env(env(&[("PATH", "/bin"), ("HOME", "/root")]));
        assert_eq!(got, env(&[("LC_CTYPE", "C.UTF-8")]));
    }

    #[test]
    fn verifies_locale_env_forces_utf8_when_lang_is_not_utf8() {
        let got = utf8_env(env(&[("LANG", "C")]));
        assert!(got.contains(&("LANG".into(), "C".into())));
        assert!(got.contains(&("LC_CTYPE".into(), "C.UTF-8".into())));
    }

    #[test]
    fn verifies_locale_env_keeps_a_utf8_lang_and_adds_no_fallback() {
        // Regression guard: a UTF-8 LANG that works must not be overwritten with a
        // C.UTF-8 which the server might lack.
        let got = utf8_env(env(&[
            ("LANG", "ru_RU.UTF-8"),
            ("LC_MESSAGES", "ru_RU.UTF-8"),
        ]));
        assert!(got.contains(&("LANG".into(), "ru_RU.UTF-8".into())));
        assert!(got.iter().all(|(k, _)| k != "LC_CTYPE"));
    }

    #[test]
    fn verifies_locale_env_replaces_a_non_utf8_ctype_without_duplicating() {
        let got = utf8_env(env(&[("LC_CTYPE", "C")]));
        assert_eq!(got, env(&[("LC_CTYPE", "C.UTF-8")]));
    }

    #[test]
    fn verifies_locale_env_respects_an_explicit_utf8_ctype() {
        let got = utf8_env(env(&[("LC_CTYPE", "ru_RU.UTF-8")]));
        assert_eq!(got, env(&[("LC_CTYPE", "ru_RU.UTF-8")]));
    }

    #[test]
    fn verifies_locale_env_respects_lc_all() {
        // LC_ALL takes precedence over every category, so the explicit choice is left as is.
        let got = utf8_env(env(&[("LC_ALL", "C")]));
        assert_eq!(got, env(&[("LC_ALL", "C")]));
    }
}
