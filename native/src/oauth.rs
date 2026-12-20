//! OAuth authorization code + PKCE, system browser and loopback callback.
use crate::model::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
fn provider(a: &Account) -> Res<(&'static str, &'static str, String)> {
    Ok(match a.provider.as_str(){
        "gmail"=>("https://accounts.google.com/o/oauth2/v2/auth","https://oauth2.googleapis.com/token","https://mail.google.com/".into()),
        "outlook"|"microsoft365"=>("https://login.microsoftonline.com/common/oauth2/v2.0/authorize","https://login.microsoftonline.com/common/oauth2/v2.0/token",format!("offline_access https://outlook.office.com/{}.AccessAsUser.All https://outlook.office.com/SMTP.Send",if a.protocol=="pop3"{"POP"}else{"IMAP"})),
        _=>return Err("OAuth no configurado para este proveedor.".into())
    })
}
fn random_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}
#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    token_type: Option<String>,
}
fn exchange(a: &Account, c: &mut Credential, form: Vec<(&str, &str)>) -> Res<()> {
    let (_, endpoint, _) = provider(a)?;
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "No se pudo iniciar OAuth.")?;
    let mut params = form;
    params.push(("client_id", &a.client_id));
    if a.provider == "gmail" && !c.client_secret.is_empty() {
        params.push(("client_secret", &c.client_secret));
    }
    let resp = http
        .post(endpoint)
        .form(&params)
        .send()
        .map_err(|_| "No se pudo conectar al proveedor OAuth.")?;
    if !resp.status().is_success() {
        return Err(format!("El proveedor rechazó la autorización (HTTP {}). Revisa el cliente OAuth o vuelve a conectar la cuenta.",resp.status().as_u16()));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    resp.take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| "Respuesta OAuth incompleta.")?;
    if bytes.len() > 65536 {
        return Err("Respuesta OAuth demasiado grande.".into());
    }
    let t: Tokens = serde_json::from_slice(&bytes).map_err(|_| "Respuesta OAuth inválida.")?;
    if t.access_token.is_empty()
        || t.token_type
            .as_deref()
            .is_some_and(|t| !t.eq_ignore_ascii_case("bearer"))
        || t.access_token.chars().any(|ch| ch.is_control())
    {
        return Err("Token OAuth inválido.".into());
    }
    c.access_token = t.access_token;
    if let Some(refresh) = t.refresh_token.filter(|s| !s.is_empty()) {
        c.refresh_token = refresh;
    }
    if c.refresh_token.is_empty() {
        return Err("El proveedor no proporcionó un token para mantener la sesión. Autoriza el acceso sin conexión.".into());
    }
    c.expires_at = chrono::Utc::now().timestamp() + t.expires_in.unwrap_or(3600).clamp(60, 86400);
    Ok(())
}
fn callback(target: &str, state: &str) -> Res<String> {
    if !target.starts_with("/dadomail?") || target.len() > 12288 {
        return Err("Ruta de devolución incorrecta.".into());
    }
    let u = reqwest::Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|_| "Respuesta OAuth inválida.")?;
    let values = u.query_pairs().collect::<Vec<_>>();
    let get = |key: &str| {
        let v = values
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_ref())
            .collect::<Vec<_>>();
        if v.len() == 1 {
            Some(v[0])
        } else {
            None
        }
    };
    if get("state") != Some(state) {
        return Err("Estado OAuth incorrecto.".into());
    }
    if get("error").is_some() {
        return Err("El usuario o el proveedor canceló el acceso.".into());
    }
    get("code")
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .ok_or("Código OAuth ausente.".into())
}
pub fn authorize(a: &Account, c: &mut Credential) -> Res<()> {
    a.validate()?;
    if !a.oauth() {
        return Ok(());
    }
    let (endpoint, _, scope) = provider(a)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| "No se pudo iniciar la devolución local OAuth.")?;
    listener.set_nonblocking(true).map_err(err)?;
    let port = listener.local_addr().map_err(err)?.port();
    let redirect = format!(
        "http://{}:{port}/dadomail",
        if a.provider == "gmail" {
            "127.0.0.1"
        } else {
            "localhost"
        }
    );
    let state = random_token();
    let verifier = Zeroizing::new(random_token());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = reqwest::Url::parse(endpoint).map_err(err)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", a.client_id.as_str()),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("scope", &scope),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("login_hint", &a.email),
    ]);
    if a.provider == "gmail" {
        url.query_pairs_mut()
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
    }
    open::that(url.as_str()).map_err(|_| "No se pudo abrir el navegador del sistema.")?;
    let deadline = Instant::now() + Duration::from_secs(150);
    let code = loop {
        if Instant::now() >= deadline {
            return Err("Tiempo de autorización agotado. Vuelve a conectar la cuenta.".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                let mut line = Vec::new();
                for b in (&mut stream).bytes().take(16384) {
                    match b {
                        Ok(b'\n') => break,
                        Ok(b) => line.push(b),
                        Err(_) => break,
                    }
                }
                let line = String::from_utf8_lossy(&line);
                let mut parts = line.split_whitespace();
                let result = if parts.next() == Some("GET") {
                    parts
                        .next()
                        .ok_or("Invalid request".into())
                        .and_then(|path| callback(path, &state))
                } else {
                    Err("Invalid request".into())
                };
                let (status, msg) = if result.is_ok() {
                    (
                        "200 OK",
                        "DadoMail: autorización recibida. Ya puedes cerrar esta ventana.",
                    )
                } else {
                    (
                        "400 Bad Request",
                        "DadoMail: autorización no recibida. Vuelve a la aplicación.",
                    )
                };
                let _=write!(stream,"HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{msg}",msg.len());
                if let Ok(code) = result {
                    break Zeroizing::new(code);
                }
                // A request from anything else on the local machine cannot end the flow.
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(_) => return Err("Error en el retorno OAuth.".into()),
        }
    };
    c.access_token.clear();
    c.refresh_token.clear();
    exchange(
        a,
        c,
        vec![
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )
}
pub fn access(a: &Account, c: &mut Credential) -> Res<String> {
    a.validate()?;
    if !a.oauth() {
        if c.password.is_empty() || c.password.chars().any(|ch| ch.is_control()) {
            return Err("Contraseña no válida.".into());
        }
        return Ok(c.password.clone());
    }
    if c.access_token.is_empty() || c.expires_at <= chrono::Utc::now().timestamp() + 90 {
        if c.refresh_token.is_empty() {
            return Err("Autoriza esta cuenta desde su configuración.".into());
        }
        let refresh = Zeroizing::new(c.refresh_token.clone());
        let (_, _, scope) = provider(a)?;
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
        ];
        if a.provider != "gmail" {
            form.push(("scope", &scope));
        }
        exchange(a, c, form)?;
        save_credential(&a.id, c)?;
    }
    Ok(c.access_token.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_state_and_path() {
        assert_eq!(
            callback("/dadomail?state=xyz&code=ok%2B1", "xyz").unwrap(),
            "ok+1"
        );
        assert!(callback("/dadomail?state=bad&code=x", "xyz").is_err());
        assert!(callback("/other?state=xyz&code=x", "xyz").is_err());
        assert!(callback("/dadomail?state=xyz&state=xyz&code=x", "xyz").is_err());
        assert!(callback("/dadomail?state=xyz&error=access_denied", "xyz").is_err());
    }
}
