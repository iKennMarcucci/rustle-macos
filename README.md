# Rustle

Terminal para macOS escrita 100% en Rust: minimalista, rápida, liviana y totalmente personalizable, con una experiencia de usuario inspirada en Warp.

> **Estado: 0.1.0, primera versión.** Incluye la terminal con bloques de comandos, el editor de comandos, paneles divididos y la pestaña Sessions con historial. Jobs, Control, Alias, intellisense y ajustes llegarán en las siguientes versiones.

## Qué será Rustle

- **Bloques de comandos:** cada comando y su salida forman un bloque que puedes seleccionar, copiar y revisar. Los que fallan se marcan en rojo.
- **Editor de comandos propio** en cada panel: resaltado de sintaxis, subrayado rojo en comandos que no existen e intellisense (comandos, alias, rutas, subcomandos y flags) que puedes activar o desactivar por terminal.
- **Paneles divididos** dentro de cada sesión.
- **Sidebar con herramientas:**
  - **Sessions:** terminales abiertas e historial de sesiones, con borrado completo y verificable del almacenamiento.
  - **Jobs:** conjuntos de comandos que se ejecutan con play, pausa y stop, con variables, programación e historial de ejecuciones.
  - **Control:** conexiones SSH guardadas, con contraseñas y passphrases protegidas en el Llavero de macOS.
  - **Alias:** gestión visual de tus alias.
- **Renderizado por GPU** sincronizado con la frecuencia de tu monitor, y 0 % de CPU en reposo.
- **Temas** oscuro y claro, con importación de temas de Warp.
- Interfaz en **inglés y español**.

## Requisitos

- macOS 14 Sonoma o superior.
- Mac con Apple Silicon (M1 o posterior).

## Instalación

Rustle no está notarizado por Apple, así que macOS bloquea la app cuando la descargas con el navegador. La forma recomendada de instalarla es este comando: descarga la última versión de [GitHub Releases](https://github.com/iKennMarcucci/rustle-macos/releases), comprueba su checksum y la copia en `/Applications` (o en `~/Applications` si no tienes permiso de escritura en `/Applications`):

```bash
curl -fsSL https://raw.githubusercontent.com/iKennMarcucci/rustle-macos/main/packaging/install.sh | bash
```

Para instalar una versión concreta, incluidas las pre-releases:

```bash
curl -fsSL https://raw.githubusercontent.com/iKennMarcucci/rustle-macos/main/packaging/install.sh | RUSTLE_VERSION=v0.1.0-rc.1 bash
```

Ejecuta el mismo comando para actualizar.

### Instalación manual desde el DMG

1. Descarga `Rustle-<versión>-arm64.dmg` desde [GitHub Releases](https://github.com/iKennMarcucci/rustle-macos/releases), ábrelo y arrastra Rustle a Aplicaciones.
2. Abre Rustle. macOS mostrará «No se abrió "Rustle"»: pulsa **Listo**.
3. Ve a **Ajustes del Sistema → Privacidad y seguridad**, baja hasta **Seguridad** y pulsa **Abrir de todos modos** junto a «Se bloqueó Rustle para proteger tu Mac».
4. Vuelve a pulsar **Abrir de todos modos** e ingresa tu contraseña de administrador. Solo se pide la primera vez.

Si prefieres la terminal, este comando quita el bloqueo:

```bash
xattr -dr com.apple.quarantine /Applications/Rustle.app
```

## Desinstalar

Desde el menú **Rustle → Restablecer y borrar todos los datos…**, o desde la terminal, borra el historial de sesiones, los ajustes y los registros:

```bash
/Applications/Rustle.app/Contents/MacOS/rustle --purge-all-data
```

Después borra la app:

```bash
rm -rf /Applications/Rustle.app
```

## Compilar desde el código fuente

Necesitas Rust estable 1.100 o superior y Xcode con el componente Metal Toolchain:

```bash
xcodebuild -downloadComponent MetalToolchain
```

```bash
cargo run -p rustle
```

Para generar el `.app` y el DMG:

```bash
cargo xtask dmg
```

## Contribuir

Las ramas `main`, `develop`, `release/*` y `hotfix/*` están protegidas. Para contribuir, haz un fork, crea tu rama y abre un pull request hacia `develop`.

## Licencia

Rustle se distribuye bajo tu elección de cualquiera de estas licencias:

- MIT ([LICENSE-MIT](LICENSE-MIT))
- Apache License 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

Las licencias de componentes de terceros se detallan en [NOTICE](NOTICE).
