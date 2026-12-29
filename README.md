<div align="center">

# Vortyx SSH

### Todos tus servidores en una sola ventana: panel, terminal, SFTP y snippets.

<img src="assets/screenshot.webp" alt="Panel de Vortyx SSH" width="900">

[![Licencia: MIT](https://img.shields.io/badge/licencia-MIT-blue.svg)](LICENSE)
[![Última versión](https://img.shields.io/github/v/release/Miguel-Ubilla/VortyxSSH?label=última)](https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Miguel-Ubilla/VortyxSSH/ci.yml?branch=main)](https://github.com/Miguel-Ubilla/VortyxSSH/actions)

</div>

---

Vortyx SSH es una aplicación de escritorio (Tauri 2 + Svelte 5 + Rust) para administrar
servidores por SSH.

## Qué hace

- **Panel de hosts** en tarjetas con estado en vivo, filtros (todos / en línea / alerta / sin conexión),
  vista de rejilla o lista, agrupación por etiqueta y orden manual arrastrable.
- **Terminal integrada** (xterm.js) con pestañas de sesión, temas de color y resaltado de IP/URL/logs.
- **Gestor de archivos SFTP** de doble panel con transferencias, reemplazos y arrastrar y soltar.
- **Llaves SSH**: guarda llaves privadas una vez y úsalas en cualquier host; asistente que instala la
  llave en el servidor y, si lo pides, desactiva el acceso por contraseña con reversión automática.
- **Snippets**: comandos guardados con parámetros `{{nombre}}`, ejecutables en varios hosts a la vez.
- **Túneles** (reenvío local de puertos), con inicio automático opcional.
- **Paleta de comandos** (`Ctrl+K` / `⌘K`) para saltar a hosts, sesiones y acciones.
- **Modo streamer** (`Ctrl+Shift+S`): enmascara direcciones reales con valores falsos verosímiles.
- Importa los hosts de `~/.ssh/config` sin modificarlo. Tema claro/oscuro, español e inglés.
- Actualizaciones firmadas desde GitHub Releases.

## Instalación

macOS y Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/Miguel-Ubilla/VortyxSSH/main/install.sh | sh
```

O descarga el archivo de tu plataforma desde [**Releases**](https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest):

| Plataforma     | Archivo                                            |
| -------------- | -------------------------------------------------- |
| Linux x86_64   | `vortyx-desktop-x86_64.AppImage` / `.deb` / `.rpm` |
| Windows x86_64 | `vortyx-desktop-x86_64-setup.exe`                  |
| macOS          | `vortyx-desktop-<arquitectura>-apple-darwin.dmg`   |

## Datos del usuario

Todo vive en el directorio de configuración del sistema, en `vortyx-desktop/`
(en Linux, `~/.config/vortyx-desktop/`): `hosts.toml`, `config.toml`, `snippets.toml`,
`keys.toml` y `keys/`. Las contraseñas y frases de paso que escribes se conservan solo en memoria hasta cerrar la aplicación; nunca se escriben en disco.

## Desarrollo

Requisitos: Rust estable (≥ 1.90), Node ≥ 22.22 y, en Linux, `libwebkit2gtk-4.1-dev` y `libgtk-3-dev`.

```bash
cd crates/vortyx-desktop/ui && npm ci
cd .. && ./ui/node_modules/.bin/tauri dev
```

Estructura:

| Ruta                       | Contenido                                                       |
| -------------------------- | --------------------------------------------------------------- |
| `crates/vortyx-engine`     | Lógica sin interfaz: SSH, SFTP, configuración, llaves, releases |
| `crates/vortyx-desktop`    | Aplicación Tauri: comandos IPC, bandeja, ventana                |
| `crates/vortyx-desktop/ui` | Frontend SvelteKit (organizado por funcionalidades)             |

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) para las comprobaciones previas a un commit.

## Licencia

[MIT](LICENSE)
