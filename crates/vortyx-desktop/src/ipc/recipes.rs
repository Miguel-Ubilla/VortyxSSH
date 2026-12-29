//! Snippet CRUD + execution. CRUD goes through the shared `snippets.toml`
//! (`read_recipes`/`write_recipes`); execute resolves the snippet and the hosts, replaces
//! only the declared params, then runs the command on every host over a fresh SSH session
//! and emits one `snippet-result` per host.

use std::collections::{HashMap, HashSet};

use tauri::{AppHandle, State};
use tauri_specta::Event;

use vortyx_engine::config::recipes::{Recipe, read_recipes, write_recipes};
use vortyx_engine::ssh::entry::HostEntry;
use vortyx_engine::ssh::remote::RemoteSession;

use crate::fault::IpcFailure;
use crate::payloads::RecipePayload;
use crate::runtime::AppRuntime;
use crate::signals;

/// Lists the saved snippets from the shared `snippets.toml`.
#[tauri::command]
#[specta::specta]
pub async fn list_recipes() -> Result<Vec<RecipePayload>, IpcFailure> {
    let snippets = load_recipes().await?;
    Ok(snippets.iter().map(RecipePayload::from).collect())
}

/// Upserts a snippet by name and persists the full list. A new name is appended; an
/// existing name is replaced in place (an in-place edit). A rename is a frontend
/// delete-old + save-new, as the contract keys snippets on `name`.
#[tauri::command]
#[specta::specta]
pub async fn store_recipe(snippet: RecipePayload) -> Result<(), IpcFailure> {
    save_recipes(move |snippets| {
        let incoming: Recipe = snippet.into();
        match snippets.iter_mut().find(|s| s.name == incoming.name) {
            Some(slot) => *slot = incoming,
            None => snippets.push(incoming),
        }
    })
    .await
}

/// Deletes the snippet called `name` and persists. A missing name is a successful no-op —
/// the desired end state (absent) already holds.
#[tauri::command]
#[specta::specta]
pub async fn drop_recipe(name: String) -> Result<(), IpcFailure> {
    save_recipes(move |snippets| snippets.retain(|s| s.name != name)).await
}

/// Executes a snippet on one or several hosts. Inserts the supplied values into the
/// declared placeholders, then fires one task per host that runs the command over a fresh
/// SSH session and emits a `snippet-result`. Fire-and-forget: results come back as events,
/// mirroring the model of the core itself.
#[tauri::command]
#[specta::specta]
pub async fn run_recipe(
    app: AppHandle,
    state: State<'_, AppRuntime>,
    snippet_name: String,
    host_names: Vec<String>,
    params: HashMap<String, String>,
) -> Result<(), IpcFailure> {
    let snippet = load_recipes()
        .await?
        .into_iter()
        .find(|s| s.name == snippet_name)
        .ok_or_else(|| IpcFailure {
            message: format!("snippet '{snippet_name}' not found"),
        })?;

    let command = fill_placeholders(&snippet.command, snippet.params.as_deref(), &params);

    // Resolve the full host records here; secret material stays on the backend side.
    let hosts = state.entries_named(&host_names);
    if hosts.is_empty() {
        return Err(IpcFailure {
            message: "no matching hosts to execute on".to_string(),
        });
    }

    for host in hosts {
        let app = app.clone();
        let command = command.clone();
        let snippet_name = snippet_name.clone();
        tauri::async_runtime::spawn(async move {
            let (ok, output) = match exec_on_host(&host, &command).await {
                Ok(stdout) => (true, stdout),
                Err(message) => (false, message),
            };
            let _ = signals::RecipeOutcome {
                host_name: host.name,
                snippet_name,
                ok,
                output,
            }
            .emit(&app);
        });
    }
    Ok(())
}

