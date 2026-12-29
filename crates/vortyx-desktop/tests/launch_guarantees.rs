//! Contract the desktop app must meet at launch. They are link-time or native-window
//! settings which a runtime assertion cannot reach from a test binary (`cargo test`
//! always builds with `debug_assertions`), hence they are checked at their source.

use std::path::Path;

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");
const MAIN_RS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs"));

/// If this attribute is missing, the binary links as a console app and Windows opens a
/// terminal alongside the window for the entire session.
#[test]
fn verifies_release_builds_link_as_a_windows_gui_binary() {
    assert!(
        MAIN_RS.contains(r#"#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]"#),
        "src/main.rs no longer declares the windows_subsystem attribute — release \
         builds would open a console window alongside the app on Windows"
    );
}

/// The window appears only after the page is up, so the launch never displays the
/// webview's blank base colour. The background is what the fallback reveal paints when
/// the frontend is slow, so it has to match the app's own dark surface.
#[test]
fn case_window_starts_hidden_on_the_dark_background() {
    let config: serde_json::Value =
        serde_json::from_str(&read(Path::new(MANIFEST_DIR).join("tauri.conf.json")))
            .expect("tauri.conf.json is valid JSON");
    let window = &config["app"]["windows"][0];

    assert_eq!(
        window["visible"],
        serde_json::json!(false),
        "the main window must be created hidden and revealed on page load"
    );
    assert_eq!(
        window["backgroundColor"].as_str().map(str::to_lowercase),
        Some(dark_background_token()),
        "the native window background drifted from the dark --bg token"
    );
}

/// The counterpart of `visible: false`: remove either reveal and the app turns into a
/// running process that has no window and cannot be reached.
#[test]
fn case_hidden_window_is_always_revealed() {
    assert!(
        MAIN_RS.contains(".on_page_load("),
        "the page-load reveal is gone — the window would stay hidden until the fallback"
    );
    assert!(
        MAIN_RS.contains("REVEAL_GRACE"),
        "the fallback reveal is gone — a frontend that never loads would leave no window"
    );
}

/// The reveal also serves as the signal that the page loaded, and the render retry reads
/// it. Remove this single store and every Linux launch looks like a failed one, so the
/// app would restart itself into software rendering on each and every launch — while
/// every other test stays green.
#[test]
fn case_loaded_page_is_recorded_for_the_render_retry() {
    assert!(
        MAIN_RS.contains("DOCUMENT_READY.store("),
        "the page-load flag is no longer set — the app would restart itself on every \
         Linux launch"
    );
}

/// A debug build waits for the dev server, so a dev server that starts slowly must never
/// be mistaken for a broken renderer and re-exec the app under a contributor's feet.
#[test]
fn case_render_retry_is_a_release_only_behaviour() {
    assert!(
        MAIN_RS.contains(r#"#[cfg(all(target_os = "linux", not(debug_assertions)))]"#),
        "the render retry is no longer gated to release builds — `tauri dev` would \
         restart itself whenever the dev server is slow"
    );
}

/// The retry re-execs the app, so the only barrier against an endless restart loop is
/// the child inheriting the marker that the parent checked. They are three lines apart
/// and nothing else links them: rename the string in `cmd.env` by itself and the loop
/// is silent, unbounded, and reproducible only on Linux.
#[test]
fn case_render_retry_marks_the_child_it_starts() {
    assert!(
        MAIN_RS.contains(".env(SOFT_RENDER_MARKER, \"1\")"),
        "the render retry no longer marks its child with SOFT_RENDER_MARKER — the restart \
         would repeat for as long as the page fails to load"
    );
    assert!(
        MAIN_RS.contains("std::env::var_os(SOFT_RENDER_MARKER)"),
        "the render retry no longer reads SOFT_RENDER_MARKER — a marked child would restart \
         itself again"
    );
}

/// A second launch must quit before anything else starts, and only the first plugin
/// runs ahead of all the others. If it is moved down the list, the second copy would open
/// the settings store and the updater — and, with the tray, a second icon — before exiting.
#[test]
fn case_single_instance_plugin_is_registered_first() {
    let first = MAIN_RS.find(".plugin(").expect("main.rs registers plugins");
    assert!(
        MAIN_RS[first..].starts_with(".plugin(tauri_plugin_single_instance::init("),
        "tauri_plugin_single_instance is no longer the first plugin registered"
    );
}

/// The window goes to the tray only; `prevent_exit` would also swallow the tray's
/// own Quit, leaving an app that has no window and cannot be closed.
#[test]
fn verifies_nothing_prevents_the_app_from_exiting() {
    let tray = read(Path::new(MANIFEST_DIR).join("src/systray.rs"));
    assert!(
        !MAIN_RS.contains("prevent_exit(") && !tray.contains("prevent_exit("),
        "prevent_exit would block the tray's Quit"
    );
}

/// A plugin restores the window geometry, and its default flag set contains `VISIBLE`,
/// applied from `on_window_ready` — before the page exists. Rely on those defaults and
/// each launch shows the window over a blank webview once more, undoing the reveal.
/// `PERSISTED_WINDOW_FIELDS` has its own compile-time guard; this test covers the other
/// half, namely a call site that no longer uses it.
#[test]
fn verifies_window_state_restores_geometry_but_never_visibility() {
    assert!(
        MAIN_RS.contains(".with_state_flags(PERSISTED_WINDOW_FIELDS)"),
        "the window-state plugin no longer takes its flags from PERSISTED_WINDOW_FIELDS — \
         the default set includes VISIBLE and would reveal the window before it painted"
    );
}

/// The rpm bundler fills in `Requires:` from this list and from nothing else — it never
/// scans the binary — so an empty list ships a package that installs on a system lacking
/// a webview and then crashes at launch. These are sonames, not package names: the
/// package that provides them has a different name on every RPM distro.
#[test]
fn case_rpm_declares_the_libraries_it_links() {
    let config: serde_json::Value =
        serde_json::from_str(&read(Path::new(MANIFEST_DIR).join("tauri.conf.json")))
            .expect("tauri.conf.json is valid JSON");
    let depends = config["bundle"]["linux"]["rpm"]["depends"]
        .as_array()
        .expect("the rpm bundle declares its runtime dependencies");

    for lib in [
        "libwebkit2gtk-4.1.so.0()(64bit)",
        "libjavascriptcoregtk-4.1.so.0()(64bit)",
        "libgtk-3.so.0()(64bit)",
    ] {
        assert!(
            depends.iter().any(|d| d == lib),
            "the rpm no longer requires {lib} — dnf would install a build that cannot start"
        );
    }
}

/// The dark theme's `--bg` — the one source of truth for the app's backdrop.
fn dark_background_token() -> String {
    let css = read(Path::new(MANIFEST_DIR).join("ui/src/app.css"));
    let block = css
        .split_once(":root[data-theme='dark']")
        .expect("app.css declares a dark theme block")
        .1;
    block[..block.find('}').expect("the dark theme block is closed")]
        .split_once("--bg:")
        .expect("the dark theme block declares --bg")
        .1
        .split(';')
        .next()
        .expect("--bg is terminated")
        .trim()
        .to_lowercase()
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}
