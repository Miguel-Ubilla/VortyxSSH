# Contribuir a Vortyx SSH

## Comprobaciones antes de cada commit

El CI ejecuta exactamente esto; si falla algo en local, fallará allí.

```bash
# Higiene del repositorio (prohíbe .env, llaves privadas, *.tauri.key)
bash scripts/hygiene-guard.sh
bash scripts/hygiene-guard.test.sh

# Rust
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Frontend (en crates/vortyx-desktop/ui)
npm run lint
npm run format:check
npm run check
npm run build
npm test
npx playwright test
```

`cargo test -p vortyx-desktop` necesita que el frontend esté compilado (`npm run build`),
porque Tauri lo embebe en el binario.

## Convenciones

- **Rust**: edición 2024, `clippy` sin avisos, errores con `thiserror` en el motor y `anyhow` en los
  bordes. Sin `unwrap()` en rutas de producción. Los lints del workspace están en el `Cargo.toml` raíz.
- **Svelte**: Svelte 5 con runas (`$state`, `$derived`, `$props`), `{@attach}` en lugar de acciones y
  elementos nativos (`<dialog>`, `popover`) antes que componentes propios.
- **Colores**: ningún `.svelte` puede llevar colores literales; usa los tokens de `src/app.css`
  (lo comprueba `no-hardcoded-hex.test.ts`).
- **Accesibilidad**: cada control con nombre accesible; los e2e se apoyan en roles y nombres.
- **Contrato IPC**: `ui/src/lib/backend/contract.ts` se genera desde Rust. Tras cambiar un comando
  o payload: `REGEN_BINDINGS=1 cargo test -p vortyx-desktop regenerate_contract`.
- Los nombres de campo de `hosts.toml` y del JSON del IPC siguen la nomenclatura de SSH
  (`hostname`, `identity_file`, `proxy_jump`…): no se renombran.

## Publicar una versión

Ver [AGENTS.md](AGENTS.md#publicar-una-versión).