/// Loads the snippet list away from the async worker (parsing is blocking I/O).
async fn load_recipes() -> Result<Vec<Recipe>, IpcFailure> {
    tauri::async_runtime::spawn_blocking(read_recipes)
        .await
        .map_err(|e| IpcFailure {
            message: format!("snippet load task failed: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })
}

/// Loads the list, applies `mutate`, and writes it back atomically away from the async worker.
async fn save_recipes(
    mutate: impl FnOnce(&mut Vec<Recipe>) + Send + 'static,
) -> Result<(), IpcFailure> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut snippets = read_recipes()?;
        mutate(&mut snippets);
        write_recipes(&snippets)
    })
    .await
    .map_err(|e| IpcFailure {
        message: format!("snippet save task failed: {e}"),
    })?
    .map_err(|e| IpcFailure {
        message: e.to_string(),
    })
}

/// Opens a fresh SSH session, runs `command`, disconnects, and returns either stdout or
/// a human-readable error.
async fn exec_on_host(host: &HostEntry, command: &str) -> Result<String, String> {
    let session = RemoteSession::establish(host)
        .await
        .map_err(|e| format!("Connect failed: {e}"))?;
    let output = session
        .run_line(command)
        .await
        .map_err(|e| format!("Command failed: {e}"));
    session.hang_up().await;
    output
}

