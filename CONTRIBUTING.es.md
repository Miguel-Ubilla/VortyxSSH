# Contribuir a Vortyx SSH

[English](CONTRIBUTING.md) | **Español**

Guía para configurar el entorno de desarrollo, respetar las convenciones del proyecto y pasar todas las comprobaciones antes de abrir un PR o hacer commit.

---

## Requisitos y puesta en marcha

- **Rust** estable (≥ 1.90, edición 2024) con `clippy` y `rustfmt`.
- **Node.js** ≥ 22.22 y `npm`.
- **Linux**: `libwebkit2gtk-4.1-dev` y `libgtk-3-dev` (opcionalmente `openssh-sftp-server` para ejecutar localmente los tests SFTP de loopback).

Para arrancar la aplicación en modo desarrollo:

```bash
cd crates/vortyx-desktop/ui && npm ci
cd .. && ./ui/node_modules/.bin/tauri dev
```

---

## Arquitectura del proyecto

| Ruta                         | Responsabilidad                                                                                  |
| ---------------------------- | ------------------------------------------------------------------------------------------------ |
| `crates/vortyx-engine/`      | Motor sin UI: SSH, SFTP, configuración TOML, bóveda de llaves, métricas, backups y releases      |
| `crates/vortyx-desktop/`     | Aplicación Tauri 2: comandos IPC (`src/ipc/`), payloads, bandeja del sistema, ventana y permisos |
| `crates/vortyx-desktop/ui/`  | Frontend SvelteKit (`src/lib/{app,features,ui,shared,backend}`) y tests E2E (`e2e/`)             |
| `scripts/`                   | Guardas de higiene del repositorio y utilidades de empaquetado (AppImage)                        |

`vortyx-engine` es independiente de Tauri y de la interfaz gráfica: toda la lógica de red, criptografía y almacenamiento vive ahí.

---

## Comprobaciones obligatorias antes de cada commit

El CI (`.github/workflows/ci.yml`) ejecuta exactamente estos pasos en Ubuntu y Windows:

```bash
# 1. Higiene del repositorio (prohíbe .env, llaves privadas, *.tauri.key, etc.)
bash scripts/hygiene-guard.sh
bash scripts/hygiene-guard.test.sh

# 2. Frontend (en crates/vortyx-desktop/ui)
cd crates/vortyx-desktop/ui
npm run lint
npm run format:check
npm run check
npm run build
npm test
npx playwright test

# 3. Rust (en la raíz del workspace; requiere `npm run build` previo)
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

> **Nota:** `cargo test -p vortyx-desktop` necesita que `crates/vortyx-desktop/ui/build` exista (`npm run build`), porque Tauri embebe el frontend en el binario durante la compilación.

---

## Convenciones

### Rust
- **Edición 2024** y `clippy` sin advertencias (`-D warnings`). Los lints del workspace están definidos en el `Cargo.toml` raíz (`unsafe_op_in_unsafe_fn = "deny"`, `unused_must_use = "deny"`, `dbg_macro`/`todo`/`unimplemented = "deny"`).
- **Errores**: `thiserror` en `vortyx-engine` y `anyhow` en los bordes. Evita `unwrap()` en rutas de producción.
- **Multiplataforma**: el CI compila y ejecuta tests en Linux y Windows (`x86_64`). Si añades código o imports específicos de Unix/Windows, protégelos con `#[cfg(unix)]` o `#[cfg(windows)]` para no romper la compilación ni generar warnings en la otra plataforma.

### Frontend (Svelte 5 + Tailwind CSS v4)
- **Svelte 5** con runas (`$state`, `$derived`, `$props`), `{@attach}` en lugar de acciones y elementos HTML nativos (`<dialog>`, `popover`) antes que componentes propios.
- **Colores y tokens**: ningún `.svelte` puede llevar colores literales (`#...`, `rgb(...)`, etc.); usa siempre los tokens de `crates/vortyx-desktop/ui/src/app.css` (lo verifica `no-hardcoded-hex.test.ts`).
- **Internacionalización (i18n)**: todos los textos visibles deben añadirse en **inglés y español** en `crates/vortyx-desktop/ui/src/lib/shared/lang/catalog.ts` y mostrarse con `$tr(...)`.
- **Accesibilidad**: cada control interactivo debe tener un nombre accesible (`aria-label`, texto o `<label>`); las pruebas E2E de Playwright se apoyan en roles y nombres.

### Contrato IPC y compatibilidad de datos
- `crates/vortyx-desktop/ui/src/lib/backend/contract.ts` se **genera automáticamente** desde Rust con `specta`. Si modificas un comando `#[tauri::command]` o un payload, regénéralo ejecutando:
  ```bash
  REGEN_BINDINGS=1 cargo test -p vortyx-desktop regenerate_contract
  ```
- Los nombres de campo de `hosts.toml` y del JSON del IPC siguen la nomenclatura de SSH (`hostname`, `identity_file`, `proxy_jump`, `forwards`…) y **no se renombran**.
- El directorio de datos del usuario es `vortyx-desktop/` en el directorio de configuración del sistema (Linux: `~/.config/vortyx-desktop/`): no cambiar rutas ni formatos sin migración explícita.

---

## Seguridad e higiene

- Nunca commitear `.env`, `*.tauri.key`, llaves privadas ni cabeceras literales de llave privada (en placeholders de UI, concatenar cadenas en JS si es necesario).
- No modificar `plugins.updater.pubkey` en `crates/vortyx-desktop/tauri.conf.json` salvo rotación deliberada del par de claves del actualizador.

---

## Publicar una versión

Consulta la guía de releases en [AGENTS.md](AGENTS.md#5-publicar-una-versión).
