<div align="center">

# Vortyx SSH

[English](README.md) | **Español**

### Todos tus servidores en una sola ventana: panel, terminal, SFTP y snippets.

<img src="assets/vortyx_dashboard.webp" alt="Panel de Vortyx SSH" width="900">

[![Licencia: MIT](https://img.shields.io/badge/licencia-MIT-blue.svg)](LICENSE)
[![Última versión](https://img.shields.io/github/v/release/Miguel-Ubilla/VortyxSSH?label=última)](https://github.com/Miguel-Ubilla/VortyxSSH/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Miguel-Ubilla/VortyxSSH/ci.yml?branch=main)](https://github.com/Miguel-Ubilla/VortyxSSH/actions)

</div>

---

Vortyx SSH es una aplicación de escritorio **multiplataforma** (**Linux, Windows y macOS**) construida con Tauri 2, Svelte 5 y Rust para administrar servidores por SSH.

## Características

### Panel de hosts y monitorización
- **Vista en tarjetas o lista** con estado en vivo, filtros (*todos / en línea / alerta / sin conexión*), agrupación por etiqueta y orden manual arrastrable.
- **Métricas en tiempo real** (CPU, RAM, disco, carga promedio y *uptime*) con intervalo de refresco configurable y modo de monitorización por host.
- **Iconos personalizados por host**: asigna una imagen PNG o JPG a cada servidor (redimensionada automáticamente preservando su proporción) o usa iniciales.
- **Importación desde `~/.ssh/config`**: detecta tus hosts (incluyendo `Include` y saltos por bastión `ProxyJump`) sin modificar el archivo original.

### Terminal SSH y Snippets
- **Terminal integrada (`xterm.js`)** con pestañas de sesión, múltiples paletas de color y resaltado automático de IPs, URLs y logs.
- **Snippets parametrizados**: guarda comandos con variables `{{nombre}}` y ejecútalos sobre uno o varios hosts a la vez viendo su salida.

### Gestor de archivos SFTP
- **Doble panel (local ↔ remoto)** para explorar directorios, subir y descargar archivos o carpetas completas, reemplazar archivos, cancelar transferencias y arrastrar y soltar.

### Seguridad, llaves y túneles
- **Bloqueo con contraseña al iniciar**: protección opcional almacenada como hash Argon2id con pantalla de desbloqueo al abrir la app (reintentar o cerrar) y configurable desde *Configuración → Seguridad*.
- **Bóveda de llaves SSH**: guarda tus llaves privadas una vez y reutilízalas en cualquier host; compatible con agente SSH (`ForwardAgent` / `IdentitiesOnly`) y verificación de hosts en `known_hosts`.
- **Asistente de aprovisionamiento**: instala tu llave pública en el servidor y, si lo deseas, desactiva el acceso por contraseña con comprobación y reversión automática.
- **Túneles SSH**: reenvío local de puertos por host, con inicio automático opcional.

### Copias de seguridad y flujo de trabajo
- **Exportación e importación completa**: respalda hosts, snippets, llaves y preferencias en un único archivo, con **cifrado opcional mediante contraseña** (o sin secretos para compartir).
- **Paleta de comandos (`Ctrl+K` / `⌘K`)** para saltar rápidamente a hosts, sesiones y acciones.
- **Modo privacidad / streamer (`Ctrl+Shift+S`)**: enmascara direcciones reales y datos sensibles con valores verosímiles.
- **Bandeja del sistema y protección al salir**: minimiza o cierra a la bandeja y pide confirmación si hay sesiones o túneles activos.
- **Selector de idioma y tema**: selector de idioma integrado (**Español** e **Inglés**) y tema claro/oscuro desde *Configuración*.
- **Actualizador integrado**: comprueba e instala nuevas versiones desde *Configuración → Actualizaciones* (verificada por firma o `SHA256SUMS`, con descarga, instalación y reinicio).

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

Consulta [CONTRIBUTING.es.md](CONTRIBUTING.es.md) para las comprobaciones previas a un commit.

## Licencia

[MIT](LICENSE)
