# Changelog

**English** | [Español](CHANGELOG.es.md)

All notable changes to Vortyx SSH are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project adheres to
[Semantic Versioning](https://semver.org/).

## 0.5.2 — 2026-12-29

### Fixed

- **macOS auto-updater**: enabled `app` bundle target alongside `dmg` in the release workflow and attached the `.app.tar.gz` and `.app.tar.gz.sig` updater artifacts so `latest.json` includes `darwin-aarch64` and `darwin-x86_64`.

## 0.5.1 — 2026-12-29

### Changed

- **Settings → About**: added a short description noting that Vortyx SSH is a cross-platform desktop app built with Rust, Svelte, and Tauri.
- **Top bar**: updated the «Support Vortyx SSH» button icon from a heart to the GitHub icon.

## 0.5.0 — 2026-12-29

### Added

- **Startup app password lock**: optional password protection stored as an Argon2id hash in `config.toml`, with a blocking unlock prompt on launch (allowing retry or closing the app) and a Security section in Settings to enable, change, or disable it.

### Changed

- **Settings layout**: reorganized Settings into a two-column layout on desktop to use window width better and reduce scrolling.

## 0.4.3 — 2026-12-29

### Added

- «Update & restart» button directly in Settings → Updates when a new version is detected.

### Fixed

- SFTP folder uploads (`push_file`): now waits for the remote file to flush and close (`shutdown`) before reporting the transfer as complete.
- Windows build (`trust.rs` and `identities.rs`).

## 0.4.2 — 2026-12-29

### Added

- Custom icon per host: in the create and edit form you can pick a PNG or JPG image, replacing the
  initials on the card. The image is downscaled preserving aspect ratio (max side 128 px, no
  cropping) and stored as PNG in `hosts.toml` (`icon` field).

### Fixed

- The «⋯» card menu on the dashboard was clipped on rightmost cards and, after scrolling, opened in
  the wrong position or failed to appear. It now opens anchored to its own button, right-aligned, and
  upwards when close to the bottom edge.

## 0.4.1 — 2026-12-29

### Changed

- Updated copy in the «Support Vortyx SSH» dialog: «The ultimate OpenSource SSH tool.»,
  «Secure, modern, no paid plans, no ads. 100% Open Source», and «If you feel like helping».

### Fixed

- The snippet runner dialog showed very few hosts, especially when the snippet declared parameters.
  It is now wider and taller, with parameters pinned at the top and the host list taking the
  remaining space with its own scroll.

## 0.4.0 — 2026-12-29

Full configuration backups.

### Added

- **Export and import configuration** from Settings → Backup: hosts, snippets, SSH keys, update
  preferences, and UI preferences in a single JSON file. When exporting, you can **protect it with a
  password** (minimum 8 characters): contents are encrypted with AES-256-GCM and the key is derived
  with Argon2id; only then does the file include passwords and private keys. Without a password the
  file stays plain text and excludes secrets.
- The file stores the **app version** that created it. On import, it warns if it comes from an older
  version (newly added settings keep their current values) or a newer one (updating first is
  recommended; an unreadable format for this version is rejected). The version is shown even before
  entering the password.
- Importing **merges by name**: replaces matching hosts and snippets while preserving the rest.

## 0.3.1 — 2026-12-29

### Changed

- The terminal context menu brings back **Copy** and **Paste**, which 0.3.0 had replaced. Snippets
  move into a «Snippets ›» item that opens a submenu with global snippets and those assigned to
  that host. Using the keyboard, Right arrow opens the submenu and Left arrow returns to the main
  menu.

## 0.3.0 — 2026-12-29

Snippets right inside the terminal.

### Added

- **Insert a snippet from the terminal**: right-clicking on a connected terminal opens a snippet menu
  with global snippets and those assigned to that host. Selecting one types the command at the prompt
  without executing it; just press Enter. If it declares `{{name}}` parameters, a dialog prompts for
  them before inserting. When a program (vim, tmux) captures the mouse, open the menu with
  Shift + right-click.

## 0.2.0 — 2026-12-29

Usability improvements in the SFTP file browser.

### Added

- **Context menu** on right-clicking a row: in the remote pane it offers Download, Rename, and Delete
  (with multiple rows selected, Delete acts on all of them); in the local pane, Upload. Replaces the
  browser menu and also supports keyboard navigation.
- **Navigation in each pane header**: Back, Forward, and Up one level, with independent history for
  the local and remote panes.

### Changed

- Opening a folder or previewing a file now requires double-click (or Enter). A single click only
  highlights the row.

## 0.1.0 — 2026-12-29

First release of Vortyx SSH as a desktop-only application.

### Added

- **Host dashboard** in cards with live status, filters (all / online / warning / offline), grid or
  list view, tag grouping, and drag-and-drop manual ordering.
- **Integrated terminal** with session tabs, color themes, and highlighting for IPs, URLs, and logs.
- **Dual-pane SFTP file manager** with transfers, overwrites, and drag and drop.
- **SSH keys**: reusable private key vault and wizard that installs the key on the server and
  optionally disables password authentication with automatic rollback.
- **Snippets** with `{{name}}` parameters, runnable across multiple hosts at once.
- **Tunnels** for local port forwarding, with optional autostart.
- **Command palette** (`Ctrl+K` / `⌘K`) to jump to hosts, sessions, and actions.
- **Streamer mode** (`Ctrl+Shift+S`) that masks real addresses with plausible fake values.
- Host import from `~/.ssh/config` without modifying that file.
- Light and dark themes, and interface in English and Spanish.
- System tray and custom window title bar (minimize, maximize, and close).
- Signed updates distributed via GitHub Releases.
- Installers for Linux (`.deb`, `.AppImage`, `.rpm`) and Windows (`-setup.exe`).

### Changed

- Redesigned UI: segmented top bar, grid cards, square corners, and dark theme by default.
- The project is split into two crates, `vortyx-engine` (headless logic) and `vortyx-desktop`
  (Tauri application), with the frontend organized by feature.
- Application identifier `dev.vortyx.desktop` and data directory `vortyx-desktop/`
  (on Linux, `~/.config/vortyx-desktop/`).
- Passwords and passphrases are kept in memory only until the application exits.

### Removed

- The terminal UI (TUI) version: the product is now distributed exclusively as a desktop application.
