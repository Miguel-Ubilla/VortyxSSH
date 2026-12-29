//! Exchanges for password and keyboard-interactive authentication.

use std::future::Future;
use std::time::Duration;

use russh::client::Handle;
use tokio::sync::watch;
use tokio::time;

// ---------------------------------------------------------------------------
// Implementation of the russh Handler
// ---------------------------------------------------------------------------

use super::*;

/// Login through the password method: `Some(verdict)`, or `None` if no verdict exists —
/// the connection dropped or the server was too slow, and it is never reused.
pub(super) async fn try_password(
    handle: &mut Handle<TrustHandler>,
    user: &str,
    password: &str,
) -> Option<bool> {
    // We owe no reply here, so it is safe to stop waiting.
    match time::timeout(LOGIN_TIMEOUT, handle.authenticate_password(user, password)).await {
        Ok(Ok(result)) if result.success() => Some(true),
        Ok(Ok(_)) if !handle.is_closed() => Some(false),
        _ => None,
    }
}

/// Number of server prompt rounds that a single keyboard-interactive login can use.
pub(super) const CHALLENGE_ROUNDS: usize = 4;

/// Time allowed for each keyboard-interactive reply; with a wrong password,
/// PAM stalls for a few seconds.
pub(super) const CHALLENGE_DEADLINE: Duration = Duration::from_secs(20);

/// The result of a keyboard-interactive login.
pub(super) enum ChallengeOutcome {
    Accepted,
    /// The password was sent to the server, which did not accept it.
    Refused,
    /// The server lacks keyboard-interactive, or offers it in a form the
    /// password cannot answer.
    NotOffered,
    /// The server requested a one-time code instead of a password.
    WantsCode,
    /// It did not end cleanly (timeout, the session died): the connection is not reused.
    Broken,
}

/// Keyboard-interactive login that answers the password prompt with `password`,
/// over a connection where it is the first method. It runs in a task owning the
/// connection, so a caller that gives up merely detaches. The connection is
/// handed back unless it broke.
pub(super) async fn challenge_login(
    conn: Reached,
    user: &str,
    password: &str,
) -> (Option<Reached>, ChallengeOutcome) {
    let (user, password) = (user.to_string(), password.to_string());
    tokio::spawn(async move {
        let mut conn = conn;
        match challenge_round(&mut conn, &user, &password).await {
            ChallengeOutcome::Broken => {
                drop_quietly(conn.handle).await;
                (None, ChallengeOutcome::Broken)
            }
            outcome => (Some(conn), outcome),
        }
    })
    .await
    .unwrap_or((None, ChallengeOutcome::Broken))
}

pub(super) async fn challenge_round(
    conn: &mut Reached,
    user: &str,
    password: &str,
) -> ChallengeOutcome {
    use russh::client::KeyboardInteractiveAuthResponse as Reply;

    let Reached { handle, link, .. } = conn;
    let mut password = Some(password);
    let mut saw_code_prompt = false;
    let mut reply = challenge_wait(
        &mut link.ended,
        handle.authenticate_keyboard_interactive_start(user, None),
    )
    .await;
    for round in 0.. {
        let prompts = match reply {
            Some(Ok(Reply::Success)) => return ChallengeOutcome::Accepted,
            Some(Ok(Reply::Failure { .. })) if saw_code_prompt => {
                return ChallengeOutcome::WantsCode;
            }
            // It counts as refused only when the password was sent; prompts that it could
            // not answer (a user name, several fields) amount to no offer at all.
            Some(Ok(Reply::Failure { .. })) if password.is_none() => {
                return ChallengeOutcome::Refused;
            }
            Some(Ok(Reply::Failure { .. })) => return ChallengeOutcome::NotOffered,
            Some(Ok(Reply::InfoRequest { prompts, .. })) if round <= CHALLENGE_ROUNDS => prompts,
            _ => return ChallengeOutcome::Broken,
        };
        // An answer is always given: russh waits for it and swallows everything
        // else in the meantime. Beyond the round cap, no answers whatsoever are sent,
        // which makes the server give up.
        let answers = if round < CHALLENGE_ROUNDS {
            challenge_replies(&prompts, &mut password, &mut saw_code_prompt)
        } else {
            Vec::new()
        };
        reply = challenge_wait(
            &mut link.ended,
            handle.authenticate_keyboard_interactive_respond(answers),
        )
        .await;
    }
    ChallengeOutcome::Broken
}

/// One keyboard-interactive step, abandoned after [`CHALLENGE_DEADLINE`] or the moment
/// the session ends.
pub(super) async fn challenge_wait<T>(
    ended: &mut watch::Receiver<()>,
    step: impl Future<Output = Result<T, russh::Error>>,
) -> Option<Result<T, russh::Error>> {
    tokio::select! {
        reply = time::timeout(CHALLENGE_DEADLINE, step) => reply.ok(),
        _ = ended.changed() => None,
    }
}

/// Discards a connection that might have a server prompt waiting on us, first
/// answering it with a blank; a prompt that comes in later finds nobody to give it to
/// and ends the session.
pub(super) async fn drop_quietly(mut handle: Handle<TrustHandler>) {
    let _ = time::timeout(
        Duration::ZERO,
        handle.authenticate_keyboard_interactive_respond(Vec::new()),
    )
    .await;
}

/// Replies for one round of keyboard-interactive prompts: the password is sent, a single
/// time, to a lone hidden prompt; everything else (a visible question, several fields)
/// receives blanks, which the server will reject. A prompt for a one-time code also
/// also gets a blank — the password must not reach a 2FA service — and the fact is flagged
/// through `needs_code`.
pub(super) fn challenge_replies(
    prompts: &[russh::client::Prompt],
    password: &mut Option<&str>,
    needs_code: &mut bool,
) -> Vec<String> {
    match prompts {
        [only] if !only.echo && wants_code(&only.prompt) => {
            *needs_code = true;
            vec![String::new()]
        }
        [only] if !only.echo => vec![password.take().unwrap_or_default().to_string()],
        _ => vec![String::new(); prompts.len()],
    }
}

/// Tells whether a prompt requests a one-time code instead of the password. It is a deny
/// list, so "Password:" in any language still receives the password. Only whole words
/// count, and nothing from a `user@host` (OpenSSH prepends one): a user or
/// host name gives no clue.
pub(super) fn wants_code(prompt: &str) -> bool {
    let prompt = prompt.to_lowercase();
    let words: Vec<&str> = prompt
        .split_whitespace()
        .filter(|chunk| !chunk.contains('@'))
        .flat_map(|chunk| chunk.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(2).any(|pair| pair == ["one", "time"])
        || words.iter().any(|word| {
            matches!(
                *word,
                "code" | "token" | "otp" | "passcode" | "2fa" | "yubikey" | "duo" | "pin"
            ) || word.starts_with("verif")
        })
}
