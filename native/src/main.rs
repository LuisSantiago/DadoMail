#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod feedback;
mod mime;
mod model;
mod oauth;
mod protocol;
mod store;
mod suite_native;
mod editor;
use fs2::FileExt;
use model::*;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use store::Store;
slint::include_modules!();
fn ss(s: &str) -> SharedString {
    s.into()
}
fn md<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}
fn tr(es: bool, a: &str, b: &str) -> SharedString {
    ss(if es { a } else { b })
}
fn fmt_size(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    }
}
fn initial(value: &str) -> String {
    let s = value.trim_matches(['"', ' ']);
    let c = s
        .split_whitespace()
        .take(2)
        .filter_map(|s| s.chars().find(|c| c.is_alphanumeric()))
        .flat_map(char::to_uppercase)
        .collect::<String>();
    if c.is_empty() {
        "@".into()
    } else {
        c
    }
}
fn label(es: bool, kind: &str, fallback: &str) -> String {
    match kind {
        "inbox" => {
            if es {
                "Recibidos"
            } else {
                "Inbox"
            }
        }
        "sent" => {
            if es {
                "Enviados"
            } else {
                "Sent"
            }
        }
        "drafts" => {
            if es {
                "Borradores"
            } else {
                "Drafts"
            }
        }
        "trash" => {
            if es {
                "Papelera"
            } else {
                "Trash"
            }
        }
        "archive" => {
            if es {
                "Archivo"
            } else {
                "Archive"
            }
        }
        "junk" => {
            if es {
                "Correo no deseado"
            } else {
                "Junk"
            }
        }
        _ => fallback,
    }
    .to_owned()
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Route {
    account: String,
    folder: String,
}
struct State {
    store: Store,
    accounts: Vec<Account>,
    prefs: Preferences,
    route: Route,
    expanded: HashSet<String>,
    selected: Option<i64>,
    parsed: Option<Parsed>,
    pages: HashMap<(String, String), (usize, bool)>,
    limit: usize,
    draft: Option<Draft>,
    edit_account: Option<String>,
    pending: Option<(String, String)>,
    destinations: Vec<Folder>,
    sync_errors: Vec<String>,
    last_sync: Instant,
}
impl State {
    fn account(&self, id: &str) -> Res<Account> {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or("Cuenta no encontrada.".into())
    }
}
enum Event {
    SyncPage(String, Res<SyncPage>),
    SyncDone,
    Account(Res<Account>),
    Body {
        i: i64,
        result: Res<(Option<Vec<u8>>, Parsed, bool)>,
        network: bool,
    },
    Flag {
        i: i64,
        read: bool,
        star: bool,
        result: Res<()>,
    },
    Move {
        i: i64,
        result: Res<()>,
    },
    Sent {
        account: Account,
        draft: Draft,
        result: Res<Vec<u8>>,
    },
    Removed {
        account: String,
        result: Res<()>,
    },
}
type Inbox = Arc<Mutex<VecDeque<Event>>>;
#[derive(Clone)]
struct Poster {
    ui: slint::Weak<AppWindow>,
    inbox: Inbox,
}
impl Poster {
    fn send(&self, event: Event) {
        if let Ok(mut q) = self.inbox.lock() {
            q.push_back(event);
        }
        let _ = self
            .ui
            .upgrade_in_event_loop(|ui| ui.invoke_command("event".into(), "".into()));
    }
}
fn worker(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("dadomail-io".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(f)
        .expect("background worker");
}
fn route_key(account: &str, folder: &str) -> String {
    serde_json::to_string(&Route {
        account: account.into(),
        folder: folder.into(),
    })
    .unwrap()
}
fn refresh_nav(ui: &AppWindow, s: &State) {
    let es = ui.get_es();
    let mut rows = vec![];
    let mut add = |account: &str,
                   folder: &str,
                   name: &str,
                   kind: &str,
                   sub: &str,
                   depth: i32,
                   count: usize| {
        rows.push(NavRow {
            key: route_key(account, folder).into(),
            label: ss(name),
            subtitle: ss(sub),
            kind: ss(kind),
            depth,
            count: if count == 0 {
                "".into()
            } else {
                count.to_string().into()
            },
            selected: !ui.get_unread_only() && s.route.account == account && s.route.folder == folder,
            initials: initial(name).into(),
            expanded: s.expanded.contains(account),
        });
    };
    add(
        "",
        ":unified",
        if es {
            "Entrada"
        } else {
            "Unified inbox"
        },
        "inbox",
        "",
        0,
        s.store.unread("", "INBOX"),
    );
    add(
        "",
        ":starred",
        if es { "Destacados" } else { "Starred" },
        "star",
        "",
        0,
        0,
    );
    add(
        "",
        LOCAL_DRAFTS,
        &label(es, "drafts", ""),
        "drafts",
        "",
        0,
        s.store.drafts("").map(|v| v.len()).unwrap_or(0),
    );
    add(
        "",
        LOCAL_SENT,
        if es { "Enviados locales" } else { "Local sent" },
        "sent",
        "",
        0,
        0,
    );
    add(
        "",
        LOCAL_TRASH,
        if es { "Papelera local" } else { "Local trash" },
        "trash",
        "",
        0,
        0,
    );
    for a in &s.accounts {
        add(
            &a.id,
            ":account",
            &a.name,
            "account",
            &a.email,
            0,
            s.store.unread(&a.id, "INBOX"),
        );
        if !s.expanded.contains(&a.id) {
            continue;
        }
        let mut fs = s.store.folders(&a.id).unwrap_or_default();
        if !fs.iter().any(|f| f.name == "INBOX") {
            fs.insert(
                0,
                Folder {
                    name: "INBOX".into(),
                    label: "Inbox".into(),
                    kind: "inbox".into(),
                },
            );
        }
        for f in fs {
            let n = label(es, &f.kind, &f.label);
            add(
                &a.id,
                &f.name,
                &n,
                &f.kind,
                "",
                1,
                s.store.unread(&a.id, &f.name),
            );
        }
    }
    let first_account = rows.iter().position(|row| row.kind=="account").unwrap_or(rows.len());
    let accounts = rows.split_off(first_account);
    ui.set_shortcuts(md(rows));
    ui.set_navigation(md(accounts));
    ui.set_has_accounts(!s.accounts.is_empty());
    ui.set_account_selected(!s.route.account.is_empty());
    ui.set_account_options(md(s
        .accounts
        .iter()
        .map(|a| format!("{} · {}", a.name, a.email).into())
        .collect()));
}
fn refresh_list(ui: &AppWindow, s: &State) -> Res<()> {
    let es = ui.get_es();
    let folder = &s.route.folder;
    let title = match folder.as_str() {
        ":unified" => {
            if es {
                "Bandeja unificada"
            } else {
                "Unified inbox"
            }
        }
        ":starred" => {
            if es {
                "Destacados"
            } else {
                "Starred"
            }
        }
        LOCAL_DRAFTS => {
            if es {
                "Borradores"
            } else {
                "Drafts"
            }
        }
        LOCAL_SENT => {
            if es {
                "Enviados locales"
            } else {
                "Local sent"
            }
        }
        LOCAL_TRASH => {
            if es {
                "Papelera local"
            } else {
                "Local trash"
            }
        }
        _ => "",
    };
    let title = if title.is_empty() {
        s.store
            .folders(&s.route.account)?
            .into_iter()
            .find(|f| f.name == *folder)
            .map(|f| label(es, &f.kind, &f.label))
            .unwrap_or_else(|| {
                if folder == "INBOX" {
                    label(es, "inbox", "")
                } else {
                    folder.clone()
                }
            })
    } else {
        title.into()
    };
    ui.set_folder_title(title.into());
    let search = ui.get_search().to_string();
    if folder == LOCAL_DRAFTS {
        let rows = s
            .store
            .drafts(&s.route.account)?
            .into_iter()
            .filter(|d| {
                format!("{} {}", d.to, d.subject)
                    .to_lowercase()
                    .contains(&search.to_lowercase())
            })
            .map(|d| {
                let account = s.account(&d.account).map(|a| a.email).unwrap_or_default();
                MailRow {
                    key: format!("d:{}", d.id).into(),
                    sender: ss(if d.to.is_empty() {
                        "(Sin destinatario)"
                    } else {
                        &d.to
                    }),
                    subject: ss(if d.subject.is_empty() {
                        "(Sin asunto)"
                    } else {
                        &d.subject
                    }),
                    date: "".into(),
                    account: account.into(),
                    unread: false,
                    starred: false,
                    initials: "✎".into(),
                }
            })
            .collect::<Vec<_>>();
        ui.set_folder_detail(
            format!(
                "{} {}",
                rows.len(),
                if es {
                    "borradores locales"
                } else {
                    "local drafts"
                }
            )
            .into(),
        );
        ui.set_messages(md(rows));
        ui.set_more(false);
        return Ok(());
    }
    let rows = s.store.list(
        &s.route.account,
        folder,
        &search,
        if ui.get_unread_only() { "unread" } else { "" },
        s.limit + 1,
    )?;
    let more_cached = rows.len() > s.limit;
    let count = rows.len().min(s.limit);
    let more_server = if folder == ":unified" {
        s.accounts.iter().any(|a| {
            s.pages
                .get(&(a.id.clone(), "INBOX".into()))
                .is_some_and(|p| p.1)
        })
    } else {
        s.pages
            .get(&(s.route.account.clone(), folder.clone()))
            .is_some_and(|p| p.1)
    };
    ui.set_more(more_cached || more_server);
    ui.set_folder_detail(
        format!(
            "{count} {}{}",
            if es {
                "mensajes en caché"
            } else {
                "cached messages"
            },
            if more_cached { "+" } else { "" }
        )
        .into(),
    );
    ui.set_messages(md(rows
        .into_iter()
        .take(s.limit)
        .map(|m| {
            let account = s.account(&m.account).map(|a| a.email).unwrap_or_default();
            MailRow {
                key: m.id.to_string().into(),
                sender: ss(if m.sender.is_empty() {
                    &m.recipients
                } else {
                    &m.sender
                }),
                subject: ss(if m.subject.is_empty() {
                    if es {
                        "(Sin asunto)"
                    } else {
                        "(No subject)"
                    }
                } else {
                    &m.subject
                }),
                date: ss(&m.date),
                account: account.into(),
                unread: m.unread,
                starred: m.starred,
                initials: initial(&m.sender).into(),
            }
        })
        .collect()));
    Ok(())
}
fn refresh(ui: &AppWindow, s: &State) -> Res<()> {
    refresh_nav(ui, s);
    refresh_list(ui, s)
}
fn clear_reader(ui: &AppWindow, s: &mut State) {
    s.selected = None;
    s.parsed = None;
    ui.set_selected_id("".into());
    ui.set_message_selected(false);
    ui.set_read_attachments(md(vec![]));
    ui.set_read_body("".into());
}
fn read_info(ui: &AppWindow, s: &mut State, m: &Summary) -> Res<()> {
    let a = s.account(&m.account)?;
    ui.set_selected_id(m.id.to_string().into());
    ui.set_message_selected(true);
    ui.set_message_starred(m.starred);
    ui.set_message_unread(m.unread);
    ui.set_read_subject(ss(if m.subject.is_empty() {
        if ui.get_es() {
            "(Sin asunto)"
        } else {
            "(No subject)"
        }
    } else {
        &m.subject
    }));
    ui.set_read_from(ss(&m.sender));
    ui.set_read_to(ss(&m.recipients));
    ui.set_read_date(ss(&m.date));
    ui.set_read_account(a.email.into());
    ui.set_read_initials(initial(&m.sender).into());
    let remote = a.protocol == "imap" && m.validity != "local" && !m.folder.starts_with(":local-");
    s.destinations = if remote {
        s.store
            .folders(&m.account)?
            .into_iter()
            .filter(|f| f.name != m.folder)
            .collect()
    } else {
        vec![]
    };
    if m.folder == LOCAL_TRASH {
        if m.validity == "local" {
            s.destinations.push(Folder {
                name: LOCAL_SENT.into(),
                label: "Sent".into(),
                kind: "sent".into(),
            })
        } else if a.protocol == "pop3" {
            s.destinations.push(Folder {
                name: "INBOX".into(),
                label: "Inbox".into(),
                kind: "inbox".into(),
            })
        }
    }
    ui.set_destinations(md(s
        .destinations
        .iter()
        .map(|f| label(ui.get_es(), &f.kind, &f.label).into())
        .collect()));
    ui.set_move_index(if s.destinations.is_empty() { -1 } else { 0 });
    ui.set_message_movable(!s.destinations.is_empty());
    ui.set_message_archivable(remote && s.destinations.iter().any(|f| f.kind == "archive"));
    ui.set_message_trashable(if remote {
        s.destinations.iter().any(|f| f.kind == "trash")
    } else {
        m.folder != LOCAL_TRASH
    });
    Ok(())
}
fn display_body(ui: &AppWindow, s: &mut State, p: Parsed) {
    ui.set_read_body(ss(&p.text));
    ui.set_read_attachments(md(p
        .attachments
        .iter()
        .map(|a| AttachmentRow {
            label: ss(&a.filename),
            detail: format!("{} · {}", a.media_type, fmt_size(a.size)).into(),
            index: a.index as i32,
        })
        .collect()));
    s.parsed = Some(p);
}
fn start_sync(ui: &AppWindow, s: &mut State, poster: &Poster, all: bool, older: bool) -> Res<()> {
    if ui.get_busy() || s.accounts.is_empty() {
        return Ok(());
    }
    let mut jobs = vec![];
    let mut add = |a: Account, folder: String| {
        if folder.starts_with(':') {
            return;
        }
        let offset = if older {
            match s.pages.get(&(a.id.clone(), folder.clone())) {
                Some((n, true)) => n + PAGE,
                _ => return,
            }
        } else {
            0
        };
        let known = if a.protocol == "pop3" {
            s.store.known_pop(&a.id)
        } else {
            HashSet::new()
        };
        jobs.push((a, folder, offset, known));
    };
    if all || s.route.folder == ":unified" || s.route.account.is_empty() {
        for a in &s.accounts {
            add(a.clone(), "INBOX".into());
        }
    } else {
        add(s.account(&s.route.account)?, s.route.folder.clone());
    }
    if jobs.is_empty() {
        return Ok(());
    }
    s.sync_errors.clear();
    s.last_sync = Instant::now();
    ui.set_busy(true);
    ui.set_status(tr(ui.get_es(), "Sincronizando correo…", "Syncing mail…"));
    let p = poster.clone();
    worker(move || {
        for (a, folder, offset, known) in jobs {
            let result = protocol::sync(&a, &folder, offset, &known);
            p.send(Event::SyncPage(a.id.clone(), result));
        }
        p.send(Event::SyncDone);
    });
    Ok(())
}
fn open_message(ui: &AppWindow, s: &mut State, poster: &Poster, id: i64) -> Res<()> {
    let m = s.store.message(id)?;
    s.selected = Some(id);
    s.parsed = None;
    read_info(ui, s, &m)?;
    ui.set_read_attachments(md(vec![]));
    if let Some(raw) = s.store.raw(id)? {
        ui.set_read_body(tr(ui.get_es(), "Preparando mensaje…", "Preparing message…"));
        let p = poster.clone();
        worker(move || {
            p.send(Event::Body {
                i: id,
                result: mime::parse(&raw).map(|v| (None, v, false)),
                network: false,
            })
        });
        if m.unread {
            let a = s.account(&m.account)?;
            if a.protocol == "pop3" || m.validity == "local" || m.folder.starts_with(":local-") {
                s.store.flags(id, false, m.starred)?;
                ui.set_message_unread(false);
                refresh(ui, s)?;
            } else if !ui.get_busy() {
                change_flag(ui, s, poster, "read", true)?;
            }
        }
        return Ok(());
    }
    if ui.get_busy() {
        ui.set_read_body(tr(
            ui.get_es(),
            "Hay una operación en curso. Vuelve a seleccionar el mensaje al terminar.",
            "Another operation is running. Select the message again when it finishes.",
        ));
        return Ok(());
    }
    ui.set_read_body(tr(
        ui.get_es(),
        "Descargando mensaje…",
        "Downloading message…",
    ));
    ui.set_busy(true);
    let a = s.account(&m.account)?;
    let p = poster.clone();
    worker(move || {
        let result = protocol::fetch(&a, &m).and_then(|(raw, seen)| {
            let parsed = mime::parse(&raw)?;
            Ok((Some(raw), parsed, seen))
        });
        p.send(Event::Body {
            i: id,
            result,
            network: true,
        });
    });
    Ok(())
}
fn change_flag(
    ui: &AppWindow,
    s: &mut State,
    poster: &Poster,
    action: &str,
    value: bool,
) -> Res<()> {
    if ui.get_busy() {
        return Ok(());
    }
    let id = s.selected.ok_or("Selecciona un mensaje.")?;
    let m = s.store.message(id)?;
    let a = s.account(&m.account)?;
    let (read, star) = if action == "read" {
        (!value, m.starred)
    } else {
        (m.unread, value)
    };
    if a.protocol == "pop3" || m.validity == "local" || m.folder.starts_with(":local-") {
        s.store.flags(id, read, star)?;
        read_info(ui, s, &s.store.message(id)?)?;
        refresh(ui, s)?;
        return Ok(());
    }
    let p = poster.clone();
    let action = action.to_owned();
    ui.set_busy(true);
    worker(move || {
        let result = protocol::remote_flag(&a, &m, &action, value);
        p.send(Event::Flag {
            i: id,
            read,
            star,
            result,
        });
    });
    Ok(())
}
fn move_mail(ui: &AppWindow, s: &mut State, poster: &Poster, dest: &str) -> Res<()> {
    if ui.get_busy() {
        return Ok(());
    }
    let id = s.selected.ok_or("Selecciona un mensaje.")?;
    let m = s.store.message(id)?;
    let a = s.account(&m.account)?;
    if a.protocol == "pop3" || m.validity == "local" || m.folder.starts_with(":local-") {
        if !(dest == LOCAL_TRASH && m.folder != LOCAL_TRASH
            || m.folder == LOCAL_TRASH
                && ((m.validity == "local" && dest == LOCAL_SENT)
                    || (m.validity != "local" && a.protocol == "pop3" && dest == "INBOX")))
        {
            return Err("Destino local inválido.".into());
        }
        // POP does not issue DELE. The UID stays in the cache to avoid reimporting discarded mail.
        s.store.local_move(id, dest)?;
        clear_reader(ui, s);
        refresh(ui, s)?;
        ui.set_status(tr(
            ui.get_es(),
            "Mensaje movido localmente",
            "Message moved locally",
        ));
        return Ok(());
    }
    if !s.destinations.iter().any(|f| f.name == dest) {
        return Err("Destino inválido.".into());
    }
    let p = poster.clone();
    let dest = dest.to_owned();
    ui.set_busy(true);
    worker(move || {
        let result = protocol::remote_move(&a, &m, &dest);
        p.send(Event::Move { i: id, result });
    });
    Ok(())
}
fn confirm(ui: &AppWindow, s: &mut State, action: &str, arg: &str, title: &str, text: &str) {
    s.pending = Some((action.into(), arg.into()));
    ui.set_confirm_title(ss(title));
    ui.set_confirm_text(ss(text));
    ui.set_confirming(true);
}
fn form_preset(ui: &AppWindow, a: &Account) {
    ui.set_p_incoming(ss(&a.incoming_host));
    ui.set_p_incoming_port(a.incoming_port.to_string().into());
    ui.set_p_incoming_tls(ss(&a.incoming_tls));
    ui.set_p_smtp(ss(&a.smtp_host));
    ui.set_p_smtp_port(a.smtp_port.to_string().into());
    ui.set_p_smtp_tls(ss(&a.smtp_tls));
    ui.set_p_auth(if a.oauth() {
        "OAuth".into()
    } else {
        "Password".into()
    });
    ui.set_p_client_id(ss(&a.client_id));
}
fn provider_label(p: &str) -> &str {
    match p {
        "gmail" => "Gmail",
        "outlook" => "Outlook",
        "microsoft365" => "Microsoft 365",
        "yahoo" => "Yahoo",
        "icloud" => "iCloud",
        _ => "Manual",
    }
}
fn provider_key(p: &str) -> &str {
    match p {
        "Gmail" => "gmail",
        "Outlook" => "outlook",
        "Microsoft 365" => "microsoft365",
        "Yahoo" => "yahoo",
        "iCloud" => "icloud",
        _ => "manual",
    }
}
fn edit_account(ui: &AppWindow, s: &mut State, a: Option<Account>) {
    let editing = a.is_some();
    s.edit_account = a.as_ref().map(|a| a.id.clone());
    let a = a.unwrap_or_else(|| Account::preset("gmail", "imap"));
    ui.set_editing_account(editing);
    ui.set_p_name(ss(&a.name));
    ui.set_p_email(ss(&a.email));
    ui.set_p_user(ss(&a.username));
    ui.set_p_provider(ss(provider_label(&a.provider)));
    ui.set_p_protocol(if a.protocol == "imap" {
        "IMAP".into()
    } else {
        "POP3".into()
    });
    form_preset(ui, &a);
    ui.set_p_password("".into());
    ui.set_p_client_secret("".into());
    ui.set_account_form(true);
    ui.set_status("".into());
}
fn save_account(ui: &AppWindow, s: &mut State, poster: &Poster) -> Res<()> {
    if ui.get_busy() || !ui.get_account_form() {
        return Ok(());
    }
    if s.accounts.len() >= 32 && s.edit_account.is_none() {
        return Err("Máximo de 32 cuentas.".into());
    }
    let mut a = Account::preset(
        provider_key(ui.get_p_provider().as_str()),
        if ui.get_p_protocol() == "POP3" {
            "pop3"
        } else {
            "imap"
        },
    );
    a.name = ui.get_p_name().trim().into();
    a.email = ui.get_p_email().trim().into();
    a.username = if ui.get_p_user().trim().is_empty() {
        a.email.clone()
    } else {
        ui.get_p_user().trim().into()
    };
    a.auth = if ui.get_p_auth() == "OAuth" {
        "oauth".into()
    } else {
        "password".into()
    };
    a.incoming_host = ui.get_p_incoming().trim().to_ascii_lowercase();
    a.incoming_port = ui
        .get_p_incoming_port()
        .parse()
        .map_err(|_| "Puerto entrante incorrecto.")?;
    a.incoming_tls = ui.get_p_incoming_tls().to_string();
    a.smtp_host = ui.get_p_smtp().trim().to_ascii_lowercase();
    a.smtp_port = ui
        .get_p_smtp_port()
        .parse()
        .map_err(|_| "Puerto SMTP incorrecto.")?;
    a.smtp_tls = ui.get_p_smtp_tls().to_string();
    a.client_id = ui.get_p_client_id().trim().into();
    let is_edit = s.edit_account.is_some();
    if let Some(id) = &s.edit_account {
        let old = s.account(id)?;
        let name = a.name.clone();
        let client = a.client_id.clone();
        a = old;
        a.name = name;
        a.client_id = client;
    } else if s.accounts.iter().any(|x| {
        x.email.eq_ignore_ascii_case(&a.email)
            && x.incoming_host == a.incoming_host
            && x.protocol == a.protocol
    }) {
        return Err("Esta cuenta ya está configurada.".into());
    }
    a.validate()?;
    let password = ZeroizingString::new(ui.get_p_password().to_string());
    let client_secret = ZeroizingString::new(ui.get_p_client_secret().to_string());
    ui.set_p_password("".into());
    ui.set_p_client_secret("".into());
    ui.set_busy(true);
    ui.set_status(tr(
        ui.get_es(),
        "Comprobando la cuenta. Autoriza en el navegador si se abre.",
        "Checking account. Authorize in the browser if prompted.",
    ));
    let p = poster.clone();
    worker(move || {
        let result = (|| -> Res<Account> {
            let mut cred = if is_edit {
                credential(&a.id).unwrap_or_default()
            } else {
                Credential::default()
            };
            if a.oauth() {
                if !client_secret.is_empty() {
                    cred.client_secret = client_secret.to_string();
                }
                oauth::authorize(&a, &mut cred)?;
            } else if !password.is_empty() {
                cred.password = password.to_string();
            }
            protocol::verify(&a, &mut cred)?;
            save_credential(&a.id, &cred)?;
            Ok(a)
        })();
        p.send(Event::Account(result));
    });
    Ok(())
}
type ZeroizingString = zeroize::Zeroizing<String>;
fn compose_files(ui: &AppWindow, d: &Draft) {
    ui.set_compose_files(md(d
        .attachments
        .iter()
        .enumerate()
        .map(|(i, f)| AttachmentRow {
            label: f
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
                .into(),
            detail: std::fs::metadata(f)
                .map(|m| fmt_size(m.len() as usize))
                .unwrap_or_else(|_| "Missing".into())
                .into(),
            index: i as i32,
        })
        .collect()));
}
fn show_draft(ui: &AppWindow, s: &mut State, d: Draft) -> Res<()> {
    ui.set_compose_account(
        s.accounts
            .iter()
            .position(|a| a.id == d.account)
            .ok_or("Cuenta de envío no encontrada.")? as i32,
    );
    ui.set_compose_to(ss(&d.to));
    ui.set_compose_cc(ss(&d.cc));
    ui.set_compose_bcc(ss(&d.bcc));
    ui.set_compose_subject(ss(&d.subject));
    editor::load(ui, &d.body, &d.writing);
    compose_files(ui, &d);
    s.draft = Some(d);
    ui.set_composer(true);
    Ok(())
}
fn compose(ui: &AppWindow, s: &mut State, mode: &str) -> Res<()> {
    if ui.get_composer() {
        return Ok(());
    }
    let m = s.selected.and_then(|id| s.store.message(id).ok());
    let account = if matches!(mode, "reply" | "forward") {
        m.as_ref().map(|m| m.account.clone())
    } else if !s.route.account.is_empty() {
        Some(s.route.account.clone())
    } else {
        None
    }
    .or_else(|| s.accounts.first().map(|a| a.id.clone()))
    .ok_or("Añade una cuenta primero.")?;
    let mut d = Draft {
        id: uuid::Uuid::new_v4().to_string(),
        account,
        ..Default::default()
    };
    if matches!(mode, "reply" | "forward") {
        let m = m.ok_or("Selecciona un mensaje.")?;
        let body = s
            .parsed
            .as_ref()
            .ok_or("Descarga el mensaje antes de responder.")?;
        d.subject = if mode == "reply" {
            if m.subject.to_lowercase().starts_with("re:") {
                m.subject.clone()
            } else {
                format!("Re: {}", m.subject)
            }
        } else {
            format!("Fwd: {}", m.subject)
        };
        if mode == "reply" {
            d.to = mime::reply_address(&m);
            d.in_reply_to = m.message_id.clone();
            d.references = format!("{} {}", m.references, m.message_id)
                .trim()
                .to_owned();
        }
        d.body = format!(
            "\n\n{} {}:\n{}",
            if mode == "reply" {
                "El"
            } else {
                "Mensaje reenviado de"
            },
            m.sender,
            body.text
                .lines()
                .map(|l| format!("> {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    show_draft(ui, s, d)
}
fn draft_from_ui(ui: &AppWindow, s: &State) -> Res<Draft> {
    let mut d = s.draft.clone().ok_or("No hay borrador.")?;
    d.account = s
        .accounts
        .get(ui.get_compose_account() as usize)
        .ok_or("Selecciona una cuenta de envío.")?
        .id
        .clone();
    d.to = ui.get_compose_to().to_string();
    d.cc = ui.get_compose_cc().to_string();
    d.bcc = ui.get_compose_bcc().to_string();
    d.subject = ui.get_compose_subject().to_string();
    (d.body, d.writing) = editor::read(ui);
    Ok(d)
}
fn save_draft(ui: &AppWindow, s: &mut State, close: bool) -> Res<()> {
    if !ui.get_composer() {
        return Ok(());
    }
    let d = draft_from_ui(ui, s)?;
    if d.to.is_empty()
        && d.cc.is_empty()
        && d.bcc.is_empty()
        && d.subject.is_empty()
        && d.body.is_empty()
        && d.attachments.is_empty()
    {
        s.store.remove_draft(&d.id)?;
    } else {
        s.store.draft(&d)?;
    }
    s.draft = Some(d);
    if close {
        ui.set_composer(false);
        s.draft = None;
        ui.set_status(tr(ui.get_es(), "Borrador guardado", "Draft saved"));
        refresh(ui, s)?;
    }
    Ok(())
}
fn event(ui: &AppWindow, s: &mut State, p: &Poster, e: Event) -> Res<()> {
    match e {
        Event::SyncPage(id, r) => match r {
            Ok(page) => {
                let a = s.account(&id)?;
                s.pages
                    .insert((id, page.folder.clone()), (page.offset, page.has_more));
                s.store.merge(&page, &a.protocol)?;
                if let Some(id) = s.selected {
                    match s.store.message(id) {
                        Ok(m) => read_info(ui, s, &m)?,
                        Err(_) => clear_reader(ui, s),
                    }
                }
                refresh(ui, s)?;
            }
            Err(e) => {
                s.sync_errors.push(format!(
                    "{}: {e}",
                    s.account(&id).map(|a| a.email).unwrap_or(id)
                ));
            }
        },
        Event::SyncDone => {
            ui.set_busy(false);
            if s.sync_errors.is_empty() {
                ui.set_status(tr(ui.get_es(), "Correo actualizado", "Mail up to date"));
            } else {
                ui.set_status(s.sync_errors.join(" | ").into());
            }
            refresh(ui, s)?;
        }
        Event::Account(r) => {
            ui.set_busy(false);
            let a = r?;
            s.store.save_account(&a)?;
            s.accounts = s.store.accounts()?;
            s.expanded.insert(a.id.clone());
            s.route = Route {
                account: a.id.clone(),
                folder: "INBOX".into(),
            };
            ui.set_account_form(false);
            s.edit_account = None;
            clear_reader(ui, s);
            refresh(ui, s)?;
            start_sync(ui, s, p, false, false)?;
        }
        Event::Body { i, result, network } => {
            if network {
                ui.set_busy(false);
            }
            match result {
                Ok((raw, parsed, seen)) => {
                    if let Some(raw) = raw {
                        s.store.set_raw(i, &raw)?;
                    }
                    if seen {
                        let m = s.store.message(i)?;
                        s.store.flags(i, false, m.starred)?;
                    }
                    if s.selected == Some(i) {
                        read_info(ui, s, &s.store.message(i)?)?;
                        display_body(ui, s, parsed);
                    }
                    refresh(ui, s)?;
                    if network {
                        ui.set_status(tr(ui.get_es(), "Mensaje descargado", "Message downloaded"));
                    }
                }
                Err(e) => {
                    if s.selected == Some(i) {
                        ui.set_read_body(ss(&e));
                    }
                    return Err(e);
                }
            }
        }
        Event::Flag {
            i,
            read,
            star,
            result,
        } => {
            ui.set_busy(false);
            result?;
            s.store.flags(i, read, star)?;
            if s.selected == Some(i) {
                read_info(ui, s, &s.store.message(i)?)?;
            }
            refresh(ui, s)?;
            ui.set_status(tr(ui.get_es(), "Mensaje actualizado", "Message updated"));
        }
        Event::Move { i, result } => {
            ui.set_busy(false);
            result?;
            s.store.remove(i)?;
            if s.selected == Some(i) {
                clear_reader(ui, s);
            }
            refresh(ui, s)?;
            ui.set_status(tr(
                ui.get_es(),
                "Mensaje movido. Actualiza el destino para verlo.",
                "Message moved. Refresh the destination to see it.",
            ));
        }
        Event::Sent {
            account,
            draft,
            result,
        } => {
            ui.set_busy(false);
            ui.set_compose_sending(false);
            match result {
                Ok(raw) => {
                    // A successful SMTP submission must never be automatically repeated, even if the cache fails.
                    ui.set_composer(false);
                    s.draft = None;
                    let saved = s.store.sent(&account, &raw, &draft);
                    let removed = s.store.remove_draft(&draft.id);
                    refresh(ui, s)?;
                    if saved.is_err() || removed.is_err() {
                        return Err("Correo enviado; no se pudo actualizar la copia local. No vuelvas a enviarlo.".into());
                    }
                    ui.set_status(tr(ui.get_es(), "Correo enviado", "Message sent"));
                }
                Err(e) => return Err(e),
            }
        }
        Event::Removed { account, result } => {
            ui.set_busy(false);
            result?;
            s.store.delete_account(&account)?;
            s.accounts = s.store.accounts()?;
            s.expanded.remove(&account);
            s.route = Route {
                account: "".into(),
                folder: ":unified".into(),
            };
            s.pages.retain(|(a, _), _| a != &account);
            ui.set_account_form(false);
            clear_reader(ui, s);
            refresh(ui, s)?;
            ui.set_status(tr(
                ui.get_es(),
                "Cuenta retirada de DadoMail",
                "Account removed from DadoMail",
            ));
        }
    }
    Ok(())
}
fn dispatch(
    ui: &AppWindow,
    s: &mut State,
    p: &Poster,
    cmd: &str,
    arg: &str,
    confirmed: bool,
) -> Res<()> {
    if cmd == "event" {
        let events = if let Ok(mut q) = p.inbox.lock() {
            q.drain(..).collect::<Vec<_>>()
        } else {
            vec![]
        };
        for e in events {
            if let Err(e) = event(ui, s, p, e) {
                ui.set_status(e.into());
            }
        }
        return Ok(());
    }
    if cmd == "cancel-confirm" {
        s.pending = None;
        ui.set_confirming(false);
        return Ok(());
    }
    if cmd == "confirm" {
        ui.set_confirming(false);
        if let Some((c, a)) = s.pending.take() {
            return dispatch(ui, s, p, &c, &a, true);
        }
        return Ok(());
    }
    if cmd == "tick" {
        if !ui.get_compose_sending() && ui.get_composer() {
            let _ = save_draft(ui, s, false);
        }
        if !ui.get_busy()
            && !ui.get_composer()
            && !ui.get_account_form()
            && !ui.get_suite_welcome()
            && !ui.get_suite_open()
            && !ui.get_confirming()
            && s.prefs.sync_minutes > 0
            && s.last_sync.elapsed() >= Duration::from_secs(s.prefs.sync_minutes * 60)
        {
            start_sync(ui, s, p, true, false)?;
        }
        return Ok(());
    }
    match cmd {
        "theme" | "language" | "settings" => {
            if cmd == "theme" {
                s.prefs.dark = !ui.get_dark();
                ui.set_dark(s.prefs.dark);
            } else if cmd == "language" {
                s.prefs.es = !ui.get_es();
                ui.set_es(s.prefs.es);
            } else {
                s.prefs.signature = ui.get_signature().to_string();
                s.prefs.sync_minutes = ui.get_sync_interval().parse::<u64>().unwrap_or(5).min(60);
            }
            s.store.save_preferences(&s.prefs)?;
            refresh(ui, s)?;
        }
        "search" => {
            s.limit = 240;
            refresh_list(ui, s)?;
        }
        "navigate" | "unread-inbox" => {
            let mut route: Route = if cmd=="unread-inbox" {
                Route { account:String::new(), folder:":unified".into() }
            } else { serde_json::from_str(arg).map_err(err)? };
            if !route.account.is_empty() {
                s.account(&route.account)?;
            }
            if route.folder == ":account" {
                if !s.expanded.remove(&route.account) {
                    s.expanded.insert(route.account.clone());
                }
                route.folder = "INBOX".into();
            }
            if route.account.is_empty()
                && !matches!(
                    route.folder.as_str(),
                    ":unified" | ":starred" | LOCAL_DRAFTS | LOCAL_SENT | LOCAL_TRASH
                )
            {
                return Ok(());
            }
            s.route = route;
            s.limit = 240;
            ui.set_search("".into());
            ui.set_unread_only(cmd=="unread-inbox");
            clear_reader(ui, s);
            refresh(ui, s)?;
            let remote = !s.route.account.is_empty() && !s.route.folder.starts_with(':');
            if remote
                && !s
                    .pages
                    .contains_key(&(s.route.account.clone(), s.route.folder.clone()))
                && !ui.get_busy()
            {
                start_sync(ui, s, p, false, false)?;
            }
        }
        "sync" => start_sync(ui, s, p, false, false)?,
        "more" => {
            s.limit = s.limit.saturating_add(PAGE).min(2000);
            refresh_list(ui, s)?;
            start_sync(ui, s, p, false, true)?;
        }
        "add-account" => {
            if !ui.get_busy() {
                edit_account(ui, s, None);
            }
        }
        "edit-account" => {
            if !ui.get_busy() {
                let a = s.account(&s.route.account)?;
                edit_account(ui, s, Some(a));
            }
        }
        "preset" => {
            if !ui.get_editing_account() {
                form_preset(
                    ui,
                    &Account::preset(
                        provider_key(ui.get_p_provider().as_str()),
                        if ui.get_p_protocol() == "POP3" {
                            "pop3"
                        } else {
                            "imap"
                        },
                    ),
                );
            }
        }
        "cancel-account" => {
            if !ui.get_busy() {
                ui.set_account_form(false);
                ui.set_p_password("".into());
                ui.set_p_client_secret("".into());
            }
        }
        "save-account" => save_account(ui, s, p)?,
        "delete-account" => {
            if ui.get_busy() {
                return Ok(());
            }
            let id = s.edit_account.clone().ok_or("Selecciona una cuenta.")?;
            if !confirmed {
                confirm(ui,s,cmd,arg,"Quitar cuenta","Se borrarán la caché, borradores y credenciales locales de esta cuenta. No se eliminará ningún correo del servidor.");
            } else {
                ui.set_busy(true);
                let p = p.clone();
                worker(move || {
                    let result = remove_credential(&id);
                    p.send(Event::Removed {
                        account: id,
                        result,
                    });
                });
            }
        }
        "open-message" => {
            if let Some(id) = arg.strip_prefix("d:") {
                if ui.get_composer() {
                    return Ok(());
                }
                let d = s
                    .store
                    .drafts("")?
                    .into_iter()
                    .find(|d| d.id == id)
                    .ok_or("Borrador no encontrado.")?;
                show_draft(ui, s, d)?;
            } else {
                open_message(ui, s, p, arg.parse().map_err(err)?)?;
            }
        }
        "read-flag" => change_flag(ui, s, p, "read", ui.get_message_unread())?,
        "star" => change_flag(ui, s, p, "star", !ui.get_message_starred())?,
        "move" | "archive" | "trash" => {
            if ui.get_busy() {
                return Ok(());
            }
            let m = s
                .store
                .message(s.selected.ok_or("Selecciona un mensaje.")?)?;
            let a = s.account(&m.account)?;
            let dest = match cmd {
                "move" => s
                    .destinations
                    .get(arg.parse::<usize>().map_err(err)?)
                    .map(|f| f.name.clone())
                    .ok_or("Selecciona una carpeta.")?,
                "archive" => s
                    .destinations
                    .iter()
                    .find(|f| f.kind == "archive")
                    .map(|f| f.name.clone())
                    .ok_or("No hay una carpeta de archivo disponible.")?,
                _ => {
                    if a.protocol == "pop3" || m.validity == "local" {
                        LOCAL_TRASH.into()
                    } else {
                        s.destinations
                            .iter()
                            .find(|f| f.kind == "trash")
                            .map(|f| f.name.clone())
                            .ok_or("No hay una papelera disponible.")?
                    }
                }
            };
            if cmd == "trash" && !confirmed {
                confirm(
                    ui,
                    s,
                    cmd,
                    arg,
                    "Mover a papelera",
                    if dest == LOCAL_TRASH {
                        "Se moverá únicamente la copia local. No se eliminará del servidor."
                    } else {
                        "Se moverá este mensaje a la papelera del servidor. ¿Continuar?"
                    },
                );
            } else {
                move_mail(ui, s, p, &dest)?;
            }
        }
        "compose" | "reply" | "forward" => compose(ui, s, cmd)?,
        "attach" => {
            if !ui.get_compose_sending() {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    let d = s.draft.as_mut().ok_or("No hay borrador.")?;
                    for f in files {
                        if d.attachments.len() < 20 && !d.attachments.contains(&f) {
                            d.attachments.push(f);
                        }
                    }
                    compose_files(ui, d);
                }
            }
        }
        "remove-file" => {
            if !ui.get_compose_sending() {
                let d = s.draft.as_mut().ok_or("No hay borrador.")?;
                let i = arg.parse::<usize>().map_err(err)?;
                if i < d.attachments.len() {
                    d.attachments.remove(i);
                }
                compose_files(ui, d);
            }
        }
        "save-draft" => {
            if !ui.get_compose_sending() {
                save_draft(ui, s, true)?;
            }
        }
        "discard-draft" => {
            if !ui.get_compose_sending() {
                if !confirmed {
                    confirm(
                        ui,
                        s,
                        cmd,
                        arg,
                        "Descartar borrador",
                        "El borrador local se eliminará.",
                    );
                } else {
                    if let Some(d) = s.draft.take() {
                        s.store.remove_draft(&d.id)?;
                    }
                    ui.set_composer(false);
                    refresh(ui, s)?;
                }
            }
        }
        "send" => {
            if ui.get_busy() {
                return Ok(());
            }
            let d = draft_from_ui(ui, s)?;
            let a = s.account(&d.account)?;
            if !confirmed {
                let n = mime::addresses(&d.to)?.len()
                    + mime::addresses(&d.cc)?.len()
                    + mime::addresses(&d.bcc)?.len();
                if n == 0 || n > 100 {
                    return Err("Introduce entre 1 y 100 destinatarios.".into());
                }
                confirm(
                    ui,
                    s,
                    cmd,
                    arg,
                    if ui.get_es() {
                        "Enviar correo"
                    } else {
                        "Send message"
                    },
                    &format!(
                        "{}: {} · {} {}",
                        a.email,
                        d.subject,
                        n,
                        if ui.get_es() {
                            "destinatarios"
                        } else {
                            "recipients"
                        }
                    ),
                );
            } else {
                s.store.draft(&d)?;
                ui.set_busy(true);
                ui.set_compose_sending(true);
                let p = p.clone();
                worker(move || {
                    let result = protocol::send(&a, &d);
                    p.send(Event::Sent {
                        account: a,
                        draft: d,
                        result,
                    });
                });
            }
        }
        "save-eml" => {
            let id = s.selected.ok_or("Selecciona un mensaje.")?;
            let raw = s
                .store
                .raw(id)?
                .ok_or("Descarga el mensaje antes de guardarlo.")?;
            let m = s.store.message(id)?;
            let name = format!(
                "{}.eml",
                mime::safe_name(if m.subject.is_empty() {
                    "message"
                } else {
                    &m.subject
                })
            );
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(name)
                .add_filter("Email", &["eml"])
                .save_file()
            {
                let mut file =
                    tempfile::NamedTempFile::new_in(path.parent().ok_or("Ruta inválida.")?)
                        .map_err(err)?;
                file.write_all(&raw).map_err(err)?;
                file.persist(path).map_err(err)?;
                ui.set_status(tr(ui.get_es(), "Correo guardado", "Message saved"));
            }
        }
        "save-attachment" => {
            let id = s.selected.ok_or("Selecciona un mensaje.")?;
            let i = arg.parse::<usize>().map_err(err)?;
            let a = s
                .parsed
                .as_ref()
                .and_then(|p| p.attachments.get(i))
                .ok_or("Adjunto no encontrado.")?;
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name(&a.filename)
                .save_file()
            {
                let raw = s.store.raw(id)?.ok_or("El mensaje no está en la caché.")?;
                let bytes = mime::attachment(&raw, i)?;
                let parent = path.parent().ok_or("Ruta inválida.")?;
                let mut file = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
                file.write_all(&bytes).map_err(err)?;
                file.persist(path).map_err(err)?;
                ui.set_status(tr(ui.get_es(), "Adjunto guardado", "Attachment saved"));
            }
        }
        _ => {}
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    let ui = AppWindow::new()?;
    editor::attach(&ui);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    let root = dirs::data_dir()
        .ok_or("No data directory")?
        .join("com.dadomail.desktop");
    std::fs::create_dir_all(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(root.join("native.lock"))?;
    lock.try_lock_exclusive()
        .map_err(|_| "DadoMail already running")?;
    let store = Store::open(&root.join("mail.sqlite"))?;
    let accounts = store.accounts()?;
    let prefs = store.preferences();
    ui.set_dark(prefs.dark);
    ui.set_es(prefs.es);
    ui.set_signature(prefs.signature.as_str().into());
    ui.set_sync_interval(prefs.sync_minutes.to_string().into());
    let expanded = accounts.iter().map(|a| a.id.clone()).collect();
    let state = Rc::new(RefCell::new(State {
        store,
        accounts,
        prefs,
        route: Route {
            account: "".into(),
            folder: ":unified".into(),
        },
        expanded,
        selected: None,
        parsed: None,
        pages: HashMap::new(),
        limit: 240,
        draft: None,
        edit_account: None,
        pending: None,
        destinations: vec![],
        sync_errors: vec![],
        last_sync: Instant::now() - Duration::from_secs(3600),
    }));
    refresh(&ui, &state.borrow())?;
    ui.set_status(tr(ui.get_es(), "Listo", "Ready"));
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );
    let app_id = option_env!("DADO_FEEDBACK_APP_ID")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    suite_native::attach(&ui, rt.clone(), root, "DadoMail", app_id);
    let poster = Poster {
        ui: ui.as_weak(),
        inbox: Arc::new(Mutex::new(VecDeque::new())),
    };
    let s = state.clone();
    let p = poster.clone();
    let weak = ui.as_weak();
    ui.on_command(move |cmd, arg| {
        if let Some(ui) = weak.upgrade() {
            if let Err(e) = dispatch(
                &ui,
                &mut s.borrow_mut(),
                &p,
                cmd.as_str(),
                arg.as_str(),
                false,
            ) {
                ui.set_status(e.into());
            }
        }
    });
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(15),
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_command("tick".into(), "".into());
            }
        },
    );
    let weak = ui.as_weak();
    let s = state.clone();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_busy() {
                ui.set_status(tr(
                    ui.get_es(),
                    "Espera a que termine la operación en curso.",
                    "Wait for the current operation.",
                ));
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            if ui.get_composer() {
                if let Err(e) = save_draft(&ui, &mut s.borrow_mut(), true) {
                    ui.set_status(e.into());
                    return slint::CloseRequestResponse::KeepWindowShown;
                }
            }
        }
        slint::CloseRequestResponse::HideWindow
    });
    ui.run()?;
    drop(timer);
    drop(lock);
    drop(rt);
    Ok(())
}
#[cfg(test)]
mod ui_preview;
