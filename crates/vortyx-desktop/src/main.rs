// Release builds are linked as a Windows GUI binary, which keeps a console window from
// opening next to the app at launch. Debug builds retain the console for cargo output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Entry point of Vortyx SSH Desktop. It wires up the tauri-specta IPC boundary (commands
//! and events), regenerates the TypeScript contract in dev, starts the core-event bridge,
//! and boots the window.

#[cfg(target_os = "macos")]
mod appmenu;
mod fault;
mod ipc;
mod payloads;
mod relay;
mod runtime;
mod signals;
mod systray;

use ipc::backup::{backup_choose, backup_export, backup_import, backup_inspect};
use ipc::credentials::{submit_passphrase, submit_password};
use ipc::files::{
    files_abort, files_connect, files_disconnect, files_list, files_make_dir, files_move,
    files_peek, files_pull, files_push, files_remove, list_drive_roots, local_list_dir, local_peek,
};
use ipc::forwards::{forward_start, forward_stop};
use ipc::inventory::{
    fetch_inventory, remove_host_entry, resample_metrics, rescan_inventory, upsert_host_entry,
};
use ipc::keystore::{discard_key, import_key, list_stored_keys};
use ipc::provision::begin_provision;
use ipc::recipes::{drop_recipe, list_recipes, run_recipe, store_recipe};
use ipc::release::{apply_release, probe_release, read_update_prefs, write_update_prefs};
use ipc::security::{
    app_lock_status, configure_app_lock, quit_app, read_app_lock_enabled, unlock_app,
};
use ipc::shell::{shell_attach, shell_detach, shell_paste, shell_resize, shell_send};
use ipc::tray_settings::configure_tray;
use runtime::AppRuntime;
use tauri::Manager;
use tauri::webview::PageLoadEvent;
use tauri_plugin_window_state::StateFlags;
use tauri_specta::{Builder, collect_commands, collect_events};
use vortyx_engine::notices::{EngineEvent, SessionId};
use vortyx_engine::ssh::shell::ShellRegistry;

// Resolved to an absolute path at build time, so the export target does not depend on the CWD.
#[cfg(any(debug_assertions, test))]
const TS_CONTRACT_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/ui/src/lib/backend/contract.ts"
);

/// Maximum time the hidden window waits for the page before being revealed regardless.
/// The tray stays off until the page enables it, so a frontend that never loads must not
/// leave behind a running process the user can neither see nor reach.
const REVEAL_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Flag set once the document is up. `is_visible()` can no longer answer that once the
/// fallback has revealed the window, so the render check reads this flag instead.
static DOCUMENT_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A page that is still absent this long into a launch means a broken graphics stack, not
/// a slow disk. It is deliberately far beyond `REVEAL_GRACE`: that one merely reveals a
/// window, whereas this one restarts the process.
#[cfg(all(target_os = "linux", not(debug_assertions)))]
const BLANK_PAGE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);

// The heal has to come after the reveal, otherwise it would judge a page that is simply
// still loading. Prose in the doc comment above cannot break a build; this check can.
#[cfg(all(target_os = "linux", not(debug_assertions)))]
const _: () = assert!(BLANK_PAGE_DEADLINE.as_secs() > REVEAL_GRACE.as_secs());

/// Tags the child of a software-rendering retry so that the retry can happen only once.
/// Exporting it manually turns the retry off — the intended escape hatch.
#[cfg(all(target_os = "linux", not(debug_assertions)))]
const SOFT_RENDER_MARKER: &str = "VTX_SOFTWARE_RENDER_RETRY";

/// The state the window-state plugin may restore. Geometry only: it applies every flag from
/// `on_window_ready`, before the page exists, and only sizing and moving keep a hidden
/// window hidden. `VISIBLE` would show it immediately, undoing the reveal that keeps the
/// blank webview off screen; `MAXIMIZED` ends up in `ShowWindow(SW_MAXIMIZE)` on Windows,
/// which has no visibility guard of its own; `FULLSCREEN` affects that same hidden window;
/// `DECORATIONS` re-derives the macOS style mask that the overlay title bar requires.
///
/// Leaving out `MAXIMIZED` costs a maximised window its position: the plugin records a move
/// without checking for one, so the maximised origin is saved as the position, and the
/// pre-maximise origin it stores next to it is read back only for a window that it also
/// restores maximised. Such a window reopens at its own size in the corner of the display.
const PERSISTED_WINDOW_FIELDS: StateFlags = StateFlags::SIZE.union(StateFlags::POSITION);

