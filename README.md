<div align="center">

# Vortyx SSH

**English** | [Español](README.es.md)

### All your servers in a single window: dashboard, terminal, SFTP, and snippets.

<img src="assets/vortyx_dashboard.webp" alt="Vortyx SSH Dashboard" width="900">

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/Miguel-Ubilla/VortyxSSH?label=latest)](https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Miguel-Ubilla/VortyxSSH/ci.yml?branch=main)](https://github.com/Miguel-Ubilla/VortyxSSH/actions)

</div>

---

Vortyx SSH is a **cross-platform** desktop application (**Linux, Windows, and macOS**) built with Tauri 2, Svelte 5, and Rust for managing servers over SSH.

## Features

### Host Dashboard & Monitoring
- **Card or list view** with live status, filters (*all / online / warning / offline*), tag grouping, and drag-and-drop manual ordering.
- **Real-time metrics** (CPU, RAM, disk, load average, and uptime) with configurable refresh interval and per-host monitoring mode.
- **Custom host icons**: assign a PNG or JPG image to each server (automatically resized preserving aspect ratio) or use initials.
- **`~/.ssh/config` import**: detects your hosts (including `Include` directives and `ProxyJump` bastions) without modifying the original file.

### SSH Terminal & Snippets
- **Integrated terminal (`xterm.js`)** with session tabs, multiple color palettes, and automatic syntax highlighting for IPs, URLs, and logs.
- **Parameterized snippets**: save commands with `{{name}}` variables and run them across one or multiple hosts at once with live output.

### SFTP File Manager
- **Dual-pane browser (local ↔ remote)** to navigate directories, upload and download files or entire folders, overwrite files, cancel transfers, and drag and drop.

### Security, Keys & Tunnels
- **Startup password lock**: optional access password stored as an Argon2id hash with a blocking unlock prompt on launch (retry or quit) and configurable from *Settings → Security*.
- **SSH key vault**: store your private keys once and reuse them across any host; supports SSH agent (`ForwardAgent` / `IdentitiesOnly`) and host key verification against `known_hosts`.
- **Provisioning wizard**: installs your public key on the server and, if desired, disables password authentication with automatic verification and rollback.
- **SSH tunnels**: local port forwarding per host, with optional autostart.

### Backups & Workflow
- **Full export & import**: back up hosts, snippets, keys, and preferences into a single file, with **optional password encryption** (or without secrets for sharing).
- **Command palette (`Ctrl+K` / `⌘K`)** to quickly jump to hosts, sessions, and actions.
- **Privacy / streamer mode (`Ctrl+Shift+S`)**: masks real addresses and sensitive data with plausible fake values.
- **System tray & exit guard**: minimize or close to tray and confirm before quitting when sessions or tunnels are active.
- **Language selector & theme**: built-in language switcher (**English** and **Spanish**) and light/dark themes from *Settings*.
- **Built-in updater**: check and install new versions from *Settings → Updates* (signature or `SHA256SUMS` verified, with download, install, and restart).

## Installation

macOS and Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/Miguel-Ubilla/VortyxSSH/main/install.sh | sh
```

Or download the installer for your platform from [**Releases**](https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest):

| Platform       | File                                               |
| -------------- | -------------------------------------------------- |
| Linux x86_64   | `vortyx-desktop-x86_64.AppImage` / `.deb` / `.rpm` |
| Windows x86_64 | `vortyx-desktop-x86_64-setup.exe`                  |
| macOS          | `vortyx-desktop-<arch>-apple-darwin.dmg`           |

## User Data

Everything lives in your system configuration directory under `vortyx-desktop/`
(on Linux, `~/.config/vortyx-desktop/`): `hosts.toml`, `config.toml`, `snippets.toml`,
`keys.toml`, and `keys/`. Passwords and passphrases you enter are kept in memory only until the application closes; they are never written to disk.

## Development

Requirements: stable Rust (≥ 1.90), Node ≥ 22.22, and on Linux `libwebkit2gtk-4.1-dev` and `libgtk-3-dev`.

```bash
cd crates/vortyx-desktop/ui && npm ci
cd .. && ./ui/node_modules/.bin/tauri dev
```

Structure:

| Path                       | Contents                                                        |
| -------------------------- | --------------------------------------------------------------- |
| `crates/vortyx-engine`     | Headless core: SSH, SFTP, configuration, keys, releases         |
| `crates/vortyx-desktop`    | Tauri application: IPC commands, tray, window                   |
| `crates/vortyx-desktop/ui` | SvelteKit frontend (organized by feature)                       |

See [CONTRIBUTING.md](CONTRIBUTING.md) for pre-commit checks.

## License

[MIT](LICENSE)
