//! Login passwords entered at a prompt.
//!
//! A password lives solely in process memory — it is never written to disk — and is
//! kept only after a server has accepted it. Its key is the login it was typed for:
//! user, host, port and the bastions along the route, so it is never offered to a
//! different server that has the same address behind another bastion.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot, watch};

use crate::notices::EngineEvent;

#[derive(Default)]
struct Vault {
    /// Passwords that a server accepted, indexed by login key.
    accepted: HashMap<String, String>,
    /// Number of times the password of each login has been remembered.
    generations: HashMap<String, u64>,
    /// The way each login's password is sent, known once a server has revealed it.
    methods: HashMap<String, LoginMethod>,
    /// Prompts still awaiting an answer, indexed by request id.
    pending: HashMap<u64, oneshot::Sender<Option<String>>>,
    last_request: u64,
}

/// The manner in which a server accepts the login password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginMethod {
    /// Through the `password` method.
    Password,
    /// Keyboard-interactive, replying to its password prompt.
    KeyboardInteractive,
}

/// Time a prompt waits for the user before the login gives up. Nothing
/// else would finish it should the frontend lose the prompt (a reloaded page).
const ASK_DEADLINE: Duration = Duration::from_secs(300);

fn vault() -> MutexGuard<'static, Vault> {
    static VAULT: OnceLock<Mutex<Vault>> = OnceLock::new();
    VAULT
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Signalled each time a password is accepted, letting a connection that is waiting
/// for one try again.
fn accepted_beacon() -> &'static watch::Sender<()> {
    static ACCEPTED_COUNTS: OnceLock<watch::Sender<()>> = OnceLock::new();
    ACCEPTED_COUNTS.get_or_init(|| watch::channel(()).0)
}

/// Password that a server accepted for `key` during this session.
pub(crate) fn recall(key: &str) -> Option<String> {
    vault().accepted.get(key).cloned()
}

/// Stores `password` for `key`; to be called solely after the server accepted it.
pub(crate) fn stash(key: &str, password: &str) {
    {
        let mut state = vault();
        state.accepted.insert(key.to_string(), password.to_string());
        *state.generations.entry(key.to_string()).or_default() += 1;
    }
    accepted_beacon().send_replace(());
}

fn epoch_of(key: &str) -> u64 {
    vault().generations.get(key).copied().unwrap_or_default()
}

/// Drops `password` for `key` once the server has rejected it. A newer one
/// stored in the meantime is kept.
pub(crate) fn discard(key: &str, password: &str) {
    let mut state = vault();
    if state.accepted.get(key).map(String::as_str) == Some(password) {
        state.accepted.remove(key);
    }
}

/// The way `key`'s server accepts a password, provided a login has revealed it.
pub(crate) fn login_style(key: &str) -> Option<LoginMethod> {
    vault().methods.get(key).copied()
}

/// Saves the way `key`'s server accepts a password.
pub(crate) fn note_method(key: &str, method: LoginMethod) {
    vault().methods.insert(key.to_string(), method);
}

/// Completes when a password gets remembered for `key` from this point on. One already
/// held did not let the caller in (it was withheld because of a new host key),
/// so waking up for it would just redial into the very same failure.
pub(crate) async fn stashed(key: &str) {
    let mut rx = accepted_beacon().subscribe();
    let seen = epoch_of(key);
    while epoch_of(key) == seen || recall(key).is_none() {
        // The sender sits in a static and is never dropped.
        let _ = rx.changed().await;
    }
}

/// A reply that has no prompt to be delivered to.
#[derive(Debug, Error)]
pub enum SecretError {
    /// The request has already been answered, or its connection stopped waiting.
    #[error("no login is waiting for this password")]
    NotRequested,
}

/// Replies to the prompt `request_id` of a [`EngineEvent::PasswordRequired`]:
/// `Some(password)` to attempt it, `None` to cancel the login.
///
/// # Errors
/// [`SecretError::NotRequested`] if no connection is waiting on that request.
pub fn deliver_answer(request_id: u64, password: Option<String>) -> Result<(), SecretError> {
    let reply = vault()
        .pending
        .remove(&request_id)
        .ok_or(SecretError::NotRequested)?;
    reply.send(password).map_err(|_| SecretError::NotRequested)
}

/// Contents displayed by a password prompt.
pub(crate) struct AskRequest<'a> {
    /// `user@host` of the server that is asking.
    pub login: &'a str,
    /// The earlier password for it was rejected.
    pub retry: bool,
    /// Fingerprint of the server's host key if this connection is the first
    /// one to see it, letting the user verify it before typing.
    pub new_host_key: Option<&'a str>,
}

/// Reason a prompt yielded no password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unanswered {
    Cancelled,
    /// No answer came within [`ASK_DEADLINE`].
    TimedOut,
}