// Until the page enables the tray, the reveal is the sole route to a visible window, so the
// exclusions above carry too much weight to be left in prose alone.
const _: () = assert!(
    !PERSISTED_WINDOW_FIELDS.intersects(
        StateFlags::VISIBLE
            .union(StateFlags::MAXIMIZED)
            .union(StateFlags::FULLSCREEN)
            .union(StateFlags::DECORATIONS)
    )
);

/// The one and only definition of the IPC surface. `main` (dev export + wiring) and the
/// drift test share it, so the two can never disagree.
fn ipc_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            fetch_inventory,
            rescan_inventory,
            upsert_host_entry,
            remove_host_entry,
            list_stored_keys,
            import_key,
            discard_key,
            list_recipes,
            store_recipe,
            drop_recipe,
            run_recipe,
            shell_attach,
            shell_send,
            shell_resize,
            shell_detach,
            shell_paste,
            files_connect,
            files_list,
            files_push,
            files_pull,
            files_make_dir,
            files_move,
            files_remove,
            files_peek,
            files_abort,
            files_disconnect,
            local_list_dir,
            list_drive_roots,
            local_peek,
            begin_provision,
            forward_start,
            forward_stop,
            resample_metrics,
            submit_passphrase,
            submit_password,
            configure_tray,
            probe_release,
            apply_release,
            read_update_prefs,
            write_update_prefs,
            backup_export,
            backup_choose,
            backup_inspect,
            backup_import,
            app_lock_status,
            unlock_app,
            quit_app,
            read_app_lock_enabled,
            configure_app_lock
        ])
        .events(collect_events![
            signals::InventoryLoaded,
            signals::LinkStateChanged,
            signals::SampleArrived,
            signals::ServicesFound,
            signals::ServiceScanFailed,
            signals::ForwardStateChanged,
            signals::RecipeOutcome,
            signals::ShellEnded,
            signals::FilesConnected,
            signals::FilesListed,
            signals::FilesOpFinished,
            signals::FilesDisconnected,
            signals::FilePeek,
            signals::TransferTick,
            signals::ProvisionProgressed,
            signals::ProvisionFinished,
            signals::ProvisionFailed,
            signals::ProvisionRolledBack,
            signals::ReleaseAvailable,
            signals::PassphraseNeeded,
            signals::PasswordNeeded,
            signals::FaultRaised
        ])
}

/// Writes `contract.ts` for the current IPC surface. Dev/test only — release builds
/// include no exporter and never regenerate it.
#[cfg(debug_assertions)]
fn emit_ts_contract(path: impl AsRef<std::path::Path>) {
    // Emit `number` for u64 fields (`ageSeconds`, later the session/transfer ids); their
    // values remain well inside JS's safe-integer range.
    let ts = specta_typescript::Typescript::default()
        .bigint(specta_typescript::BigIntExportBehavior::Number);
    ipc_builder()
        .export(ts, path)
        .expect("failed to export TypeScript contract");
}

/// Decides whether a blank launch should be retried once using WebKit's software renderer.
///
/// It is intentionally not limited to the AppImage: the DMA-BUF failure being healed is a
/// WebKitGTK-plus-driver problem, so a `.deb` or `.rpm` on the same machine goes blank in
/// the same way — and `install.sh` now favours the `.rpm` on the distributions where this is
/// reported most. The retry stays safe because it can happen only once
/// (`SOFT_RENDER_MARKER`) and never overrides a renderer the user picked himself.
// Built on every platform and covered by the tests, but only called from the release Linux
// heal, so all other builds must silence the unused warning.
#[cfg_attr(any(not(target_os = "linux"), debug_assertions), allow(dead_code))]
fn needs_software_retry(page_loaded: bool, already_retried: bool, dmabuf_disabled: bool) -> bool {
    !page_loaded && !already_retried && !dmabuf_disabled
}

/// Whether the single-instance plugin is able to start. On Linux it unwraps the session bus
/// address, so one that zbus cannot read — `disabled:`, as some sandboxes set — would abort
/// the launch. With no bus whatsoever it simply stands down, and the app follows suit: every
/// launch is then independent.
#[cfg(target_os = "linux")]
fn may_start_instance() -> bool {
    zbus::Address::session().is_ok()
}

#[cfg(not(target_os = "linux"))]
fn may_start_instance() -> bool {
    true
}

