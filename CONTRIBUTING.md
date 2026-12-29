# Contributing to Vortyx SSH

**English** | [Español](CONTRIBUTING.es.md)

Guide to setting up the development environment, following project conventions, and passing all checks before opening a PR or committing.

---

## Requirements & Getting Started

- **Rust** stable (≥ 1.90, 2024 edition) with `clippy` and `rustfmt`.
- **Node.js** ≥ 22.22 and `npm`.
- **Linux**: `libwebkit2gtk-4.1-dev` and `libgtk-3-dev` (optionally `openssh-sftp-server` to run loopback SFTP tests locally).

To start the application in development mode:

```bash
cd crates/vortyx-desktop/ui && npm ci
cd .. && ./ui/node_modules/.bin/tauri dev
```

---

## Workspace Architecture

| Path                         | Responsibility                                                                                |
| ---------------------------- | --------------------------------------------------------------------------------------------- |
| `crates/vortyx-engine/`      | Headless core: SSH, SFTP, TOML configuration, key vault, metrics, backups, and releases       |
| `crates/vortyx-desktop/`     | Tauri 2 application: IPC commands (`src/ipc/`), payloads, system tray, window, and permissions |
| `crates/vortyx-desktop/ui/`  | SvelteKit frontend (`src/lib/{app,features,ui,shared,backend}`) and E2E tests (`e2e/`)        |
| `scripts/`                   | Repository hygiene guards and packaging utilities (AppImage)                                  |

`vortyx-engine` has no dependency on Tauri or the UI: all networking, cryptography, and storage logic lives there.

---

## Mandatory Checks Before Every Commit

CI (`.github/workflows/ci.yml`) runs these exact steps on Ubuntu and Windows:

```bash
# 1. Repository hygiene (forbids .env, private keys, *.tauri.key, etc.)
bash scripts/hygiene-guard.sh
bash scripts/hygiene-guard.test.sh

# 2. Frontend (in crates/vortyx-desktop/ui)
cd crates/vortyx-desktop/ui
npm run lint
npm run format:check
npm run check
npm run build
npm test
npx playwright test

# 3. Rust (at the workspace root; requires a prior `npm run build`)
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

> **Note:** `cargo test -p vortyx-desktop` requires `crates/vortyx-desktop/ui/build` to exist (`npm run build`), because Tauri embeds the frontend into the binary at compile time.

---

## Conventions

### Rust
- **2024 edition** and `clippy` with zero warnings (`-D warnings`). Workspace lints are defined in the root `Cargo.toml` (`unsafe_op_in_unsafe_fn = "deny"`, `unused_must_use = "deny"`, `dbg_macro`/`todo`/`unimplemented = "deny"`).
- **Errors**: `thiserror` in `vortyx-engine` and `anyhow` at the boundaries. Avoid `unwrap()` in production paths.
- **Cross-platform**: CI builds and tests on both Linux and Windows (`x86_64`). Gate platform-specific code or imports with `#[cfg(unix)]` or `#[cfg(windows)]` so the other target does not fail to compile or emit warnings.

### Frontend (Svelte 5 + Tailwind CSS v4)
- **Svelte 5** with runes (`$state`, `$derived`, `$props`), `{@attach}` instead of actions, and native HTML elements (`<dialog>`, `popover`) over custom widgets.
- **Colors & tokens**: no `.svelte` file may contain literal colors (`#...`, `rgb(...)`, etc.); always use tokens from `crates/vortyx-desktop/ui/src/app.css` (enforced by `no-hardcoded-hex.test.ts`).
- **Internationalization (i18n)**: all user-facing strings must be added in **both English and Spanish** in `crates/vortyx-desktop/ui/src/lib/shared/lang/catalog.ts` and rendered via `$tr(...)`.
- **Accessibility**: every interactive control must have an accessible name (`aria-label`, text, or `<label>`); Playwright E2E tests rely on roles and accessible names.

### IPC Contract & Data Compatibility
- `crates/vortyx-desktop/ui/src/lib/backend/contract.ts` is **auto-generated** from Rust using `specta`. Whenever you change a `#[tauri::command]` or payload, regenerate it with:
  ```bash
  REGEN_BINDINGS=1 cargo test -p vortyx-desktop regenerate_contract
  ```
- Field names in `hosts.toml` and IPC JSON follow SSH naming (`hostname`, `identity_file`, `proxy_jump`, `forwards`…) and **must not be renamed**.
- User data lives in `vortyx-desktop/` inside the system config directory (Linux: `~/.config/vortyx-desktop/`): do not change paths or formats without an explicit migration.

---

## Security & Hygiene

- Never commit `.env`, `*.tauri.key`, private keys, or literal private-key headers (in UI placeholders, concatenate strings in JS if needed).
- Do not modify `plugins.updater.pubkey` in `crates/vortyx-desktop/tauri.conf.json` unless intentionally rotating the updater keypair.

---

## Releasing a New Version

See the release guide in [AGENTS.md](AGENTS.md#5-publicar-una-versión).
