# Changelog

[English](CHANGELOG.md) | **Español**

Todos los cambios relevantes de Vortyx SSH se documentan en este archivo.
El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el proyecto usa
[versionado semántico](https://semver.org/lang/es/).

## 0.5.0 — 2026-12-29

### Añadido

- **Bloqueo con contraseña al iniciar**: protección opcional almacenada como hash Argon2id en `config.toml`, con pantalla de desbloqueo al abrir la app (con opción de reintentar o cerrar la aplicación) y sección Seguridad en Configuración para activarla, cambiarla o desactivarla.

### Cambiado

- **Diseño de Configuración**: reorganizada la vista de Configuración en dos columnas para aprovechar mejor el ancho de la ventana y reducir el scroll.

## 0.4.3 — 2026-12-29

### Añadido

- Botón «Actualizar y reiniciar» directamente en Configuración → Actualizaciones cuando se detecta una nueva versión disponible.

### Corregido

- Subida de carpetas por SFTP (`push_file`): ahora espera el vaciado y cierre (`shutdown`) del archivo remoto antes de dar por completada la transferencia.
- Compilación en Windows (`trust.rs` e `identities.rs`).

## 0.4.2 — 2026-12-29

### Añadido

- Icono propio para cada host: en el formulario de crear y editar se puede elegir una imagen PNG o
  JPG, que sustituye a las iniciales en la tarjeta. La imagen se reduce conservando su proporción (lado mayor de
  128 px, sin recortar) y se guarda como PNG en `hosts.toml` (campo `icon`).

### Corregido

- El menú «⋯» de las tarjetas del panel se cortaba en las tarjetas de la derecha y, tras hacer
  scroll, aparecía en otro sitio o no aparecía. Ahora se abre pegado a su propio botón, alineado a su
  borde derecho, y hacia arriba si el botón está cerca del borde inferior.

## 0.4.1 — 2026-12-29

### Cambiado

- Nuevo texto en el diálogo «Apoyar a Vortyx SSH»: «La herramienta SSH OpenSource definitiva.»,
  «Segura, moderna, sin planes de pago, sin anuncios. 100% Open Source» y «Si sientes ganas de ayudar».

### Corregido

- El diálogo de ejecutar un snippet mostraba muy pocos hosts, sobre todo si el snippet tenía
  parámetros. Ahora es más ancho y alto, los parámetros quedan fijos arriba y la lista de hosts ocupa
  el resto con su propio desplazamiento.

## 0.4.0 — 2026-12-29

Copias de seguridad de toda la configuración.

### Añadido

- **Exportar e importar la configuración** desde Ajustes → Copia de seguridad: hosts, snippets,
  llaves SSH, preferencias de actualización y de interfaz en un único archivo JSON. Al exportar se
  puede **proteger con contraseña** (mínimo 8 caracteres): el contenido se cifra con AES-256-GCM y la
  clave se deriva con Argon2id; solo entonces el archivo incluye contraseñas y llaves privadas. Sin
  contraseña el archivo queda legible y no las incluye.
- El archivo guarda la **versión de la app** que lo creó. Al importar se avisa si viene de una
  versión más antigua (lo añadido después conserva su valor actual) o de una más nueva (se recomienda
  actualizar antes; un formato ilegible para esta versión se rechaza). La versión se ve aun antes de
  escribir la contraseña.
- Importar **fusiona por nombre**: reemplaza los hosts y snippets homónimos y conserva el resto.

## 0.3.1 — 2026-12-29

### Cambiado

- El menú contextual de la terminal vuelve a incluir **Copiar** y **Pegar**, que la 0.3.0 había
  reemplazado. Los snippets pasan a un ítem «Snippets ›» que abre un submenú con los globales y los
  asignados a ese host. Con el teclado, la flecha derecha abre el submenú y la izquierda vuelve al
  menú principal.

## 0.3.0 — 2026-12-29

Snippets al alcance de la terminal.

### Añadido

- **Insertar un snippet desde la terminal**: con clic derecho sobre una terminal conectada aparece
  un menú de snippets con los globales y los asignados a ese host. Al elegir uno, el comando se
  escribe en el prompt sin ejecutarse; basta con pulsar Intro. Si declara parámetros `{{nombre}}`,
  un diálogo los pide antes de insertar. Cuando un programa (vim, tmux) captura el ratón, el menú
  se abre con Mayús + clic derecho.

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
