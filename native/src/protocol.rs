//! Incoming TLS transports and authenticated SMTP. No plaintext fallback.
use crate::{mime, model::*, oauth};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine,
};
use imap::types::{Flag, NameAttribute};
use lettre::{
    message::{header::ContentType, Attachment as MailAttachment, Mailbox, MultiPart, SinglePart},
    transport::smtp::authentication::{Credentials, Mechanism},
    Message, SmtpTransport, Transport,
};
use native_tls::{Protocol, TlsConnector, TlsStream};
use std::{
    cell::Cell,
    collections::HashMap,
    io::{Error, ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
const WIRE_MAX: usize = 48 * 1024 * 1024;
struct Wire<T> {
    io: T,
    remaining: usize,
    deadline: Instant,
}
impl<T> Wire<T> {
    fn new(io: T) -> Self {
        Self {
            io,
            remaining: WIRE_MAX,
            deadline: Instant::now() + Duration::from_secs(90),
        }
    }
}
impl<T: Read> Read for Wire<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 || Instant::now() > self.deadline {
            return Err(Error::new(
                ErrorKind::TimedOut,
                "Mail response limit exceeded",
            ));
        }
        let limit = buf.len().min(self.remaining);
        let n = self.io.read(&mut buf[..limit])?;
        self.remaining -= n;
        Ok(n)
    }
}
impl<T: Write> Write for Wire<T> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if Instant::now() > self.deadline {
            return Err(Error::new(ErrorKind::TimedOut, "Mail operation timed out"));
        }
        self.io.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.io.flush()
    }
}
fn tcp(host: &str, port: u16) -> Res<TcpStream> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("No se pudo resolver {host}."))?;
    for addr in addrs.take(5) {
        if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_secs(8)) {
            s.set_read_timeout(Some(Duration::from_secs(20)))
                .map_err(err)?;
            s.set_write_timeout(Some(Duration::from_secs(20)))
                .map_err(err)?;
            return Ok(s);
        }
    }
    Err(format!("No se pudo conectar a {host}:{port}."))
}
fn line(s: &mut impl Read, limit: usize) -> Res<Vec<u8>> {
    let mut v = vec![];
    let mut b = [0u8; 1];
    while v.len() < limit {
        if s.read(&mut b)
            .map_err(|_| "Conexión interrumpida o tiempo agotado.")?
            == 0
        {
            return Err("El servidor cerró la conexión.".into());
        }
        v.push(b[0]);
        if v.ends_with(b"\r\n") {
            v.truncate(v.len() - 2);
            return Ok(v);
        }
    }
    Err("Línea del servidor demasiado larga.".into())
}
fn send_line(s: &mut impl Write, cmd: &str) -> Res<()> {
    if cmd.contains(['\r', '\n']) {
        return Err("Comando inválido.".into());
    }
    s.write_all(cmd.as_bytes())
        .and_then(|_| s.write_all(b"\r\n"))
        .and_then(|_| s.flush())
        .map_err(|_| "No se pudo escribir en el servidor.".into())
}
fn tls(s: TcpStream, host: &str) -> Res<Wire<TlsStream<TcpStream>>> {
    let connector = TlsConnector::builder()
        .min_protocol_version(Some(Protocol::Tlsv12))
        .build()
        .map_err(|_| "No se pudo iniciar TLS.")?;
    let stream=connector.connect(host,s).map_err(|_|"Falló TLS. Comprueba el certificado y el nombre del servidor; no se permite ignorar certificados.")?;
    Ok(Wire::new(stream))
}
fn incoming(a: &Account) -> Res<(Wire<TlsStream<TcpStream>>, bool)> {
    a.validate()?;
    let mut s = tcp(&a.incoming_host, a.incoming_port)?;
    let start = a.incoming_tls == "STARTTLS";
    if start {
        let greeting = line(&mut s, 16384)?;
        if a.protocol == "imap" {
            if !greeting.starts_with(b"* OK") {
                return Err("Saludo IMAP inválido.".into());
            }
            send_line(&mut s, "DADO0 STARTTLS")?;
            let mut ok = false;
            for _ in 0..32 {
                let reply = line(&mut s, 16384)?;
                if reply.starts_with(b"DADO0 ") {
                    ok = reply.starts_with(b"DADO0 OK");
                    break;
                }
            }
            if !ok {
                return Err("El servidor no acepta STARTTLS.".into());
            }
        } else {
            if !greeting.starts_with(b"+OK") {
                return Err("Saludo POP3 inválido.".into());
            }
            send_line(&mut s, "STLS")?;
            if !line(&mut s, 16384)?.starts_with(b"+OK") {
                return Err("El servidor no acepta STLS.".into());
            }
        }
    }
    Ok((tls(s, &a.incoming_host)?, start))
}
struct Xoauth<'a> {
    user: &'a str,
    token: &'a str,
    used: Cell<bool>,
}
impl imap::Authenticator for Xoauth<'_> {
    type Response = String;
    fn process(&self, _: &[u8]) -> String {
        if self.used.replace(true) {
            String::new()
        } else {
            xoauth(self.user, self.token)
        }
    }
}
fn xoauth(user: &str, token: &str) -> String {
    format!("user={user}\x01auth=Bearer {token}\x01\x01")
}
type Imap = imap::Session<Wire<TlsStream<TcpStream>>>;
fn imap_session(a: &Account, secret: &str) -> Res<Imap> {
    let (stream, upgraded) = incoming(a)?;
    let mut client = imap::Client::new(stream);
    if !upgraded {
        let greeting = client
            .read_greeting()
            .map_err(|_| "No se pudo leer el saludo IMAP.")?;
        if !greeting.starts_with(b"* OK") {
            return Err("Saludo IMAP no válido.".into());
        }
    }
    if a.oauth() {
        client
            .authenticate(
                "XOAUTH2",
                &Xoauth {
                    user: &a.username,
                    token: secret,
                    used: Cell::new(false),
                },
            )
            .map_err(|_| "IMAP rechazó OAuth. Comprueba los permisos y la cuenta.".into())
    } else {
        client.login(&a.username, secret).map_err(|_| {
            "IMAP rechazó las credenciales. Comprueba la contraseña de aplicación.".into()
        })
    }
}
fn imap_utf7(raw: &str) -> String {
    let mut result = String::new();
    let mut tail = raw;
    while let Some(i) = tail.find('&') {
        result.push_str(&tail[..i]);
        tail = &tail[i + 1..];
        let Some(end) = tail.find('-') else {
            result.push('&');
            result.push_str(tail);
            return result;
        };
        let encoded = &tail[..end];
        tail = &tail[end + 1..];
        if encoded.is_empty() {
            result.push('&');
            continue;
        }
        if let Ok(bytes) = STANDARD_NO_PAD.decode(encoded.replace(',', "/")) {
            if bytes.len() % 2 == 0 {
                let units = bytes
                    .chunks_exact(2)
                    .map(|p| u16::from_be_bytes([p[0], p[1]]))
                    .collect::<Vec<_>>();
                result.push_str(&String::from_utf16_lossy(&units));
                continue;
            }
        }
        result.push('&');
        result.push_str(encoded);
        result.push('-');
    }
    result.push_str(tail);
    result
}
fn folders(s: &mut Imap) -> Res<Vec<Folder>> {
    let items = s
        .list(Some(""), Some("*"))
        .map_err(|_| "No se pudieron leer las carpetas IMAP.")?;
    let mut result = vec![];
    for item in items.iter().take(1000) {
        if item.attributes().iter().any(|a| {
            matches!(a, NameAttribute::NoSelect)
                || matches!(a,NameAttribute::Custom(c) if c.eq_ignore_ascii_case("\\Noselect"))
        }) {
            continue;
        }
        let mut name = item.name().to_owned();
        if name.starts_with(":local-") || name.chars().any(|c| c.is_control()) || name.len() > 1024
        {
            continue;
        }
        if name.eq_ignore_ascii_case("INBOX") {
            name = "INBOX".into();
        }
        let label = imap_utf7(&name);
        let short = label
            .rsplit(['/', '.'])
            .next()
            .unwrap_or(&label)
            .to_lowercase();
        let kind = if name == "INBOX" {
            "inbox"
        } else {
            let mut kind = "folder";
            for attr in item.attributes() {
                if let NameAttribute::Custom(v) = attr {
                    kind = match v.to_ascii_lowercase().as_str() {
                        "\\sent" => "sent",
                        "\\drafts" => "drafts",
                        "\\trash" => "trash",
                        "\\junk" => "junk",
                        "\\archive" | "\\all" => "archive",
                        _ => kind,
                    }
                }
            }
            if kind == "folder" {
                kind = match short.as_str() {
                    "sent" | "sent items" | "sent mail" | "enviados" | "elementos enviados" => {
                        "sent"
                    }
                    "drafts" | "borradores" => "drafts",
                    "trash" | "deleted items" | "papelera" | "eliminados" => "trash",
                    "spam" | "junk" | "junk email" | "correo no deseado" => "junk",
                    "archive" | "all mail" | "archivados" | "todos" => "archive",
                    _ => "folder",
                }
            }
            kind
        };
        result.push(Folder {
            name,
            label,
            kind: kind.into(),
        });
    }
    if !result.iter().any(|f| f.name == "INBOX") {
        result.insert(
            0,
            Folder {
                name: "INBOX".into(),
                label: "Inbox".into(),
                kind: "inbox".into(),
            },
        );
    }
    Ok(result)
}
fn imap_sync(a: &Account, secret: &str, folder: &str, offset: usize) -> Res<SyncPage> {
    let mut s = imap_session(a, secret)?;
    let fs = folders(&mut s)?;
    if !fs.iter().any(|f| f.name == folder) {
        return Err("La carpeta no existe en el servidor.".into());
    }
    let boxinfo = s
        .examine(folder)
        .map_err(|_| "No se pudo abrir la carpeta.")?;
    let validity = boxinfo
        .uid_validity
        .ok_or("El servidor no proporcionó UIDVALIDITY.")?
        .to_string();
    let count = boxinfo.exists as usize;
    let end = count.saturating_sub(offset);
    let start = end.saturating_sub(PAGE) + 1;
    let mut rows = vec![];
    if end > 0 {
        // Only a bounded header window; full message bodies are loaded on demand.
        let result = s
            .fetch(
                format!("{start}:{end}"),
                "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER]<0.65536>)",
            )
            .map_err(|_| "No se pudieron descargar las cabeceras.")?;
        if result.iter().count() != end - start + 1 {
            return Err("La carpeta cambió durante la sincronización. Actualízala de nuevo.".into());
        }
        for f in result.iter() {
            if f.flags().contains(&Flag::Deleted) {
                continue;
            }
            let (Some(uid), Some(header)) = (f.uid, f.header()) else {
                return Err("Respuesta IMAP incompleta.".into());
            };
            let mut m = mime::summary(header);
            if m.timestamp == 0 {
                m.timestamp = uid as i64;
            }
            m.account = a.id.clone();
            m.folder = folder.into();
            m.validity = validity.clone();
            m.uid = uid.to_string();
            m.unread = !f.flags().contains(&Flag::Seen);
            m.starred = f.flags().contains(&Flag::Flagged);
            m.size = f.size.unwrap_or(MAX_MESSAGE as u32 + 1) as u64;
            rows.push(m);
        }
    }
    let _ = s.logout();
    Ok(SyncPage {
        account: a.id.clone(),
        folder: folder.into(),
        validity,
        folders: fs,
        rows,
        offset,
        has_more: start > 1,
        total: count,
    })
}
fn select_record(s: &mut Imap, m: &Summary) -> Res<String> {
    let uid = m.uid.parse::<u32>().map_err(|_| "UID incorrecto.")?;
    if uid == 0 {
        return Err("UID incorrecto.".into());
    }
    let b = s
        .select(&m.folder)
        .map_err(|_| "No se pudo seleccionar la carpeta.")?;
    if b.uid_validity.map(|n| n.to_string()).as_deref() != Some(m.validity.as_str()) {
        return Err("La carpeta cambió en el servidor. Actualiza antes de continuar.".into());
    }
    Ok(uid.to_string())
}
fn imap_fetch(a: &Account, secret: &str, m: &Summary) -> Res<(Vec<u8>, bool)> {
    let mut s = imap_session(a, secret)?;
    let uid = select_record(&mut s, m)?;
    let size = {
        let r = s
            .uid_fetch(&uid, "(UID RFC822.SIZE)")
            .map_err(|_| "No se pudo comprobar el tamaño del correo.")?;
        r.iter()
            .find(|f| f.uid.map(|n| n.to_string()).as_deref() == Some(&uid))
            .and_then(|f| f.size)
            .ok_or("El mensaje ya no está disponible.")?
    };
    if size as usize > MAX_MESSAGE {
        return Err("El mensaje supera los 20 MB.".into());
    }
    let raw = {
        let r = s
            .uid_fetch(&uid, format!("(UID BODY.PEEK[]<0.{}>)", MAX_MESSAGE + 1))
            .map_err(|_| "No se pudo descargar el mensaje.")?;
        r.iter()
            .find(|f| f.uid.map(|n| n.to_string()).as_deref() == Some(&uid))
            .and_then(|f| f.body())
            .ok_or("El mensaje ya no está disponible.")?
            .to_vec()
    };
    if raw.len() > MAX_MESSAGE || raw.len() != size as usize {
        return Err("El mensaje se recibió incompleto o demasiado grande.".into());
    }
    let seen = s.uid_store(&uid, "+FLAGS (\\Seen)").ok().is_some_and(|r| {
        r.iter().any(|f| {
            f.uid.map(|n| n.to_string()).as_deref() == Some(&uid) && f.flags().contains(&Flag::Seen)
        })
    });
    let _ = s.logout();
    Ok((raw, seen))
}
pub fn remote_flag(a: &Account, m: &Summary, action: &str, value: bool) -> Res<()> {
    let mut c = credential(&a.id)?;
    let token = Zeroizing::new(oauth::access(a, &mut c)?);
    let mut s = imap_session(a, &token)?;
    let uid = select_record(&mut s, m)?;
    let flag = match action {
        "read" => Flag::Seen,
        "star" => Flag::Flagged,
        _ => return Err("Acción inválida.".into()),
    };
    let cmd = format!(
        "{}FLAGS (\\{})",
        if value { "+" } else { "-" },
        if action == "read" { "Seen" } else { "Flagged" }
    );
    let ok = s
        .uid_store(&uid, &cmd)
        .map_err(|_| "El servidor no actualizó el mensaje.")?
        .iter()
        .any(|f| {
            f.uid.map(|n| n.to_string()).as_deref() == Some(&uid)
                && f.flags().contains(&flag) == value
        });
    let _ = s.logout();
    if ok {
        Ok(())
    } else {
        Err("No se pudo verificar el cambio en el servidor.".into())
    }
}
pub fn remote_move(a: &Account, m: &Summary, dest: &str) -> Res<()> {
    let mut c = credential(&a.id)?;
    let token = Zeroizing::new(oauth::access(a, &mut c)?);
    let mut s = imap_session(a, &token)?;
    if !folders(&mut s)?.iter().any(|f| f.name == dest) || dest == m.folder {
        return Err("Selecciona otra carpeta existente.".into());
    }
    if !s
        .capabilities()
        .map_err(|_| "No se pudieron comprobar las capacidades IMAP.")?
        .has_str("MOVE")
    {
        return Err("El servidor no admite MOVE seguro. No se ha eliminado ningún mensaje.".into());
    }
    let uid = select_record(&mut s, m)?;
    if !s
        .uid_fetch(&uid, "(UID)")
        .map_err(|_| "No se pudo verificar el mensaje.")?
        .iter()
        .any(|f| f.uid.map(|n| n.to_string()).as_deref() == Some(&uid))
    {
        return Err("El mensaje ya no existe.".into());
    }
    s.uid_mv(&uid, dest)
        .map_err(|_| "No se confirmó el movimiento. Actualiza ambas carpetas antes de repetir.")?;
    let _ = s.logout();
    Ok(())
}
struct Pop {
    wire: std::io::BufReader<Wire<TlsStream<TcpStream>>>,
}
impl Pop {
    fn connect(a: &Account, secret: &str) -> Res<Self> {
        let (wire, upgraded) = incoming(a)?;
        let mut p = Self {
            wire: std::io::BufReader::new(wire),
        };
        if !upgraded && !p.answer()?.starts_with(b"+OK") {
            return Err("Saludo POP3 no válido.".into());
        }
        if a.oauth() {
            p.command("AUTH XOAUTH2")?;
            let challenge = p.answer()?;
            if !challenge.starts_with(b"+") || challenge.starts_with(b"+OK") {
                return Err("POP3 rechazó el mecanismo OAuth.".into());
            }
            p.command(&STANDARD.encode(xoauth(&a.username, secret)))?;
            let r = p.answer()?;
            if !r.starts_with(b"+OK") {
                if r.starts_with(b"+") {
                    let _ = p.command("");
                    let _ = p.answer();
                }
                return Err("POP3 rechazó OAuth.".into());
            }
        } else {
            p.command_ok(&format!("USER {}", a.username))
                .map_err(|_| "POP3 rechazó el usuario.")?;
            p.command_ok(&format!("PASS {secret}"))
                .map_err(|_| "POP3 rechazó las credenciales.")?;
        }
        Ok(p)
    }
    fn answer(&mut self) -> Res<Vec<u8>> {
        line(&mut self.wire, 65536)
    }
    fn command(&mut self, c: &str) -> Res<()> {
        send_line(self.wire.get_mut(), c)
    }
    fn command_ok(&mut self, c: &str) -> Res<()> {
        self.command(c)?;
        if self.answer()?.starts_with(b"+OK") {
            Ok(())
        } else {
            Err("El servidor POP3 rechazó el comando.".into())
        }
    }
    fn multi(&mut self, c: &str, max: usize) -> Res<Vec<u8>> {
        self.command_ok(c)?;
        let mut out = vec![];
        loop {
            let v = self.answer()?;
            if v == b"." {
                break;
            }
            let v = if v.starts_with(b"..") {
                &v[1..]
            } else {
                &v[..]
            };
            if out.len() + v.len() + 2 > max {
                return Err("Respuesta POP3 demasiado grande.".into());
            }
            out.extend(v);
            out.extend(b"\r\n");
        }
        Ok(out)
    }
    fn uidl(&mut self) -> Res<Vec<(usize, String)>> {
        let bytes = self.multi("UIDL", 8 * 1024 * 1024)?;
        let mut rows = vec![];
        let mut unique = std::collections::HashSet::new();
        for l in String::from_utf8_lossy(&bytes).lines() {
            let mut v = l.split_whitespace();
            if let (Some(n), Some(uid)) = (v.next().and_then(|n| n.parse::<usize>().ok()), v.next())
            {
                if n > 0 && uid.len() <= 256 && unique.insert(uid.to_owned()) {
                    rows.push((n, uid.to_owned()))
                }
            }
        }
        rows.sort_by_key(|r| r.0);
        Ok(rows)
    }
    fn sizes(&mut self) -> Res<HashMap<usize, usize>> {
        let raw = self.multi("LIST", 8 * 1024 * 1024)?;
        Ok(String::from_utf8_lossy(&raw)
            .lines()
            .filter_map(|l| {
                let mut p = l.split_whitespace();
                Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?))
            })
            .collect())
    }
    fn quit(&mut self) {
        let _ = self.command_ok("QUIT");
    }
}
fn pop_sync(
    a: &Account,
    secret: &str,
    offset: usize,
    known: &std::collections::HashSet<String>,
) -> Res<SyncPage> {
    let mut p = Pop::connect(a, secret)?;
    let ids = p.uidl()?;
    let sizes = p.sizes()?;
    let end = ids.len().saturating_sub(offset);
    let start = end.saturating_sub(PAGE);
    let mut rows = vec![];
    for (n, uid) in &ids[start..end] {
        if known.contains(uid) {
            continue;
        }
        let size = *sizes.get(n).unwrap_or(&(MAX_MESSAGE + 1));
        let header = match p.multi(&format!("TOP {n} 0"), 65536) {
            Ok(h) => h,
            Err(e) if e == "El servidor POP3 rechazó el comando." && size <= 128 * 1024 => {
                p.multi(&format!("RETR {n}"), 128 * 1024 + 1024)?
            }
            Err(e) if e == "El servidor POP3 rechazó el comando." => vec![],
            Err(e) => return Err(e),
        };
        let mut m = mime::summary(&header);
        if header.is_empty() {
            m.subject = "(Cabecera no disponible por POP3)".into()
        }
        if m.timestamp == 0 {
            m.timestamp = *n as i64;
        }
        m.account = a.id.clone();
        m.folder = "INBOX".into();
        m.validity = "pop3".into();
        m.uid = uid.clone();
        m.unread = true;
        m.size = size as u64;
        rows.push(m);
    }
    p.quit();
    Ok(SyncPage {
        account: a.id.clone(),
        folder: "INBOX".into(),
        validity: "pop3".into(),
        folders: vec![Folder {
            name: "INBOX".into(),
            label: "Inbox".into(),
            kind: "inbox".into(),
        }],
        rows,
        offset,
        has_more: start > 0,
        total: ids.len(),
    })
}
fn pop_fetch(a: &Account, secret: &str, m: &Summary) -> Res<(Vec<u8>, bool)> {
    let mut p = Pop::connect(a, secret)?;
    let number = p
        .uidl()?
        .into_iter()
        .find(|(_, id)| id == &m.uid)
        .map(|(n, _)| n)
        .ok_or("El mensaje ya no está en el servidor POP3.")?;
    let size = p
        .sizes()?
        .get(&number)
        .copied()
        .ok_or("No se pudo comprobar el tamaño.")?;
    if size > MAX_MESSAGE {
        return Err("El mensaje supera los 20 MB.".into());
    }
    let raw = p.multi(&format!("RETR {number}"), MAX_MESSAGE)?;
    p.quit();
    Ok((raw, true))
}
pub fn sync(
    a: &Account,
    folder: &str,
    offset: usize,
    known: &std::collections::HashSet<String>,
) -> Res<SyncPage> {
    let mut c = credential(&a.id)?;
    let secret = Zeroizing::new(oauth::access(a, &mut c)?);
    if a.protocol == "imap" {
        imap_sync(a, &secret, folder, offset)
    } else if folder == "INBOX" {
        pop_sync(a, &secret, offset, known)
    } else {
        Err("POP3 solo recibe la bandeja de entrada.".into())
    }
}
pub fn fetch(a: &Account, m: &Summary) -> Res<(Vec<u8>, bool)> {
    if m.account != a.id || m.size > MAX_MESSAGE as u64 {
        return Err("El mensaje no pertenece a la cuenta o supera los 20 MB.".into());
    }
    let mut c = credential(&a.id)?;
    let secret = Zeroizing::new(oauth::access(a, &mut c)?);
    if a.protocol == "imap" {
        imap_fetch(a, &secret, m)
    } else {
        pop_fetch(a, &secret, m)
    }
}
fn smtp(a: &Account, secret: &str) -> Res<SmtpTransport> {
    let b = if a.smtp_tls == "TLS" {
        SmtpTransport::relay(&a.smtp_host)
    } else {
        SmtpTransport::starttls_relay(&a.smtp_host)
    }
    .map_err(|_| "No se pudo configurar SMTP con TLS.")?;
    Ok(b.port(a.smtp_port)
        .timeout(Some(Duration::from_secs(35)))
        .credentials(Credentials::new(a.username.clone(), secret.to_owned()))
        .authentication(if a.oauth() {
            vec![Mechanism::Xoauth2]
        } else {
            vec![Mechanism::Plain, Mechanism::Login]
        })
        .build())
}
pub fn verify(a: &Account, c: &mut Credential) -> Res<()> {
    a.validate()?;
    let token = Zeroizing::new(oauth::access(a, c)?);
    if a.protocol == "imap" {
        let mut s = imap_session(a, &token)?;
        let _ = s
            .examine("INBOX")
            .map_err(|_| "No se pudo abrir la bandeja de entrada.")?;
        let _ = s.logout();
    } else {
        let mut p = Pop::connect(a, &token)?;
        p.quit();
    }
    if !smtp(a, &token)?
        .test_connection()
        .map_err(|_| "No se pudo autenticar en SMTP. Comprueba los permisos de envío.")?
    {
        return Err("SMTP no respondió correctamente.".into());
    }
    Ok(())
}
pub fn build_message(a: &Account, d: &Draft) -> Res<Message> {
    if d.account != a.id
        || d.subject.len() > 998
        || d.subject.chars().any(|c| c.is_control())
        || d.body.len() > 2_000_000
    {
        return Err("Asunto, cuenta o contenido inválido.".into());
    }
    let from = Mailbox::new(
        Some(a.name.clone()),
        a.email.parse().map_err(|_| "Remitente inválido.")?,
    );
    let mut b = Message::builder()
        .from(from)
        .subject(&d.subject)
        .date_now()
        .message_id(None);
    let to = mime::addresses(&d.to)?;
    let cc = mime::addresses(&d.cc)?;
    let bcc = mime::addresses(&d.bcc)?;
    if to.len() + cc.len() + bcc.len() == 0 || to.len() + cc.len() + bcc.len() > 100 {
        return Err("Introduce entre 1 y 100 destinatarios.".into());
    }
    for r in to {
        b = b.to(r)
    }
    for r in cc {
        b = b.cc(r)
    }
    for r in bcc {
        b = b.bcc(r)
    }
    if !d.in_reply_to.is_empty() && !d.in_reply_to.chars().any(|c| c.is_control()) {
        b = b.in_reply_to(d.in_reply_to.clone());
    }
    if !d.references.is_empty()
        && !d.references.chars().any(|c| c.is_control())
        && d.references.len() < 4096
    {
        b = b.references(d.references.clone());
    }
    let mut total = 0usize;
    let alternative = if let Some(html) = crate::editor::render(&d.body, &d.writing) {
        // Use MIME parts so clients do not need to support data URLs.
        let mut images = Vec::new();
        let mut rest = html.as_str();
        let mut body = String::new();
        while let Some((before, encoded)) = rest.split_once("src=\"data:image/png;base64,") {
            let (data, tail) = encoded.split_once('"').ok_or("Imagen incompleta")?;
            let bytes = STANDARD.decode(data).map_err(|_| "Imagen no válida")?;
            total += bytes.len();
            if total > 12 * 1024 * 1024 || images.len() >= 64 {
                return Err("Demasiadas imágenes en el mensaje.".into());
            }
            let id = format!("{}@dadomail.local", uuid::Uuid::new_v4());
            body.push_str(before);
            body.push_str(&format!("src=\"cid:{id}\""));
            images.push(MailAttachment::new_inline(id).body(bytes, ContentType::parse("image/png").unwrap()));
            rest = tail;
        }
        body.push_str(rest);
        let parts = MultiPart::alternative().singlepart(SinglePart::plain(d.body.replace('▧', "[Image]")));
        let html_part = SinglePart::html(body);
        Some(if images.is_empty() {
            parts.singlepart(html_part)
        } else {
            let mut related = MultiPart::related().singlepart(html_part);
            for image in images { related = related.singlepart(image); }
            parts.multipart(related)
        })
    } else { None };
    if d.attachments.is_empty() {
        if let Some(parts) = alternative { return b.multipart(parts).map_err(err); }
        return b
            .header(ContentType::TEXT_PLAIN)
            .body(d.body.clone())
            .map_err(err);
    }
    if d.attachments.len() > 20 {
        return Err("Máximo de 20 archivos adjuntos.".into());
    }
    let mut multipart = match alternative {
        Some(parts) => MultiPart::mixed().multipart(parts),
        None => MultiPart::mixed().singlepart(SinglePart::plain(d.body.clone())),
    };
    for path in &d.attachments {
        let info = std::fs::metadata(path).map_err(|_| "No se encuentra un archivo adjunto.")?;
        let size = usize::try_from(info.len()).map_err(|_| "Adjunto demasiado grande.")?;
        total = total
            .checked_add(size)
            .ok_or("Adjuntos demasiado grandes.")?;
        if !info.is_file() || total > 12 * 1024 * 1024 {
            return Err("Los adjuntos no pueden superar 12 MB en total.".into());
        }
        let mut content = Vec::new();
        std::fs::File::open(path)
            .map_err(err)?
            .take((size + 1) as u64)
            .read_to_end(&mut content)
            .map_err(err)?;
        if content.len() != size {
            return Err("Un archivo adjunto cambió; vuelve a seleccionarlo.".into());
        }
        let name = mime::safe_name(
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("attachment.bin"),
        );
        multipart = multipart.singlepart(MailAttachment::new(name).body(
            content,
            ContentType::parse("application/octet-stream").map_err(err)?,
        ));
    }
    b.multipart(multipart).map_err(err)
}
pub fn send(a: &Account, d: &Draft) -> Res<Vec<u8>> {
    let msg = build_message(a, d)?;
    let raw = msg.formatted();
    if raw.len() > MAX_MESSAGE {
        return Err("El correo supera los 20 MB tras codificar los adjuntos.".into());
    }
    let mut c = credential(&a.id)?;
    let token = Zeroizing::new(oauth::access(a, &mut c)?);
    // Never automatically retry a failed or uncertain SMTP send.
    smtp(a,&token)?.send(&msg).map_err(|_|"No se confirmó el envío SMTP. Comprueba Enviados antes de reintentar; el servidor podría haber aceptado el mensaje.")?;
    Ok(raw)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_encoding() {
        assert_eq!(imap_utf7("A&-B"), "A&B");
        assert_eq!(imap_utf7("Env&AO0-ados"), "Envíados");
    }
    #[test]
    fn smtp_message_hides_bcc() {
        let mut a = Account::preset("manual", "imap");
        a.name = "Test".into();
        a.email = "sender@example.com".into();
        let d = Draft {
            account: a.id.clone(),
            to: "recipient@example.com".into(),
            bcc: "private@example.com".into(),
            subject: "Test".into(),
            body: "hola".into(),
            ..Default::default()
        };
        let m = build_message(&a, &d).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(!raw.contains("private@example.com"));
        assert_eq!(m.envelope().to().len(), 2);
        let mut rich = d.clone();
        rich.writing = crate::editor::Layout::Classic(vec![(4,1,false,false)]);
        let raw = String::from_utf8(build_message(&a, &rich).unwrap().formatted()).unwrap();
        assert!(raw.contains("multipart/alternative") && raw.contains("text/html") && raw.contains("text/plain"));
        assert!(!raw.contains("private@example.com"));
        rich.body = "▧".into();
        rich.writing = serde_json::from_str(r#"{"runs":[{"n":3,"style":{"kind":9,"image":"YWJj"}}]}"#).unwrap();
        let raw = String::from_utf8(build_message(&a, &rich).unwrap().formatted()).unwrap();
        assert!(raw.contains("multipart/related") && raw.contains("Content-ID:"));
        assert!(!raw.contains("data:image"));
    }
    #[test]
    fn oauth_host_lock() {
        let mut a = Account::preset("gmail", "imap");
        a.name = "Test".into();
        a.email = "x@example.com".into();
        a.username = a.email.clone();
        a.client_id = "example.apps.googleusercontent.com".into();
        assert!(a.validate().is_ok());
        a.smtp_host = "example.com".into();
        assert!(a.validate().is_err());
    }
}
