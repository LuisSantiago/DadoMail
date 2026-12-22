use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use zeroize::{Zeroize, ZeroizeOnDrop};
pub type Res<T> = Result<T, String>;
pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub const PAGE: usize = 80;
pub const MAX_MESSAGE: usize = 20 * 1024 * 1024;
pub const MAX_BODY: usize = 500_000;
pub const LOCAL_SENT: &str = ":local-sent";
pub const LOCAL_TRASH: &str = ":local-trash";
pub const LOCAL_DRAFTS: &str = ":local-drafts";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub email: String,
    pub username: String,
    pub provider: String,
    pub protocol: String,
    pub incoming_host: String,
    pub incoming_port: u16,
    pub incoming_tls: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_tls: String,
    pub auth: String,
    pub client_id: String,
}
impl Account {
    pub fn preset(provider: &str, protocol: &str) -> Self {
        let (imap, pop, smtp, auth) = match provider {
            "gmail" => ("imap.gmail.com", "pop.gmail.com", "smtp.gmail.com", "oauth"),
            "outlook" => (
                "outlook.office365.com",
                "outlook.office365.com",
                "smtp-mail.outlook.com",
                "oauth",
            ),
            "microsoft365" => (
                "outlook.office365.com",
                "outlook.office365.com",
                "smtp.office365.com",
                "oauth",
            ),
            "yahoo" => (
                "imap.mail.yahoo.com",
                "pop.mail.yahoo.com",
                "smtp.mail.yahoo.com",
                "password",
            ),
            "icloud" => ("imap.mail.me.com", "", "smtp.mail.me.com", "password"),
            _ => ("", "", "", "password"),
        };
        let client_id = match provider {
            "gmail" => option_env!("DADO_GOOGLE_CLIENT_ID").unwrap_or(""),
            "outlook" | "microsoft365" => option_env!("DADO_MICROSOFT_CLIENT_ID").unwrap_or(""),
            _ => "",
        };
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            email: String::new(),
            username: String::new(),
            provider: provider.into(),
            protocol: protocol.into(),
            incoming_host: if protocol == "pop3" { pop } else { imap }.into(),
            incoming_port: if protocol == "pop3" { 995 } else { 993 },
            incoming_tls: "TLS".into(),
            smtp_host: smtp.into(),
            smtp_port: 587,
            smtp_tls: "STARTTLS".into(),
            auth: auth.into(),
            client_id: client_id.into(),
        }
    }
    pub fn oauth(&self) -> bool {
        self.auth == "oauth"
    }
    pub fn validate(&self) -> Res<()> {
        if self.id.is_empty() || self.id.len() > 80 || self.name.trim().is_empty() {
            return Err("Completa el nombre de la cuenta.".into());
        }
        self.email
            .parse::<lettre::Address>()
            .map_err(|_| "Dirección de correo no válida.")?;
        if self.username.is_empty()
            || self.username.len() > 320
            || self.username.chars().any(|c| c.is_control())
            || self.name.chars().any(|c| c.is_control())
        {
            return Err("Usuario o nombre no válido.".into());
        }
        for h in [&self.incoming_host, &self.smtp_host] {
            if h.is_empty()
                || h.len() > 253
                || !h
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            {
                return Err("Servidor no válido; introduce un nombre DNS, sin URL.".into());
            }
        }
        if self.incoming_port == 0
            || self.smtp_port == 0
            || !matches!(self.protocol.as_str(), "imap" | "pop3")
            || !matches!(self.incoming_tls.as_str(), "TLS" | "STARTTLS")
            || !matches!(self.smtp_tls.as_str(), "TLS" | "STARTTLS")
            || !matches!(self.auth.as_str(), "oauth" | "password")
        {
            return Err("Configuración de seguridad no válida.".into());
        }
        if self.oauth() {
            if self.client_id.trim().is_empty()
                || self.client_id.len() > 300
                || self
                    .client_id
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err("Configura el identificador de cliente OAuth de tu aplicación.".into());
            }
            // Never send provider tokens to arbitrary hosts.
            let expected = Self::preset(&self.provider, &self.protocol);
            if !matches!(self.provider.as_str(), "gmail" | "outlook" | "microsoft365")
                || self.incoming_host != expected.incoming_host
                || self.smtp_host != expected.smtp_host
                || self.incoming_port != expected.incoming_port
                || self.incoming_tls != "TLS"
                || self.smtp_port != 587
                || self.smtp_tls != "STARTTLS"
            {
                return Err(
                    "OAuth requiere los servidores y puertos oficiales del proveedor.".into(),
                );
            }
        } else if matches!(self.provider.as_str(), "outlook" | "microsoft365") {
            return Err("Outlook y Microsoft 365 requieren OAuth en este cliente.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Credential {
    pub password: String,
    pub refresh_token: String,
    pub access_token: String,
    pub expires_at: i64,
    pub client_secret: String,
}
fn key(id: &str) -> Res<keyring::Entry> {
    keyring::Entry::new("com.dadomail.desktop", id).map_err(err)
}
pub fn credential(id: &str) -> Res<Credential> {
    let value=zeroize::Zeroizing::new(key(id)?.get_password().map_err(|_|"No se pudo acceder a las credenciales. Configura la cuenta y desbloquea el llavero del sistema.".to_string())?);
    serde_json::from_str(&value)
        .map_err(|_| "Credencial no válida; vuelve a autorizar la cuenta.".into())
}
pub fn save_credential(id: &str, cred: &Credential) -> Res<()> {
    let value = zeroize::Zeroizing::new(serde_json::to_string(cred).map_err(err)?);
    key(id)?.set_password(&value).map_err(|_|"El llavero del sistema no está disponible. No se guardará ninguna contraseña en texto plano.".into())
}
pub fn remove_credential(id: &str) -> Res<()> {
    match key(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("No se pudo borrar la credencial del llavero.".into()),
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub label: String,
    pub kind: String,
}
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub id: i64,
    pub account: String,
    pub folder: String,
    pub validity: String,
    pub uid: String,
    pub sender: String,
    pub reply_to: String,
    pub recipients: String,
    pub subject: String,
    pub date: String,
    pub timestamp: i64,
    pub unread: bool,
    pub starred: bool,
    pub size: u64,
    pub message_id: String,
    pub references: String,
}
#[derive(Clone, Debug, Default)]
pub struct SyncPage {
    pub account: String,
    pub folder: String,
    pub validity: String,
    pub folders: Vec<Folder>,
    pub rows: Vec<Summary>,
    pub offset: usize,
    pub has_more: bool,
    pub total: usize,
}
#[derive(Clone, Debug, Default)]
pub struct Attachment {
    pub index: usize,
    pub filename: String,
    pub media_type: String,
    pub size: usize,
}
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub text: String,
    pub attachments: Vec<Attachment>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub writing: crate::editor::Layout,
    pub id: String,
    pub account: String,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<PathBuf>,
    pub in_reply_to: String,
    pub references: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub dark: bool,
    pub es: bool,
    pub sync_minutes: u64,
    pub signature: String,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: true,
            es: std::env::var("LANG").unwrap_or_default().starts_with("es"),
            sync_minutes: 5,
            signature: String::new(),
        }
    }
}
