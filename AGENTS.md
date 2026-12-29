# Vortyx SSH — Reglas para agentes y guía de releases

Reglas obligatorias para cualquier agente de IA o desarrollador que modifique **Vortyx SSH**, publique
versiones o toque el CI y el actualizador.

---

## 1. Identidad del proyecto (no revertir)

- **Producto:** `Vortyx SSH` (solo escritorio; no existe versión TUI y no debe reintroducirse).
- **Crates:** `vortyx-engine` (lógica sin UI) y `vortyx-desktop` (Tauri).
- **Binario y artefactos:** `vortyx-desktop`; los instaladores se publican como `vortyx-desktop-<destino>.<ext>`.
- **Identificador Tauri:** `dev.vortyx.desktop`.
- **Directorio de datos:** `vortyx-desktop/` dentro del directorio de configuración del sistema
  (Linux: `~/.config/vortyx-desktop/`) con `hosts.toml`, `config.toml`, `snippets.toml`, `keys.toml` y `keys/`.
  No cambiar sin una migración explícita: ahí viven los datos del usuario.
- **Repositorio:** `https://github.com/Miguel-Ubilla/VortyxSSH`.
- **Licencia:** MIT.
- Los nombres de campo de `hosts.toml` y del JSON del IPC (`hostname`, `identity_file`, `proxy_jump`,
  `forwards`…) siguen la nomenclatura de SSH y **no se renombran**.

## 2. Estructura

| Ruta | Contenido |
|------|-----------|
| `crates/vortyx-engine/` | SSH, SFTP, configuración, llaves, releases |
| `crates/vortyx-desktop/` | Comandos IPC (`src/ipc/`), bandeja, ventana, `tauri.conf.json`, capabilities |
| `crates/vortyx-desktop/ui/` | SvelteKit: `src/lib/{app,features,ui,shared,backend}` y `e2e/` |

`ui/src/lib/backend/contract.ts` se **genera** desde Rust:
`REGEN_BINDINGS=1 cargo test -p vortyx-desktop regenerate_contract`.

## 3. Comprobaciones obligatorias antes de commit / push

El CI (`.github/workflows/ci.yml`) falla si alguna no pasa:

```bash
bash scripts/hygiene-guard.sh
bash scripts/hygiene-guard.test.sh

cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # requiere `npm run build` previo en ui/

cd crates/vortyx-desktop/ui
npm run lint
npm run format:check
npm run check
npm run build
npm test
npx playwright test
```

## 4. Seguridad e higiene

- Nunca commitear `.env`, `*.tauri.key`, llaves privadas ni cabeceras literales de llave privada
  (en placeholders de UI, concatenar en JS).
- La clave privada del actualizador vive **fuera del repo** (`~/.tauri/vortyx-desktop.key`) y en el secret
  de GitHub `TAURI_SIGNING_PRIVATE_KEY`. No modificar `plugins.updater.pubkey` en
  `crates/vortyx-desktop/tauri.conf.json` salvo que se rote deliberadamente el par.
- Ningún `.svelte` lleva colores literales: usar los tokens de `ui/src/app.css`.
- No subir nada a GitHub (push, tags) sin que el responsable lo pida.

## 5. Publicar una versión

1. Subir `X.Y.Z` de forma consistente en:
   - `Cargo.toml` → `[workspace.package].version`
   - `crates/vortyx-desktop/ui/package.json` → `version`
   - `CHANGELOG.md` → nueva sección `## X.Y.Z — AAAA-MM-DD` (el workflow extrae ese bloque para las notas).
2. `cargo check` para refrescar `Cargo.lock`.
3. Commit, `git tag vX.Y.Z`, `git push && git push --tags`.

`.github/workflows/release.yml` toma la versión de `Cargo.toml`: un tag sin haberla subido deja a la app
instalada sin detectar la actualización.

### Qué hace el release
Compila los instaladores (`.deb`, `.AppImage`, `.rpm`, `.exe`, `.dmg`), los firma con
`TAURI_SIGNING_PRIVATE_KEY`, genera `SHA256SUMS` y `latest.json` y lo publica en GitHub Releases.
La app consulta `releases/latest` y `tauri-plugin-updater` descarga
`https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest/download/latest.json`.

### Compilar e instalar el `.deb` en local (Linux)
Los datos de `~/.config/vortyx-desktop/` se conservan al reinstalar:

```bash
cd crates/vortyx-desktop && ./ui/node_modules/.bin/tauri build --bundles deb
sudo apt install --reinstall "./target/release/bundle/deb/Vortyx SSH_0.4.2_amd64.deb"
```
(Sustituir `0.4.1` por la versión de `Cargo.toml`.)

### Requisito único en GitHub
Secret `TAURI_SIGNING_PRIVATE_KEY` con el contenido de `~/.tauri/vortyx-desktop.key`.