/// Re-executes ourselves with WebKit's software renderer. Returns only on failure.
///
/// It uses `/proc/self/exe`, not `$APPIMAGE`: inside an AppImage the runtime has already put
/// the AppDir's `LD_LIBRARY_PATH` and `PATH` into this process and exec preserves them,
/// whereas re-running the AppImage would mount a second copy of the bundle whose first mount
/// could no longer be released — and the file may have been moved since launch (`install.sh`
/// does so). For a packaged install it is just the installed binary.
#[cfg(all(target_os = "linux", not(debug_assertions)))]
fn relaunch_software_rendered() -> std::io::Error {
    use std::os::unix::process::CommandExt;

    // `args_os`: an argument that is not UTF-8 must not make the retry panic.
    let mut args = std::env::args_os();
    let mut cmd = std::process::Command::new("/proc/self/exe");
    if let Some(arg0) = args.next() {
        cmd.arg0(arg0);
    }
    cmd.args(args);
    // Only on the child: `env::set_var` is unsound while other threads run, and wiping the
    // environment would discard the AppDir's library paths.
    cmd.env("WEBKIT_DISABLE_DMABUF_RENDERER", "1")
        .env(SOFT_RENDER_MARKER, "1");

    let failure = cmd.exec();
    // `spawn_exec` prepares the child in *this* process before `execvp`, which includes setting
    // SIGPIPE back to SIG_DFL, and it does not revert that when `execvp` fails. Left as is, the
    // first SSH socket closing during a write would kill the app rather than return an error.
    // SAFETY: puts back the signal disposition that the Rust runtime sets up when it starts.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    failure
}

fn main() {
    // By default, turn off WebKitGTK's DMA-BUF renderer on Linux unless the user explicitly
    // opted in or out: on X11 it can make `WebKitWebProcess` spin at high CPU and freeze the
    // UI after hours of runtime or after display sleep/lock.
    // It has to run at the very beginning of `main`, before any worker thread is spawned.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: this is the first statement in `main`, so no thread has been spawned yet.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }

    let builder = ipc_builder();

    #[cfg(debug_assertions)]
    emit_ts_contract(TS_CONTRACT_FILE);

    let mut app = tauri::Builder::default();
    // Placed first so that a second launch exits before anything else starts; it also brings
    // the running window to the front, from the tray too.
    if may_start_instance() {
        app = app.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            systray::show_window(app)
        }));
    }
    // Takes the place of Tauri's default, where ⌘W and ⌘Q close and quit without asking.
    #[cfg(target_os = "macos")]
    {
        app = app.menu(appmenu::assemble);
    }
    app
        // Persists UI prefs (theme, sidebar collapse, refresh interval) through the frontend JS
        // API — no bespoke command.
        .plugin(tauri_plugin_store::Builder::new().build())
        // Desktop self-update; the endpoints and signing key are taken from `tauri.conf.json`.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Opens the GitHub/Telegram links of the support dialog in the default browser.
        .plugin(tauri_plugin_opener::init())
        // Native open/save dialogs for backups; opened from the `backup_*` commands only.
        .plugin(tauri_plugin_dialog::init())
        // Restores window size and position between launches; the flags keep it clear of
        // everything that would act on the window itself (PERSISTED_WINDOW_FIELDS).
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(PERSISTED_WINDOW_FIELDS)
                .build(),
        )
        .invoke_handler(builder.invoke_handler())
        .on_menu_event(systray::handle_menu)
        .on_window_event(systray::handle_window)
        // The window is created hidden (tauri.conf.json `visible: false`) so that the launch never
        // flashes the blank base colour of the webview; it is revealed once the document —
        // stylesheet included — is up.
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Finished) {
                DOCUMENT_READY.store(true, std::sync::atomic::Ordering::Release);
                // Reveal only once: a later page load must not bring the window up over
                // whatever the user is doing, nor pull it out of the tray.
                if !systray::WINDOW_SHOWN.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    let window = webview.window();
                    let _ = window.show();
                    systray::load_window_mode(&window);
                    // A window shown after build does not necessarily become key on its own.
                    let _ = window.set_focus();
                }
            }
        })
        .setup(move |app| {
            builder.mount_events(app);

            // Off macOS the interface paints its own title bar and window controls; macOS retains
            // the native traffic lights over an overlay title bar (see the config).
            #[cfg(not(target_os = "macos"))]
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_decorations(false);
            }

            let reveal = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(REVEAL_GRACE).await;
                // Only when the page never arrived: on macOS, showing a window that is already
                // visible raises it over whatever the user has switched to in the meantime.
                if !systray::WINDOW_SHOWN.swap(true, std::sync::atomic::Ordering::AcqRel)
                    && let Some(window) = reveal.get_webview_window("main") {
                        let _ = window.show();
                        systray::load_window_mode(&window.as_ref().window());
                    }
            });

            // Released Linux builds only: an interface that never loaded is typically WebKit's
            // DMA-BUF renderer losing out to the host's graphics driver. Retry once using software
            // rendering — anything that loaded, or has already retried, is left untouched.
            // Excluded from debug builds because `tauri dev` waits on a dev server, and a slow
            // start of that server is not a broken graphics stack.
            #[cfg(all(target_os = "linux", not(debug_assertions)))]
            let heal = app.handle().clone();
            #[cfg(all(target_os = "linux", not(debug_assertions)))]
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(BLANK_PAGE_DEADLINE).await;
                if needs_software_retry(
                    DOCUMENT_READY.load(std::sync::atomic::Ordering::Acquire),
                    std::env::var_os(SOFT_RENDER_MARKER).is_some(),
                    // WebKit's own check: the variable is set, and is not "0".
                    std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER")
                        .is_some_and(|value| value != "0"),
                ) {
                    eprintln!(
                        "Vortyx SSH: the interface never loaded — restarting once with software rendering"
                    );
                    // The restarted image claims the single-instance name again, and if it found
                    // the name still held it would mistake itself for a second launch and quit.
                    tauri_plugin_single_instance::destroy(&heal);
                    // `spawn_exec` returns only on failure; continue with this process.
                    let err = relaunch_software_rendered();
                    eprintln!("Vortyx SSH: the restart failed ({err}) — continuing as is");
                }
            });

            let (engine_tx, engine_rx) = tokio::sync::mpsc::channel::<EngineEvent>(256);
            // The additive PTY raw-byte tap: the manager mirrors the bytes of each session into
            // `raw_tx`; a forwarder demultiplexes them into per-tab channels.
            let (raw_tx, raw_rx) = tokio::sync::mpsc::channel::<(SessionId, Vec<u8>)>(256);
            let pty = ShellRegistry::with_byte_tap(raw_tx);
            // The bridge passes each PTY exit to that forwarder, after the bytes of the session.
            let (exit_tx, exit_rx) = tokio::sync::mpsc::channel::<SessionId>(64);

            // Preload the shared host config so that the first `fetch_inventory` paints at once. A
            // load failure here is non-fatal — the frontend's `rescan_inventory` tries again and
            // reports the error.
            let gui_state = AppRuntime::new(engine_tx, pty);
            if let Ok(hosts) = vortyx_engine::config::read_merged_inventory() {
                gui_state.replace_inventory(hosts);
            }
            app.manage(gui_state);
            app.manage(ipc::security::AppLockState::from_config());

            // The forwarders are spawned after `manage` so that both can reach `AppRuntime` through
            // `app.state()` (the bridge follows tunnel statuses; the tap routes raw bytes and ends
            // exited tabs).
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(relay::pump_engine_events(
                handle.clone(),
                engine_rx,
                exit_tx,
            ));
            tauri::async_runtime::spawn(relay::pump_shell_output(handle, raw_rx, exit_rx));

            // Both the pollers and the startup update check are kicked off by the first
            // `rescan_inventory` of the frontend, once its event bridge is listening —
            // starting them here would race the listener registration and lose
            // `LinkStateChanged` / `ReleaseFound` before the webview can receive them.
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to launch Vortyx SSH Desktop")
        .run(systray::handle_run);
}

