// Headless native UI smoke test. All displayed mail is fictional.
use super::*;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{PhysicalSize, Rgb8Pixel};
struct PreviewPlatform(Rc<MinimalSoftwareWindow>);
impl Platform for PreviewPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}
fn render(w: &MinimalSoftwareWindow, name: &str, width: u32, height: u32) {
    w.set_size(PhysicalSize::new(width, height));
    w.request_redraw();
    slint::platform::update_timers_and_animations();
    let mut buffer = vec![Rgb8Pixel::default(); width as usize * height as usize];
    assert!(w.draw_if_needed(|r| {
        r.render(&mut buffer, width as usize);
    }));
    assert!(
        buffer.iter().any(|b| *b != buffer[0]),
        "{name}: blank frame"
    );
    if let Some(dir) = std::env::var_os("DADO_RENDER_PREVIEW_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = buffer
            .into_iter()
            .flat_map(|p| [p.r, p.g, p.b])
            .collect::<Vec<_>>();
        image::save_buffer(
            dir.join(format!("{name}.png")),
            &bytes,
            width,
            height,
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
}
fn account(provider: &str, name: &str, email: &str) -> Account {
    let mut a = Account::preset(provider, "imap");
    a.name = name.into();
    a.email = email.into();
    a.username = email.into();
    a
}
#[test]
fn renders_mail_workspace_and_search() {
    let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(PreviewPlatform(w.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    ui.set_es(true);
    ui.set_dark(false);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let a = account("gmail", "Personal", "luis@example.com");
    let b = account("outlook", "Trabajo", "work@example.org");
    store.save_account(&a).unwrap();
    store.save_account(&b).unwrap();
    let mut s = State {
        store,
        accounts: vec![a.clone(), b.clone()],
        prefs: Preferences::default(),
        route: Route {
            account: "".into(),
            folder: ":unified".into(),
        },
        expanded: [a.id.clone(), b.id.clone()].into_iter().collect(),
        selected: None,
        parsed: None,
        pages: HashMap::new(),
        limit: 240,
        draft: None,
        edit_account: None,
        pending: None,
        destinations: vec![],
        sync_errors: vec![],
        last_sync: Instant::now(),
    };
    let examples = [
        (
            "Lucía Martín",
            "Revisión de la nueva propuesta",
            "10:42",
            true,
            true,
        ),
        (
            "Equipo de diseño",
            "Materiales de la reunión del lunes",
            "09:15",
            true,
            false,
        ),
        (
            "Alex Romero",
            "Documentación del proyecto",
            "Ayer",
            false,
            false,
        ),
        (
            "Dado Estudio",
            "Novedades de diciembre",
            "Ayer",
            false,
            false,
        ),
        (
            "Clara López",
            "Confirmación de la reunión",
            "Vie",
            false,
            true,
        ),
        (
            "Café Central",
            "Tu reserva está confirmada",
            "Jue",
            false,
            false,
        ),
    ];
    for (account, start, end) in [(&a, 0, 3), (&b, 3, 6)] {
        let rows = examples[start..end]
            .iter()
            .enumerate()
            .map(|(i, (sender, subject, date, unread, starred))| Summary {
                account: account.id.clone(),
                folder: "INBOX".into(),
                validity: "1".into(),
                uid: (i + 1).to_string(),
                sender: sender.to_string(),
                recipients: account.email.clone(),
                subject: subject.to_string(),
                date: date.to_string(),
                timestamp: 100 - (start + i) as i64,
                unread: *unread,
                starred: *starred,
                size: 200,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let folders = vec![
            Folder {
                name: "INBOX".into(),
                label: "Inbox".into(),
                kind: "inbox".into(),
            },
            Folder {
                name: "Sent".into(),
                label: "Sent".into(),
                kind: "sent".into(),
            },
            Folder {
                name: "Archive".into(),
                label: "Archive".into(),
                kind: "archive".into(),
            },
            Folder {
                name: "Trash".into(),
                label: "Trash".into(),
                kind: "trash".into(),
            },
        ];
        s.store
            .merge(
                &SyncPage {
                    account: account.id.clone(),
                    folder: "INBOX".into(),
                    validity: "1".into(),
                    total: rows.len(),
                    rows,
                    folders,
                    ..Default::default()
                },
                "imap",
            )
            .unwrap();
    }
    refresh(&ui, &s).unwrap();
    let m = s.store.list("", ":unified", "", "", 10).unwrap().remove(0);
    s.selected = Some(m.id);
    read_info(&ui, &mut s, &m).unwrap();
    display_body(&ui,&mut s,Parsed{text:"Hola Luis,\n\nTe envío la propuesta actualizada para que podamos revisarla con calma antes de la reunión del lunes. He incorporado los últimos cambios que comentamos y añadido las referencias del proyecto.\n\nCuando puedas, échale un vistazo y dime qué te parece.\n\n¡Gracias!\n\nLucía".into(),attachments:vec![Attachment{index:0,filename:"Propuesta.pdf".into(),media_type:"application/pdf".into(),size:281600}]});
    ui.set_status("Correo actualizado · 2 cuentas".into());
    ui.show().unwrap();
    render(&w, "mail-light", 1320, 820);
    ui.set_dark(true);
    render(&w, "mail-dark", 1320, 820);
    render(&w, "mail-compact", 940, 630);
    ui.set_dark(false);
    render(&w, "mail-light", 1320, 820);
    // Global shortcut focuses the local search field.
    use slint::platform::{Key, WindowEvent};
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "f".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "f".into() });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "z".into() });
    assert_eq!(ui.get_search().as_str(), "z");
    ui.set_search("".into());
    compose(&ui, &mut s, "reply").unwrap();
    ui.set_compose_to("lucia@example.com".into());
    ui.set_compose_body(
        "Hola Lucía,\n\n¡Perfecto! Lo reviso esta tarde y te comento.\n\nGracias.".into(),
    );
    editor::attach(&ui);
    editor::load(&ui, &ui.get_compose_body(), &Default::default());
    ui.set_paper_width(480);
    ui.set_paper_height(190);
    let command = |op:&str, shift:bool| ui.invoke_editor_action(op.into(),"".into(),0,0,shift,false);
    command("end",true);
    assert!(command("bold",false));
    assert!(command("undo",false));
    assert!(command("redo",false));
    command("home",false);
    let (body,layout)=editor::read(&ui);
    assert!(editor::render(&body,&layout).unwrap().contains("<strong>"));
    assert_eq!(body,ui.get_compose_body().as_str());
    let draft = draft_from_ui(&ui, &s).unwrap();
    assert_eq!(draft.body, ui.get_compose_body().as_str());
    assert_eq!(draft.writing,layout);
    s.store.draft(&draft).unwrap();
    let saved = s.store.drafts(&draft.account).unwrap().into_iter()
        .find(|d| d.id == draft.id).unwrap();
    assert_eq!(saved.writing, draft.writing);
    show_draft(&ui, &mut s, saved).unwrap();
    assert_eq!(editor::read(&ui), (draft.body, draft.writing));
    render(&w, "mail-compose", 1320, 820);
    {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(405., 415.);
        for event in [
            WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
            WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
            WindowEvent::KeyPressed { text: "ñ".into() },
            WindowEvent::KeyReleased { text: "ñ".into() },
        ] { ui.window().dispatch_event(event); }
        assert_eq!(editor::read(&ui).0.len(),body.len()+2);
        command("undo",false);
        assert_eq!(editor::read(&ui).0,body);
    }
    render(&w,"mail-compose-compact",1024,630);
    ui.set_settings_open(true);
    render(&w,"mail-settings",1024,630);
    ui.set_settings_open(false);

    ui.set_composer(false);
    edit_account(&ui, &mut s, None);
    ui.set_p_name("Personal".into());
    ui.set_p_email("luis@example.com".into());
    render(&w, "mail-account", 1320, 820);
    ui.set_account_form(false);
    ui.set_suite_welcome(true);
    ui.set_suite_update("Comprueba las nuevas versiones cuando quieras.".into());
    render(&w, "mail-welcome", 1320, 820);
    ui.hide().unwrap();
}
