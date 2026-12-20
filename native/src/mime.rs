use crate::model::*;
use mailparse::{DispositionType, MailHeaderMap, ParsedMail};
pub fn safe_name(name: &str) -> String {
    let value = name.rsplit(['/', '\\']).next().unwrap_or("attachment");
    let clean = value
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .take(150)
        .collect::<String>()
        .trim_matches([' ', '.'])
        .to_string();
    if clean.is_empty() || clean == "." || clean == ".." {
        "attachment.bin".into()
    } else {
        clean
    }
}
pub fn summary(raw: &[u8]) -> Summary {
    let headers = mailparse::parse_headers(raw)
        .map(|(h, _)| h)
        .unwrap_or_default();
    let h = |k: &str| {
        headers
            .get_first_value(k)
            .unwrap_or_default()
            .chars()
            .filter(|ch| !ch.is_control() || *ch == ' ')
            .take(2048)
            .collect::<String>()
    };
    let date = h("Date");
    let stamp = mailparse::dateparse(&date).unwrap_or(0);
    let display = (stamp != 0)
        .then(|| chrono::DateTime::from_timestamp(stamp, 0))
        .flatten()
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    Summary {
        sender: h("From"),
        reply_to: h("Reply-To"),
        recipients: h("To"),
        subject: h("Subject"),
        date: display,
        timestamp: stamp,
        message_id: h("Message-ID"),
        references: h("References"),
        ..Default::default()
    }
}
fn validate(raw: &[u8]) -> Res<()> {
    if raw.len() > MAX_MESSAGE {
        return Err("El mensaje supera los 20 MB.".into());
    }
    // Avoid feeding arbitrarily deep MIME trees to the parser.
    if raw
        .split(|b| *b == b'\n')
        .filter(|line| line.len() >= 2 && line.starts_with(b"--"))
        .take(513)
        .count()
        > 512
    {
        return Err("El mensaje contiene demasiadas partes MIME.".into());
    }
    Ok(())
}
fn visit<'a, 'b>(
    p: &'a ParsedMail<'b>,
    attached: &mut Vec<(&'a ParsedMail<'b>, String)>,
    text: &mut Option<String>,
    html: &mut Option<String>,
    depth: usize,
) {
    if depth > 40 || attached.len() > 128 {
        return;
    }
    let disposition = p.get_content_disposition();
    let filename = disposition
        .params
        .get("filename")
        .or_else(|| p.ctype.params.get("name"));
    if filename.is_some()
        || disposition.disposition == DispositionType::Attachment
        || p.ctype.mimetype == "message/rfc822"
    {
        attached.push((
            p,
            safe_name(filename.map(String::as_str).unwrap_or("attachment.eml")),
        ));
        return;
    }
    if !p.subparts.is_empty() {
        for part in &p.subparts {
            visit(part, attached, text, html, depth + 1);
        }
        return;
    }
    if p.ctype.mimetype == "text/plain" && text.is_none() {
        *text = p.get_body().ok();
    } else if p.ctype.mimetype == "text/html" && html.is_none() {
        *html = p.get_body().ok();
    } else if !p.ctype.mimetype.starts_with("text/") {
        attached.push((
            p,
            safe_name(filename.map(String::as_str).unwrap_or("attachment.bin")),
        ));
    }
}
pub fn parse(raw: &[u8]) -> Res<Parsed> {
    validate(raw)?;
    let mail = mailparse::parse_mail(raw).map_err(|_| "No se pudo interpretar el correo.")?;
    let (mut text, mut html, mut attached) = (None, None, vec![]);
    visit(&mail, &mut attached, &mut text, &mut html, 0);
    // Display only text. No WebView, external resources, scripts or remote images.
    let mut body = text
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            html.and_then(|html| {
                if html.len() > 2_000_000 {
                    return Some("[HTML demasiado grande para la vista segura]".into());
                }
                html2text::from_read(html.as_bytes(), 100).ok()
            })
        })
        .unwrap_or_else(|| "(Sin contenido de texto)".into());
    if body.len() > MAX_BODY {
        body.truncate(body.floor_char_boundary(MAX_BODY));
        body.push_str("\n\n[Vista previa limitada]");
    }
    let attachments = attached
        .into_iter()
        .enumerate()
        .map(|(index, (part, filename))| Attachment {
            index,
            filename,
            media_type: part.ctype.mimetype.clone(),
            size: part.get_body_raw().map(|v| v.len()).unwrap_or(0),
        })
        .collect();
    Ok(Parsed {
        text: body,
        attachments,
    })
}
pub fn attachment(raw: &[u8], index: usize) -> Res<Vec<u8>> {
    validate(raw)?;
    let mail = mailparse::parse_mail(raw).map_err(err)?;
    let mut parts = vec![];
    visit(&mail, &mut parts, &mut None, &mut None, 0);
    let (p, _) = parts.get(index).ok_or("Adjunto no encontrado.")?;
    p.get_body_raw().map_err(err)
}
pub fn addresses(input: &str) -> Res<Vec<lettre::message::Mailbox>> {
    if input.trim().is_empty() {
        return Ok(vec![]);
    }
    if input.chars().any(|c| c.is_control()) || input.len() > 8192 {
        return Err("Lista de destinatarios no válida.".into());
    }
    let parsed = mailparse::addrparse(input).map_err(|_| "Lista de destinatarios no válida.")?;
    use mailparse::MailAddr;
    let mut out = vec![];
    for addr in parsed.iter() {
        let add = |s: &mailparse::SingleInfo| -> Res<lettre::message::Mailbox> {
            Ok(lettre::message::Mailbox::new(
                s.display_name.clone(),
                s.addr.parse().map_err(|_| "Correo no válido.")?,
            ))
        };
        match addr {
            MailAddr::Single(s) => out.push(add(s)?),
            MailAddr::Group(g) => {
                for s in &g.addrs {
                    out.push(add(s)?)
                }
            }
        }
    }
    if out.len() > 100 {
        return Err("Máximo de 100 destinatarios por mensaje.".into());
    }
    Ok(out)
}
pub fn reply_address(m: &Summary) -> String {
    let from = if m.reply_to.is_empty() {
        &m.sender
    } else {
        &m.reply_to
    };
    addresses(from)
        .ok()
        .and_then(|a| a.first().map(|a| a.to_string()))
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mime_safe_text_attachment() {
        let raw=b"From: =?UTF-8?B?THVjw61h?= <lucia@example.com>\r\nSubject: =?UTF-8?Q?Reuni=C3=B3n?=\r\nContent-Type: multipart/mixed; boundary=X\r\n\r\n--X\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hola<img src=\"https://example.com/track\"></p>\r\n--X\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"../../test.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\naG9sYQ==\r\n--X--\r\n";
        let s = summary(raw);
        assert!(s.sender.contains("Lucía"));
        assert_eq!(s.subject, "Reunión");
        let p = parse(raw).unwrap();
        assert!(p.text.contains("Hola"));
        assert!(!p.text.contains("<img"));
        assert_eq!(p.attachments[0].filename, "test.txt");
        assert_eq!(attachment(raw, 0).unwrap(), b"hola");
    }
    #[test]
    fn recipient_validation() {
        assert_eq!(
            addresses("\"L, A\" <a@example.com>, b@example.org")
                .unwrap()
                .len(),
            2
        );
        assert!(addresses("a@example.com\r\nBcc: other@example.org").is_err());
    }
}
