//! The system tray: an optional spot for keeping Vortyx SSH — with all its terminals,
//! file browsers and tunnels — alive while no window is displayed. It stays off until
//! the user enables it, and the window hides only into an icon that actually exists: on
//! a desktop lacking a tray it would have no way to return.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Duration;

use tauri::menu::{Menu, MenuEvent, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, Window, WindowEvent};

use crate::payloads::TrayCapabilityPayload;

const ICON_ID: &str = "main";
const ENTRY_SHOW: &str = "tray-show";
const ENTRY_QUIT: &str = "tray-quit";

/// The effect of closing and minimizing the window, and whether the icon is active.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TrayPolicy {
    minimize: bool,
    close: bool,
    /// The icon has been created and is visible.
    live: bool,
}

impl TrayPolicy {
    const DISABLED: Self = Self {
        minimize: false,
        close: false,
        live: false,
    };

    fn hides_on_close(self) -> bool {
        self.live && self.close
    }

    fn hides_on_minimize(self) -> bool {
        self.live && self.minimize
    }
}

// It is read on each window event, so it is kept where the event handler can get
// to it without going through the app's managed state.
static POLICY: Mutex<TrayPolicy> = Mutex::new(TrayPolicy::DISABLED);

/// Set by whatever first reveals the window at startup — `is_visible()` is no use, as
/// it mistakes a window hidden in the tray for one that was never shown. Before that
/// there is nothing to restore: the window is still starting up over a blank webview.
pub static WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);

/// Tells whether the window was minimized as of the previous resize. It hides only on
/// the transition into minimized, so a restore arriving while the window manager still
/// reports it as minimized does not push it right back.
static WAS_MINIMIZED: AtomicBool = AtomicBool::new(false);

/// Raised by Quit in the tray and in the app menu, and consumed by the close it
/// triggers: that close terminates the app rather than hiding into the tray.
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Time a page is given to reply before a close it is delaying proceeds regardless.
const PAGE_REPLY: Duration = Duration::from_secs(5);