/// Requests a login password from the user while a connection is authenticating.
#[async_trait]
// Prior to 0.1.92, async_trait puts `#[must_use]` on the boxed future two times;
// clippy 1.99 warns about it, while older clippy has never heard of the lint.
#[allow(unknown_lints, clippy::double_must_use)]
pub(crate) trait SecretSource: Send {
    async fn request(&mut self, prompt: AskRequest<'_>) -> Result<String, Unanswered>;
}

/// Asks by way of the frontends: emits [`EngineEvent::PasswordRequired`] and then
/// waits on [`deliver_answer`].
#[derive(Debug)]
pub struct SecretAsker {
    tx: mpsc::Sender<EngineEvent>,
    host_name: String,
}

impl SecretAsker {
    /// Builds a prompter for connections to `host_name`, reporting through `tx`.
    pub fn new(tx: mpsc::Sender<EngineEvent>, host_name: impl Into<String>) -> Self {
        Self {
            tx,
            host_name: host_name.into(),
        }
    }
}

#[async_trait]
impl SecretSource for SecretAsker {
    async fn request(&mut self, prompt: AskRequest<'_>) -> Result<String, Unanswered> {
        let (reply, answer) = oneshot::channel();
        let request_id = {
            let mut state = vault();
            state.last_request += 1;
            let id = state.last_request;
            state.pending.insert(id, reply);
            id
        };
        let _pending = PendingAsk(request_id);
        let asked = self
            .tx
            .send(EngineEvent::SecretNeeded {
                request_id,
                host_name: self.host_name.clone(),
                login: prompt.login.to_string(),
                retry: prompt.retry,
                new_host_key: prompt.new_host_key.map(str::to_string),
            })
            .await;
        if asked.is_err() {
            return Err(Unanswered::Cancelled);
        }
        // A late answer to an expired prompt fails with NotRequested, upon which
        // frontends report it and close the prompt.
        match tokio::time::timeout(ASK_DEADLINE, answer).await {
            Ok(Ok(Some(password))) => Ok(password),
            Ok(_) => Err(Unanswered::Cancelled),
            Err(_) => Err(Unanswered::TimedOut),
        }
    }
}

/// A prompt that is waiting for its answer; it is removed from the list once the login
/// stops waiting, so a late answer is rejected.
struct PendingAsk(u64);

impl Drop for PendingAsk {
    fn drop(&mut self) {
        vault().pending.remove(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(retry: bool) -> AskRequest<'static> {
        AskRequest {
            login: "root@10.0.0.1",
            retry,
            new_host_key: None,
        }
    }

    async fn asked(rx: &mut mpsc::Receiver<EngineEvent>) -> u64 {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Some(EngineEvent::SecretNeeded { request_id, .. })) => request_id,
            other => panic!("expected a prompt, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn case_answer_reaches_the_connection_that_asked() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut prompter = SecretAsker::new(tx, "web-1");
        let asking = tokio::spawn(async move { prompter.request(prompt(false)).await });

        let id = asked(&mut rx).await;
        deliver_answer(id, Some(String::from("secret"))).expect("answer");
        assert_eq!(asking.await.expect("ran").as_deref(), Ok("secret"));
        assert!(matches!(
            deliver_answer(id, None),
            Err(SecretError::NotRequested)
        ));
    }

    #[tokio::test]
    async fn case_cancel_ends_the_login() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut prompter = SecretAsker::new(tx, "web-1");
        let asking = tokio::spawn(async move { prompter.request(prompt(true)).await });

        let id = asked(&mut rx).await;
        deliver_answer(id, None).expect("cancel");
        assert_eq!(asking.await.expect("ran"), Err(Unanswered::Cancelled));
    }

    #[tokio::test]
    async fn case_login_that_stops_waiting_refuses_a_late_answer() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut prompter = SecretAsker::new(tx, "web-1");
        let asking = tokio::spawn(async move { prompter.request(prompt(false)).await });

        let id = asked(&mut rx).await;
        asking.abort();
        let _ = asking.await;
        assert!(matches!(
            deliver_answer(id, Some(String::from("late"))),
            Err(SecretError::NotRequested)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn case_unanswered_prompt_gives_up() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut prompter = SecretAsker::new(tx, "web-1");
        let asking = tokio::spawn(async move { prompter.request(prompt(false)).await });

        let id = asked(&mut rx).await;
        tokio::time::advance(ASK_DEADLINE + Duration::from_secs(1)).await;
        assert_eq!(asking.await.expect("ran"), Err(Unanswered::TimedOut));
        assert!(matches!(
            deliver_answer(id, None),
            Err(SecretError::NotRequested)
        ));
    }

    #[tokio::test]
    async fn case_password_already_held_does_not_wake_a_waiter() {
        let key = "held@10.6.6.6:22";
        stash(key, "secret");
        let waiter = tokio::spawn(async move { stashed(key).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !waiter.is_finished(),
            "only a newly typed password wakes it"
        );
        stash(key, "newer");
        tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .expect("the waiter wakes")
            .expect("the waiter ran");
    }

    #[tokio::test]
    async fn case_waiter_wakes_when_its_login_is_remembered() {
        let key = "waiter@10.9.9.9:22";
        let waiter = tokio::spawn(async move { stashed(key).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished());

        stash("someone-else@10.9.9.9:22", "x");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished(), "another login does not wake it");

        stash(key, "secret");
        tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .expect("the waiter wakes")
            .expect("the waiter ran");
    }

    #[test]
    fn case_method_a_login_takes_is_remembered() {
        let key = "method@10.7.7.7:22";
        assert_eq!(login_style(key), None);
        note_method(key, LoginMethod::KeyboardInteractive);
        assert_eq!(login_style(key), Some(LoginMethod::KeyboardInteractive));
    }

    #[test]
    fn case_refused_password_is_forgotten_but_a_newer_one_stays() {
        let key = "forget@10.8.8.8:22";
        stash(key, "old");
        discard(key, "old");
        assert_eq!(recall(key), None);

        stash(key, "new");
        discard(key, "old");
        assert_eq!(recall(key).as_deref(), Some("new"));
    }
}
