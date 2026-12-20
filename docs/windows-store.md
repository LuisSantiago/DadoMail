# Windows y Microsoft Store

El workflow genera el ejecutable Windows x64, un ZIP portátil y un MSIX sin firmar. Si no existen variables de identidad, el paquete se marca `TEST-IDENTITY` y no se debe enviar a Partner Center.

Configura estas variables en Settings > Secrets and variables > Actions > Variables:

- `STORE_PACKAGE_NAME`: campo Name de Partner Center.
- `STORE_PUBLISHER`: campo Publisher exacto.
- `STORE_PUBLISHER_DISPLAY_NAME`: nombre público de editor.
- `STORE_PACKAGE_VERSION`: opcional, versión numérica Store de cuatro componentes, el último 0. El primer componente debe ser mayor que 0. Mantén versiones crecientes.

El script comprueba la identidad, empaqueta con MakeAppx, vuelve a descomprimir y compara el hash del binario. El manifiesto declara la aplicación de escritorio de confianza completa y acceso a Internet. Para probar fuera de Store utiliza un certificado de prueba de confianza instalado sólo en tus equipos, cuyo sujeto coincida exactamente con el Publisher. No distribuyas un certificado privado ni claves. Para distribución por Store, sigue la firma y certificación de Partner Center.

No se considera Store-ready hasta probar instalación y actualización en Windows, comprobar los permisos y llavero en el paquete real y completar la validación del Store.

Ejecutar en Windows con Windows SDK y Rust:

```powershell
cargo build --release --locked --manifest-path native/Cargo.toml --target x86_64-pc-windows-msvc
./scripts/package-msix.ps1
```