fn current_policy() -> TrayPolicy {
    *POLICY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn store_policy(behavior: TrayPolicy) {
    *POLICY.lock().unwrap_or_else(PoisonError::into_inner) = behavior;
}

/// Puts the user's choice into effect to the extent this desktop permits, and reports
/// that extent. For whatever it cannot do, the window behaves as it did before.
///
/// Call it on the main thread only: the icon is built, shown and hidden there.
pub fn install_policy(
    app: &AppHandle,
    minimize: bool,
    close: bool,
    hosts: TrayRoster,
) -> Result<TrayCapabilityPayload, String> {
    let support = probe_capability(app, hosts);
    let minimize = minimize && support.minimize;
    let mut behavior = TrayPolicy {
        minimize,
        close,
        live: false,
    };
    if !support.available {
        store_policy(behavior);
        return Ok(support);
    }
    let shown = if minimize || close {
        present_icon(app)
    } else {
        dismiss_icon(app);
        Ok(())
    };
    behavior.live = (minimize || close) && shown.is_ok();
    store_policy(behavior);
    shown.map(|()| support)
}

/// The trays that a Linux desktop is running. Queried away from the main thread: both
/// answers originate in another process.
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct TrayRoster {
    /// There is a StatusNotifier watcher (KDE, GNOME's AppIndicator extension, waybar).
    status_notifier: bool,
    /// There is an XEmbed system tray on the X server (i3bar, stalonetray, older panels).
    xembed: bool,
}

#[cfg(target_os = "linux")]
pub fn read_roster() -> TrayRoster {
    TrayRoster {
        status_notifier: has_sni_watcher(),
        xembed: has_xembed_tray(),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn read_roster() -> TrayRoster {
    TrayRoster::default()
}

/// On Linux an icon appears only in a tray that something is running — the library
/// ships with every packaged install, a tray does not: stock GNOME lacks one, and the
/// window would hide into nothing there. In addition, a native Wayland window is never
/// notified that it was minimized, and it cannot use an XEmbed tray.
#[cfg(target_os = "linux")]
fn probe_capability(app: &AppHandle, hosts: TrayRoster) -> TrayCapabilityPayload {
    let wayland = on_wayland(app);
    let available = has_tray_library() && (hosts.status_notifier || (hosts.xembed && !wayland));
    TrayCapabilityPayload {
        available,
        minimize: available && !wayland,
    }
}

/// macOS provides no minimize event to react to, and minimized windows stay in the Dock.
#[cfg(not(target_os = "linux"))]
fn probe_capability(_app: &AppHandle, _hosts: TrayRoster) -> TrayCapabilityPayload {
    TrayCapabilityPayload {
        available: true,
        minimize: !cfg!(target_os = "macos"),
    }
}

#[cfg(target_os = "linux")]
fn on_wayland(app: &AppHandle) -> bool {
    use gtk::prelude::*;
    app.get_webview_window("main")
        .and_then(|window| window.gtk_window().ok())
        .is_some_and(|window| window.display().type_().name() == "GdkWaylandDisplay")
}

#[cfg(target_os = "linux")]
fn has_sni_watcher() -> bool {
    let Ok(bus) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&bus) else {
        return false;
    };
    zbus::names::BusName::try_from("org.kde.StatusNotifierWatcher")
        .is_ok_and(|name| dbus.name_has_owner(name).unwrap_or(false))
}

#[cfg(target_os = "linux")]
fn has_xembed_tray() -> bool {
    let Ok(xlib) = x11_dl::xlib::Xlib::open() else {
        return false;
    };
    // SAFETY: the connection is private to us, touched only from this thread, and closed prior to
    // the function returns; nothing obtained from it outlives it.
    unsafe {
        let display = (xlib.XOpenDisplay)(std::ptr::null());
        if display.is_null() {
            return false;
        }
        let screen = (xlib.XDefaultScreen)(display);
        let name = std::ffi::CString::new(format!("_NET_SYSTEM_TRAY_S{screen}"))
            .expect("no NUL in the atom name");
        let atom = (xlib.XInternAtom)(display, name.as_ptr(), x11_dl::xlib::True);
        let owned = atom != 0 && (xlib.XGetSelectionOwner)(display, atom) != 0;
        (xlib.XCloseDisplay)(display);
        owned
    }
}

/// Created a single time, afterwards only shown and hidden: on Linux an icon cannot
/// truly be removed, so rebuilding it would pile up dead ones.
fn present_icon(app: &AppHandle) -> Result<(), String> {
    if let Some(tray) = app.tray_by_id(ICON_ID) {
        return tray.set_visible(true).map_err(|e| e.to_string());
    }
    construct_icon(app).map_err(|e| format!("Could not add the tray icon: {e}"))
}

fn dismiss_icon(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(ICON_ID) {
        let _ = tray.set_visible(false);
    }
}

fn construct_icon(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, ENTRY_SHOW, "Show Vortyx SSH", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, ENTRY_QUIT, "Quit Vortyx SSH", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let mut builder = TrayIconBuilder::with_id(ICON_ID)
        .tooltip("Vortyx SSH")
        .menu(&menu)
        // A menu bar extra shows its menu on click; a Windows tray icon restores the
        // window and reserves its menu for the right button.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_tray_icon_event(|tray, event| {
            if cfg!(target_os = "macos") {
                return;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Tells whether the library required by a Linux tray icon is installed. libappindicator
/// panics, rather than returning an error, when it fails to load one of these — tried
/// in this order.
#[cfg(target_os = "linux")]
fn has_tray_library() -> bool {
    static LIB_FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LIB_FOUND.get_or_init(|| {
        [
            c"libayatana-appindicator3.so.1",
            c"libappindicator3.so.1",
            c"libayatana-appindicator3.so",
            c"libappindicator3.so",
        ]
        .iter()
        .any(|name| {
            // SAFETY: opens a library by name using the same flags that libappindicator itself
            // uses. The handle is never closed: the library is about to be loaded
            // permanently, and unloading GTK code that may have registered types is unsafe.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            !handle.is_null()
        })
    })
}

/// Restores the window from the tray, the Dock or a second launch.
pub fn show_window(app: &AppHandle) {
    if !WINDOW_SHOWN.load(Ordering::Acquire) {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        // The order matters: on Windows `show` by itself leaves a minimized window
        // minimized, and a minimized window disregards focus.
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Quit from the tray and from the app menu, treated as the window's own close: a page
/// that listens for it asks first if terminals, transfers, tunnels or snippet runs are
/// active, and when nothing listens the window closes, which terminates the app.
fn ask_quit(app: &AppHandle) {
    // `prevent_exit` must never be used anywhere: it would block these exits as well.
    let Some(window) = app.get_webview_window("main") else {
        return app.exit(0);
    };
    // It is still starting up, so nothing is active yet, and the page would read the
    // close of a hidden window as one going into the tray.
    if !WINDOW_SHOWN.load(Ordering::Acquire) {
        return app.exit(0);
    }
    QUIT_REQUESTED.store(true, Ordering::Release);
    // Bring it out of the tray or the Dock: the user has to see the question.
    show_window(app);
    if window.close().is_err() {
        QUIT_REQUESTED.store(false, Ordering::Release);
        app.exit(0);
    }
}

/// Set by the page for as long as its close handler is registered (`routes/+layout.svelte`).
const CLOSE_GRACE: &str = "window.__vtxConfirmsOnClose === true ? 1 : 0";

/// When the page listens for closes, Tauri hands every close over to it, so a frozen
/// page would keep the window open forever. `destroy` bypasses `CloseRequested`.
fn close_unless_page_replies(window: &Window) {
    let Some(webview) = window.get_webview_window(window.label()) else {
        return;
    };
    let (answered, answer) = mpsc::channel();
    // Only the page's own flag is relevant: a dead web process replies to every script
    // immediately with an empty result, while its stale listener still blocks the close.
    let _ = webview.eval_with_callback(CLOSE_GRACE, move |result| {
        if result == "1" {
            let _ = answered.send(());
        }
    });
    let window = window.clone();
    // Not on the main thread: that is where the answer comes in.
    std::thread::spawn(move || {
        if answer.recv_timeout(PAGE_REPLY).is_err() {
            let _ = window.destroy();
        }
    });
}

pub fn handle_menu(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        ENTRY_SHOW => show_window(app),
        ENTRY_QUIT => ask_quit(app),
        #[cfg(target_os = "macos")]
        crate::appmenu::MENU_QUIT => ask_quit(app),
        #[cfg(target_os = "macos")]
        crate::appmenu::MENU_CLOSE => {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.close();
            }
        }
        _ => {}
    }
}

fn window_mode_file() -> Option<std::path::PathBuf> {
    vortyx_engine::paths::locations::data_dir().map(|d| d.join("window_mode.txt"))
}

/// Save whether the window is fullscreen or maximized, so that it can be reinstated
/// following `window.show()` without `tauri-plugin-window-state` revealing it too soon.
pub fn persist_window_mode(window: &Window) {
    if !WINDOW_SHOWN.load(Ordering::Acquire) {
        return;
    }
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let mode = if window.is_fullscreen().unwrap_or(false) {
        "fullscreen"
    } else if window.is_maximized().unwrap_or(false) {
        "maximized"
    } else {
        "normal"
    };
    if let Some(path) = window_mode_file() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, mode);
    }
}

/// Reapply the stored maximized or fullscreen state after the window is revealed.
pub fn load_window_mode(window: &Window) {
    let Some(path) = window_mode_file() else {
        return;
    };
    let Ok(mode) = std::fs::read_to_string(path) else {
        return;
    };
    match mode.trim() {
        "fullscreen" => {
            let _ = window.set_fullscreen(true);
        }
        "maximized" => {
            let _ = window.maximize();
        }
        _ => {}
    }
}

pub fn handle_window(window: &Window, event: &WindowEvent) {
    let behavior = current_policy();
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            persist_window_mode(window);
            let quitting = QUIT_REQUESTED.swap(false, Ordering::AcqRel);
            if behavior.hides_on_close() && !quitting {
                api.prevent_close();
                let _ = window.hide();
            } else {
                close_unless_page_replies(window);
            }
        }
        // A minimize is delivered as a resize, on GTK without any size change.
        WindowEvent::Resized(_) => {
            let minimized = window.is_minimized().unwrap_or(false);
            let was = WAS_MINIMIZED.swap(minimized, Ordering::AcqRel);
            if minimized && !was && behavior.hides_on_minimize() {
                let _ = window.hide();
            } else if !minimized {
                persist_window_mode(window);
            }
        }
        _ => {}
    }
}

/// On macOS, clicking the Dock icon restores a window that is hidden in the tray.
pub fn handle_run(app: &AppHandle, event: RunEvent) {
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        show_window(app);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, event);
}

#[cfg(test)]
mod tests {
    use super::TrayPolicy;

    /// The window hides solely into an icon that is active: a tray that is unavailable
    /// or failed has to leave close and minimize unchanged.
    #[test]
    fn case_window_hides_only_into_a_live_icon() {
        let on = TrayPolicy {
            minimize: true,
            close: true,
            live: true,
        };
        assert!(on.hides_on_close() && on.hides_on_minimize());

        let no_icon = TrayPolicy { live: false, ..on };
        assert!(!no_icon.hides_on_close() && !no_icon.hides_on_minimize());

        let close_only = TrayPolicy {
            minimize: false,
            ..on
        };
        assert!(close_only.hides_on_close() && !close_only.hides_on_minimize());

        assert!(
            !TrayPolicy::DISABLED.hides_on_close() && !TrayPolicy::DISABLED.hides_on_minimize()
        );
    }
}