#[cfg(test)]
mod tests {
    use super::{TS_CONTRACT_FILE, emit_ts_contract, needs_software_retry};

    /// Run via `REGEN_BINDINGS=1 cargo test -p vortyx-desktop regenerate_contract`.
    #[test]
    fn regenerate_contract() {
        if std::env::var_os("REGEN_BINDINGS").is_some() {
            emit_ts_contract(TS_CONTRACT_FILE);
        }
    }

    /// The committed contract has to equal a fresh export — fails loudly on drift without
    /// touching the tracked file ( acceptance,).
    #[test]
    fn committed_contract_matches_export() {
        let tmp = std::env::temp_dir().join(format!("vortyx-contract-{}.ts", std::process::id()));
        emit_ts_contract(&tmp);
        let generated = std::fs::read_to_string(&tmp).expect("read fresh contract");
        let _ = std::fs::remove_file(&tmp);

        let committed = std::fs::read_to_string(TS_CONTRACT_FILE).expect("read committed contract");
        assert_eq!(
            committed, generated,
            "ui/src/lib/backend/contract.ts is out of date — regenerate with `cargo tauri dev`"
        );
    }

    /// The retry exists for a single case only: no page, not already retried, and no renderer
    /// chosen by the user. Everything else must launch exactly as it does today.
    #[test]
    fn case_software_render_retry_fires_once_on_a_blank_launch() {
        assert!(needs_software_retry(false, false, false));
        // The page loaded fine — nothing needs recovering.
        assert!(!needs_software_retry(true, false, false));
        // Already the retry, or the user requested software rendering himself: restarting again
        // would just loop.
        assert!(!needs_software_retry(false, true, false));
        assert!(!needs_software_retry(false, false, true));
        // Both guards together, in case one of them is ever removed.
        assert!(!needs_software_retry(false, true, true));
    }
}
