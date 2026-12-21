use crate::{AppWindow, WritingBlock};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

// Byte counts refer to the plain UTF-8 body, with one LF between blocks.
// A legacy draft or stale offsets always fall back to the full plain body.
pub type Layout = Vec<(usize, i32, bool, bool)>;

fn decode(body: &str, layout: &Layout) -> Option<Vec<WritingBlock>> {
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

pub fn load(ui: &AppWindow, body: &str, layout: &Layout) {
    let rows = decode(body, layout).unwrap_or_else(|| vec![
        WritingBlock { value: body.into(), ..Default::default() }
    ]);
    ui.set_active_block(0);
    ui.set_writing(ModelRc::new(VecModel::from(rows)));
}

pub fn read(ui: &AppWindow) -> (String, Layout) {
    let mut body = String::new();
    let mut layout = Vec::new();
    for row in ui.get_writing().iter() {
        if !layout.is_empty() { body.push('\n'); }
        body.push_str(&row.value);
        layout.push((row.value.len(), row.kind, row.bold, row.italic));
    }
    (body, layout)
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

pub fn attach(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_format_block(move |op| {
        let Some(ui) = weak.upgrade() else { return };
        let model = ui.get_writing();
        let i = ui.get_active_block() as usize;
        let Some(mut row) = model.row_data(i) else { return };
        match op {
            0 => { row.kind = 0; row.bold = false; row.italic = false; }
            1..=4 => row.kind = if row.kind == op { 0 } else { op },
            5 => row.bold = !row.bold,
            6 => row.italic = !row.italic,
            7 | 8 => {
                let Some(rows) = model.as_any().downcast_ref::<VecModel<WritingBlock>>() else { return };
                if op == 7 && rows.row_count() < 512 {
                    rows.insert(i + 1, WritingBlock::default());
                    ui.set_active_block((i + 1) as i32);
                } else if op == 8 && row.value.is_empty() && rows.row_count() > 1 {
                    ui.set_active_block(i.saturating_sub(1) as i32);
                    rows.remove(i);
                }
                return;
            }
            _ => return,
        }
        model.set_row_data(i, row);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_layout_and_html() {
        let layout = vec![(2, 1, false, false), (3, 4, true, true)];
        let body = "Á\n<\n&";
        let result = render(body, &layout).unwrap();
        assert!(result.starts_with("<h1>Á</h1>"));
        assert!(result.contains("&lt;</strong></em></li><li><em><strong>&amp;"));
        assert!(decode("é", &vec![(1,0,false,false)]).is_none());
        assert!(decode("extra", &layout).is_none());
        assert!(render("plain", &vec![(5,0,false,false)]).is_none());
    }
}
