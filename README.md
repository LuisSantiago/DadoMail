<div align="center">
  <img src="app-icon.svg" width="100" alt="DadoMail">
  <h1>DadoMail</h1>
  <p>Todos tus correos, en un solo lugar.</p>
  <a href="https://github.com/LuisSantiago/DadoMail/actions"><img alt="Build" src="https://github.com/LuisSantiago/DadoMail/actions/workflows/build.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-8b5cf6"></a>
  <a href="CHANGELOG.md"><img alt="Version" src="https://img.shields.io/badge/version-0.1.0-8b5cf6"></a>
</div>

DadoMail es el cliente de correo de la suite Dado: gratuito, sin ánimo de lucro, sin telemetría y de código abierto. Una interfaz de escritorio ligera para Windows, macOS y Linux, sin navegador integrado.

> **0.1.0 · primera versión de desarrollo.** Las conexiones reales de Gmail, Outlook y otros proveedores deben validarse con cuentas autorizadas antes de una publicación estable. No existe aún una aplicación OAuth compartida registrada para DadoMail.

## Vista previa

![Bandeja de entrada en tema claro](docs/screenshots/mail-light.png)

[Modo oscuro](docs/screenshots/mail-dark.png) · [Redactar](docs/screenshots/mail-compose.png) · [Añadir cuenta](docs/screenshots/mail-account.png) · [Bienvenida](docs/screenshots/mail-welcome.png)

Las capturas utilizan cuentas y mensajes ficticios.

## Qué puedes hacer

- Añadir varias cuentas y ver sus mensajes en una bandeja unificada.
- Navegar por carpetas IMAP, destacar mensajes, marcar como leídos y mover a carpetas del servidor (cuando admite UID MOVE).
- Recibir correo con IMAP o POP3 y enviar con SMTP, siempre mediante TLS o STARTTLS.
- Buscar en las cabeceras sincronizadas por asunto, remitente y destinatarios (Ctrl+F / ⌘F).
- Redactar, responder, reenviar, utilizar CC y CCO, adjuntar ficheros y recuperar borradores locales.
- Guardar archivos adjuntos o exportar mensajes EML.
- Leer mensajes descargados sin conexión; actualizar la bandeja manualmente o cada 5, 15, 30 o 60 minutos.
- Usar tema claro u oscuro, español o inglés y la bienvenida común de la suite.

| Servicio | Autenticación | Recepción |
| --- | --- | --- |
| Gmail / Google Workspace | OAuth 2.0 configurable; contraseña de aplicación si está permitida | IMAP / POP3 |
| Outlook.com / Microsoft 365 | OAuth 2.0 configurable | IMAP / POP3 |
| Yahoo Mail | Contraseña de aplicación si está permitida | IMAP / POP3 |
| iCloud Mail | Contraseña específica de aplicación | IMAP |
| Otros proveedores | Usuario y contraseña o contraseña de aplicación | IMAP / POP3 personalizable |

El servicio debe permitir el protocolo elegido y el envío SMTP autenticado. La misma credencial se utiliza para recepción y envío. Para OAuth, consulta [la configuración de Google y Microsoft](docs/oauth.md).

## Redactar un mensaje

Selecciona una frase para darle formato desde **Texto** o cambiar su fuente, tamaño y color en **Estilo**. En **Párrafo** encontrarás títulos, citas, listas, sangría y alineación. Usa **Insertar** para añadir un enlace, una imagen local o una tabla sencilla. Para añadir tu firma, guárdala primero en **Ajustes** y elige **Insertar > Firma** al redactar.

Pulsa **Cc / Cco** para mostrar los campos de copia. Los borradores conservan el formato y los destinatarios. Ctrl+V pega los estilos compatibles y Ctrl+Mayús+V pega texto sin formato. Usa Ctrl+Z para deshacer y Ctrl+Mayús+Z para rehacer.

El editor utiliza Slint y Cosmic Text sin WebView. Los mensajes con formato incluyen texto plano y HTML. Las imágenes insertadas viajan dentro del correo como partes MIME vinculadas por Content-ID.

## Privacidad y rendimiento

Las contraseñas y tokens se guardan en el llavero del sistema. Si el llavero no está disponible, la app no guarda las credenciales en texto plano. La caché SQLite y los borradores permanecen en el equipo, **no están cifrados por DadoMail**: usa el cifrado de disco de tu sistema si necesitas protegerlos.

Se descargan cabeceras en lotes de 80 y el contenido completo bajo demanda. Los mensajes HTML se convierten en texto sin cargar imágenes externas, scripts ni píxeles de seguimiento. No se descargan todas las carpetas o cuerpos automáticamente. El límite de recepción es de 20 MiB y el de adjuntos salientes, 12 MiB en total.

POP3 no borra correos del servidor: las marcas y la papelera son locales. Los borradores y la copia de enviados de DadoMail son locales; las carpetas IMAP del servidor se pueden consultar por separado. La búsqueda es local, no es una búsqueda completa en el servidor. No hay aún vista HTML enriquecida, conversaciones agrupadas, calendarios, filtros automáticos, o sincronización IMAP IDLE. No se reintenta automáticamente el envío SMTP, para evitar duplicados cuando el resultado es incierto.

La comprobación de versiones utiliza el servicio Dado API (`application_releases?limit=20`); los enlaces de actualización se limitan a artefactos de este repositorio en GitHub. No se ejecutan actualizaciones descargadas automáticamente. Los formularios de soporte sólo envían lo que el usuario decide comunicar; para habilitarlos debe configurarse `DADO_FEEDBACK_APP_ID` con el ID real de DadoMail en el API. Hasta entonces utiliza [Issues](https://github.com/LuisSantiago/DadoMail/issues).

## Descargar o compilar

Los [artefactos de GitHub Actions](https://github.com/LuisSantiago/DadoMail/actions) incluyen ZIP portátil y MSIX sin firmar (Windows x64), DEB y TAR.GZ (Linux x64), DMG (macOS Apple Silicon e Intel). Los MSIX de prueba no tienen identidad de Partner Center. Los DMG usan firma ad hoc, no están notarizados. Consulta [Windows Store](docs/windows-store.md).

Requiere Rust 1.95 o superior. En Linux instala las dependencias de desarrollo y usa un servicio Secret Service para el llavero.

```bash
sudo apt install pkg-config libfontconfig1-dev libxkbcommon-dev libx11-dev libxcb1-dev libwayland-dev libdbus-1-dev libssl-dev
cargo test --locked --manifest-path native/Cargo.toml
cargo run --release --locked --manifest-path native/Cargo.toml
```

En Windows y macOS instala Rust y las herramientas de compilación habituales (Visual Studio Build Tools o Xcode Command Line Tools) y ejecuta los comandos de Cargo. La compilación de CI verifica que no se incluyan dependencias de WebView.

## Suite Dado

[DadoPass](https://github.com/LuisSantiago/DadoPass) · [DadoNotes](https://github.com/LuisSantiago/DadoNotes) · [DadoDatabase](https://github.com/LuisSantiago/DadoDatabase)

[Historial de cambios](CHANGELOG.md) · [Licencia MIT](LICENSE)
