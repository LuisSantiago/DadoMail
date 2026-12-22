#[derive(Default)]
pub(super) struct WritingBlock {
    pub value:String, pub kind:i32, pub bold:bool, pub italic:bool,
}
pub type Layout = Vec<(usize, i32, bool, bool)>;

pub(super) fn decode(body: &str, layout: &Layout) -> Option<Vec<WritingBlock>> {
    if layout.is_empty() || layout.len() > 512 { return None; }
    let mut rest = body;
    let mut rows = Vec::new();
    for &(len, kind, bold, italic) in layout {
        if !(0..=4).contains(&kind) { return None; }
        if !rows.is_empty() { rest = rest.strip_prefix('\n')?; }
        let value = rest.get(..len)?;
        rows.push(WritingBlock { value: value.into(), kind, bold, italic });
        rest = &rest[len..];
    }
    rest.is_empty().then_some(rows)
}

pub fn render(body: &str, layout: &Layout) -> Option<String> {
    let rows = decode(body, layout)?;
    if rows.iter().all(|b| b.kind == 0 && !b.bold && !b.italic) { return None; }
    let mut html = String::new();
    for row in rows {
        let content = row.value.replace('&', "&amp;").replace('<', "&lt;")
            .replace('>', "&gt;").replace('"', "&quot;");

        let tag = match row.kind {
            1 => "h1", 2 => "h2", 3 => "blockquote", 4 => "ul", _ => "p",
        };
        let styled = |v: &str| {
            let v = if row.bold { format!("<strong>{v}</strong>") } else { v.to_owned() };
            if row.italic { format!("<em>{v}</em>") } else { v }
        };
        let inner = if row.kind == 4 {
            format!("<li>{}</li>", content.split('\n').map(styled).collect::<Vec<_>>().join("</li><li>"))
        } else if content.is_empty() { "<br>".to_owned() } else { content.replace('\n', "<br>") };
        let inner = if row.kind == 4 { inner } else { styled(&inner) };
        html.push_str(&format!("<{tag}>{inner}</{tag}>"));
    }
    Some(html)
}

