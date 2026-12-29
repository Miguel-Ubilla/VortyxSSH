# Changelog

Todos los cambios relevantes de Vortyx SSH se documentan en este archivo.
El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el proyecto usa
[versionado semántico](https://semver.org/lang/es/).

## 0.2.0 — 2026-12-29

Mejoras de uso en el explorador de archivos SFTP.

### Añadido

- **Menú contextual** al hacer clic derecho en una fila: en el panel remoto ofrece Descargar,
  Renombrar y Eliminar (con varias filas marcadas, Eliminar actúa sobre todas); en el panel local,
  Subir. Reemplaza el menú del navegador y se maneja también con el teclado.
- **Navegación en la cabecera de cada panel**: Atrás, Adelante y Subir un nivel, con un historial
  independiente para el panel local y el remoto.

### Cambiado

- Abrir una carpeta o previsualizar un archivo ahora requiere doble clic (o Intro). Un solo clic
  solo resalta la fila.

## 0.1.0 — 2026-12-29

Primera versión de Vortyx SSH como aplicación exclusivamente de escritorio.

### Añadido

- **Panel de hosts** en tarjetas con estado en vivo, filtros (todos / en línea / alerta / sin conexión),
  vista de rejilla o lista, agrupación por etiqueta y orden manual por arrastre.
- **Terminal integrada** con pestañas de sesión, temas de color y resaltado de IP, URL y registros.
- **Gestor de archivos SFTP** de doble panel con transferencias, reemplazos y arrastrar y soltar.
- **Llaves SSH**: almacén de llaves privadas reutilizables y asistente que instala la llave en el
  servidor y, opcionalmente, desactiva el acceso por contraseña con reversión automática.
- **Snippets** con parámetros `{{nombre}}`, ejecutables en varios hosts a la vez.
- **Túneles** de reenvío local de puertos, con inicio automático opcional.
- **Paleta de comandos** (`Ctrl+K` / `⌘K`) para saltar a hosts, sesiones y acciones.
- **Modo streamer** (`Ctrl+Shift+S`) que enmascara direcciones reales con valores falsos verosímiles.
- Importación de hosts desde `~/.ssh/config` sin modificar ese archivo.
- Tema claro y oscuro, e interfaz en español e inglés.
- Bandeja del sistema y barra de ventana propia (minimizar, maximizar y cerrar).
- Actualizaciones firmadas distribuidas mediante GitHub Releases.
- Instaladores para Linux (`.deb`, `.AppImage`, `.rpm`) y Windows (`-setup.exe`).

### Cambiado

- Interfaz rediseñada: barra superior segmentada, tarjetas en rejilla, esquinas cuadradas y tema
  oscuro por defecto.
- El proyecto se organiza en dos crates, `vortyx-engine` (lógica sin interfaz) y `vortyx-desktop`
  (aplicación Tauri), con el frontend agrupado por funcionalidades.
- Identificador de la aplicación `dev.vortyx.desktop` y directorio de datos `vortyx-desktop/`
  (en Linux, `~/.config/vortyx-desktop/`).
- Las contraseñas y frases de paso se conservan solo en memoria hasta cerrar la aplicación.

### Eliminado

- La versión de terminal (TUI): el producto se distribuye únicamente como aplicación de escritorio.
