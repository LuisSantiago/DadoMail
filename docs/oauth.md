# Conectar Gmail y Microsoft con OAuth

DadoMail usa el flujo de autorización de una aplicación de escritorio: código de autorización con PKCE, estado aleatorio, navegador del sistema y devolución por loopback. Las contraseñas y los tokens se almacenan sólo en el llavero. No hay un intermediario que reciba las credenciales de los usuarios.

## Google

1. Crea un proyecto en Google Cloud y configura la pantalla de consentimiento y usuarios de prueba.
2. Crea un cliente OAuth del tipo **Desktop app**.
3. Copia el ID del cliente en el formulario de Gmail en DadoMail o en la variable de repositorio de Actions `DADO_GOOGLE_CLIENT_ID`.
4. Si el cliente de escritorio requiere su client secret, introdúcelo en el campo del formulario (se guarda en el llavero, no en la configuración ni en GitHub).
5. Autoriza el alcance `https://mail.google.com/`, necesario para el acceso mediante IMAP, POP y SMTP. Elige la cuenta correcta en el navegador; DadoMail verifica recepción y envío antes de guardarla.

Se usa una devolución directa al loopback `http://127.0.0.1:<puerto>/dadomail`. Las apps públicas que usan alcances restringidos pueden necesitar verificación de Google y cumplir sus políticas. Durante desarrollo, usa cuentas de prueba autorizadas.

Si Google lo permite para tu cuenta, puedes elegir Password y usar una contraseña de aplicación con verificación en dos pasos. No uses la contraseña normal de Gmail.

- [OAuth para aplicaciones instaladas](https://developers.google.com/identity/protocols/oauth2/native-app)
- [OAuth para IMAP, POP y SMTP de Gmail](https://developers.google.com/workspace/gmail/imap/xoauth2-protocol)
- [Contraseñas de aplicación](https://support.google.com/accounts/answer/185833)

## Microsoft

1. Registra una aplicación pública de escritorio en Microsoft Entra, con los tipos de cuenta que desees soportar (cuentas personales y de organizaciones para ambas).
2. En Authentication, añade Mobile and desktop applications con la URI `http://localhost/dadomail` y habilita flujos de cliente público según corresponda. Se asigna un puerto loopback efímero a cada autorización. No uses un secret de aplicación confidencial.
3. Configura los permisos delegados de Exchange Online: `IMAP.AccessAsUser.All` y/o `POP.AccessAsUser.All`, `SMTP.Send` y `offline_access`. Un administrador puede tener que aprobar el acceso.
4. Introduce el ID de aplicación en DadoMail o configura `DADO_MICROSOFT_CLIENT_ID` en Actions.
5. Habilita IMAP o POP y SMTP autenticado en la cuenta si el servicio o las políticas de la organización lo requieren.

Se usa la autoridad `common` de Microsoft. Las cuentas administradas por una organización pueden tener restricciones independientes de DadoMail.

- [Autenticación OAuth para IMAP, POP y SMTP](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth)
- [Restricciones de las redirect URI](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)

## Configuración de compilación

Los IDs OAuth son identificadores públicos, no tokens ni contraseñas. Las variables de Actions precargan esos IDs en los formularios. El usuario también puede introducir su propio ID sin recompilar. No subas secretos ni credenciales al repositorio.

Antes de la primera versión pública, registra las apps, verifica los requisitos de consentimiento y prueba IMAP, POP, SMTP, renovación de tokens, cierre de sesión y cuentas administradas. La existencia de los presets no garantiza que el administrador haya habilitado los protocolos.