/// Substitutes `{{name}}` placeholders in `command`, but only for names that the snippet
/// declares and for which a value was supplied. Single-pass by design: an inserted value is
/// never scanned again, so a value containing `{{other}}` cannot inject a further
/// substitution, and any undeclared `{{token}}` stays byte-for-byte as it was (no injection
/// of undeclared placeholders).
pub(crate) fn fill_placeholders(
    command: &str,
    declared: Option<&[String]>,
    values: &HashMap<String, String>,
) -> String {
    let Some(declared) = declared else {
        return command.to_string();
    };
    let declared: HashSet<&str> = declared.iter().map(String::as_str).collect();

    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find("}}") {
            Some(close) => {
                let name = &after[..close];
                match values.get(name) {
                    Some(value) if declared.contains(name) => out.push_str(value),
                    // Undeclared, or declared but not provided: leave the token literal.
                    _ => {
                        out.push_str("{{");
                        out.push_str(name);
                        out.push_str("}}");
                    }
                }
                rest = &after[close + 2..];
            }
            None => {
                // Unterminated `{{` — nothing more can be substituted; emit it verbatim.
                out.push_str("{{");
                out.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    // --- Example-based tests, pinning the substitution semantics of the core -----------

    #[test]
    fn verifies_substitutes_a_declared_param() {
        let out = fill_placeholders(
            "echo {{name}}",
            Some(&names(&["name"])),
            &map(&[("name", "world")]),
        );
        assert_eq!(out, "echo world");
    }

    #[test]
    fn verifies_substitutes_every_occurrence_of_a_declared_param() {
        let out = fill_placeholders("{{x}} {{x}}", Some(&names(&["x"])), &map(&[("x", "v")]));
        assert_eq!(out, "v v");
    }

    #[test]
    fn verifies_none_declared_returns_the_command_unchanged() {
        let out = fill_placeholders("echo {{x}}", None, &map(&[("x", "v")]));
        assert_eq!(out, "echo {{x}}");
    }

    #[test]
    fn case_empty_value_erases_the_placeholder() {
        let out = fill_placeholders("a{{p}}b", Some(&names(&["p"])), &map(&[("p", "")]));
        assert_eq!(out, "ab");
    }

    #[test]
    fn case_undeclared_placeholder_is_left_literal_even_with_a_value() {
        // A value keyed under an undeclared name is ignored — the token stays where it is.
        let out = fill_placeholders("run {{x}}", Some(&names(&["y"])), &map(&[("x", "boom")]));
        assert_eq!(out, "run {{x}}");
    }

    #[test]
    fn case_declared_param_with_no_value_is_left_literal() {
        let out = fill_placeholders(
            "{{a}} {{b}}",
            Some(&names(&["a", "b"])),
            &map(&[("a", "x")]),
        );
        assert_eq!(out, "x {{b}}");
    }

    #[test]
    fn case_substituted_value_is_not_re_expanded() {
        // The value of `a` looks like a placeholder for `b`, but it is inserted literally and
        // never scanned again — the sentinel for `b` cannot leak.
        let out = fill_placeholders(
            "{{a}}",
            Some(&names(&["a", "b"])),
            &map(&[("a", "{{b}}"), ("b", "SENTINEL")]),
        );
        assert_eq!(out, "{{b}}");
    }

    #[test]
    fn case_single_brace_is_untouched() {
        let out = fill_placeholders("{name}", Some(&names(&["name"])), &map(&[("name", "v")]));
        assert_eq!(out, "{name}");
    }

    #[test]
    fn case_value_is_inserted_verbatim_without_shell_escaping() {
        // Pins the current behaviour (matches the core): substitution is textual, and trusting
        // param values is up to the frontend/user.
        let out = fill_placeholders(
            "sh -c {{c}}",
            Some(&names(&["c"])),
            &map(&[("c", "; rm -rf /")]),
        );
        assert_eq!(out, "sh -c ; rm -rf /");
    }

    // --- Tests based on properties -----------

    /// A `{{name}}` token built from a value that the format machinery can quote cleanly.
    fn placeholder(name: &str) -> String {
        format!("{{{{{name}}}}}")
    }

    // Param-name alphabet without brace delimiters, so a generated name can never be mistaken
    // for the `{{`/`}}` framing.
    fn name_strategy() -> impl Strategy<Value = String> {
        proptest::string::string_regex("[a-zA-Z_][a-zA-Z0-9_]{0,7}").expect("valid regex")
    }

    // Value alphabet without braces, so a value cannot accidentally spell out a placeholder
    // (the injection case is explicitly covered below with a crafted value).
    fn literal_value() -> impl Strategy<Value = String> {
        proptest::string::string_regex("[a-zA-Z0-9 ;/._-]{0,24}").expect("valid regex")
    }

    proptest! {
        // A declared + provided placeholder is replaced by exactly its value.
        #[test]
        fn verifies_declared_param_is_replaced_verbatim(n in name_strategy(), v in literal_value()) {
            let cmd = format!("x{}y", placeholder(&n));
            let out = fill_placeholders(&cmd, Some(std::slice::from_ref(&n)), &map(&[(&n, &v)]));
            prop_assert_eq!(out, format!("x{v}y"));
        }

        // Only declared params are ever substituted: an `{{undeclared}}` token — even when the
        // values map has an entry for it — survives byte-for-byte.
        #[test]
        fn verifies_undeclared_placeholder_survives(
            undeclared in name_strategy(),
            declared in prop::collection::vec(name_strategy(), 0..4),
            extra in literal_value(),
        ) {
            prop_assume!(!declared.contains(&undeclared));
            let cmd = format!("pre {} post", placeholder(&undeclared));
            let values = map(&[(&undeclared, &extra)]);
            let out = fill_placeholders(&cmd, Some(&declared), &values);
            prop_assert_eq!(out, cmd);
        }

        // No injection: a declared value that itself spells `{{other}}` is inserted literally and
        // never expanded again, so the (sentinel) value of `other` cannot leak.
        #[test]
        fn case_declared_value_is_never_re_expanded(a in name_strategy(), b in name_strategy(), sentinel in "[A-Z]{4,10}") {
            prop_assume!(a != b);
            let values = map(&[(&a, &placeholder(&b)), (&b, &sentinel)]);
            let out = fill_placeholders(&placeholder(&a), Some(&names(&[&a, &b])), &values);
            // The exact output pins it: the value `{{b}}` of `a` lands verbatim and `b` is NOT
            // expanded to `sentinel` — that equality IS the no-injection proof.
            prop_assert_eq!(out, placeholder(&b));
        }

        // With no declared params, the command comes back untouched whatever values are supplied
        // (there is nothing to substitute against).
        #[test]
        fn case_no_declared_params_is_identity(n in name_strategy(), v in literal_value()) {
            let cmd = format!("run {} now", placeholder(&n));
            let out = fill_placeholders(&cmd, None, &map(&[(&n, &v)]));
            prop_assert_eq!(out, cmd);
        }
    }
}
