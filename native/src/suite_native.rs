//! Shared native Dado suite: welcome, update catalogue and support.
use crate::{feedback, AppWindow};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use slint::{ComponentHandle, SharedString};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
const ENDPOINT: &str = "https://dadoapi.in.com.es//api/records/v1/application_releases?limit=20";
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    welcome: bool,
    auto: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            welcome: true,
            auto: true,
        }
    }
}
fn tr(es: bool, a: &str, b: &str) -> SharedString {
    if es {
        a.into()
    } else {
        b.into()
    }
}
#[cfg(target_os = "windows")]
fn packaged() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentPackageFullName(length: *mut u32, name: *mut u16) -> i32;
    }
    let mut n = 0;
    unsafe { GetCurrentPackageFullName(&mut n, std::ptr::null_mut()) == 122 }
}
#[cfg(not(target_os = "windows"))]
fn packaged() -> bool {
    false
}
#[derive(Debug, PartialEq)]
struct Release {
    version: Version,
    url: String,
    notes: String,
}
fn keys(platform: &str, arch: &str) -> &'static [&'static str] {
    match (platform, arch) {
        ("windows", "x86_64") => &["windows_x64_zip_url", "windows_x64_msi_url"],
        ("macos", "aarch64") => &["macos_arm64_dmg_url"],
        ("macos", "x86_64") => &["macos_x64_dmg_url"],
        ("linux", "x86_64") => &[
            "linux_x64_deb_url",
            "linux_x64_appimage_url",
            "linux_x64_tar_gz_url",
        ],
        ("linux", "aarch64") => &[
            "linux_arm64_deb_url",
            "linux_arm64_appimage_url",
            "linux_arm64_tar_gz_url",
        ],
        _ => &[],
    }
}
fn trusted(url: &str, app: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    if u.scheme() != "https"
        || u.host_str() != Some("github.com")
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return false;
    }
    let Some(parts) = u.path_segments().map(|p| p.collect::<Vec<_>>()) else {
        return false;
    };
    parts.len() == 6
        && parts[0] == "LuisSantiago"
        && parts[1] == app
        && parts[2] == "releases"
        && parts[3] == "download"
        && !parts[4].is_empty()
        && parts[5].starts_with(app)
        && parts[5].contains("_native_")
        && !u.path().to_ascii_lowercase().contains("%2f")
        && !u.path().to_ascii_lowercase().contains("%5c")
}
fn latest(records: &[Value], app: &str, id: u64, platform: &str, arch: &str) -> Option<Release> {
    records
        .iter()
        .filter_map(|r| {
            if id != 0
                && !(r["application_id"].as_u64() == Some(id)
                    || r["application_id"].as_str() == Some(id.to_string().as_str()))
                || r["status"] != "published"
            {
                return None;
            }
            let version = Version::parse(r["version"].as_str()?.trim_start_matches('v')).ok()?;
            let url = keys(platform, arch)
                .iter()
                .filter_map(|k| r[*k].as_str())
                .find(|u| {
                    trusted(u, app)
                        && match platform {
                            "windows" => u.ends_with(".zip") || u.ends_with(".msi"),
                            "macos" => u.ends_with(".dmg"),
                            "linux" => {
                                u.ends_with(".deb")
                                    || u.ends_with(".AppImage")
                                    || u.ends_with(".tar.gz")
                            }
                            _ => false,
                        }
                })?;
            Some(Release {
                version,
                url: url.into(),
                notes: r["release_notes"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(1200)
                    .collect(),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}
async fn catalogue() -> Result<Vec<Value>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    let mut records = vec![];
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let remaining = Duration::from_secs(5)
            .checked_sub(start.elapsed())
            .ok_or("timeout")?;
        let mut request = client.get(ENDPOINT).timeout(remaining);
        if let Some(c) = &cursor {
            request = request.query(&[("cursor", c)]);
        }
        let response = request
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        if response.content_length().is_some_and(|n| n > 4_000_000) {
            return Err("catalogue too large".into());
        }
        let raw = response.bytes().await.map_err(|e| e.to_string())?;
        if raw.len() > 4_000_000 {
            return Err("catalogue too large".into());
        }
        let body: Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
        let page = body["records"].as_array().ok_or("invalid catalogue")?;
        records.extend(page.iter().cloned());
        if page.is_empty() || page.len() < 20 {
            return Ok(records);
        }
        let next = body["cursor"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if next.is_none() {
            return Ok(records);
        }
        if next == cursor {
            return Err("repeated cursor".into());
        }
        cursor = next;
    }
    Err("incomplete catalogue".into())
}
fn check(ui: &AppWindow, rt: &Arc<tokio::runtime::Runtime>, app: &'static str, id: u64) {
    if ui.get_suite_checking() {
        return;
    }
    let es = ui.get_es();
    ui.set_suite_url("".into());
    ui.set_suite_notes("".into());
    if packaged() {
        ui.set_suite_update(tr(
            es,
            "Actualizaciones gestionadas por Microsoft Store.",
            "Updates managed by Microsoft Store.",
        ));
        return;
    }
    ui.set_suite_checking(true);
    let weak = ui.as_weak();
    rt.spawn(async move {
        let result = catalogue().await.map(|records| {
            latest(
                &records,
                app,
                id,
                std::env::consts::OS,
                std::env::consts::ARCH,
            )
        });
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_suite_checking(false);
            match result {
                Ok(Some(r)) if r.version > Version::parse(env!("CARGO_PKG_VERSION")).unwrap() => {
                    ui.set_suite_update(
                        format!(
                            "{} {}",
                            tr(
                                ui.get_es(),
                                "Nueva versión disponible:",
                                "New version available:"
                            ),
                            r.version
                        )
                        .into(),
                    );
                    ui.set_suite_url(r.url.into());
                    ui.set_suite_notes(r.notes.into());
                }
                Ok(Some(_)) => ui.set_suite_update(tr(
                    ui.get_es(),
                    "Tienes la versión nativa más reciente.",
                    "You have the latest native version.",
                )),
                Ok(None) => ui.set_suite_update(tr(
                    ui.get_es(),
                    "No hay paquetes nativos compatibles en el catálogo.",
                    "No compatible native packages in the catalogue.",
                )),
                Err(_) => ui.set_suite_update(tr(
                    ui.get_es(),
                    "No se pudo consultar el catálogo. Puedes reintentar.",
                    "Could not check the catalogue. You can retry.",
                )),
            }
        });
    });
}
pub fn attach(
    ui: &AppWindow,
    rt: Arc<tokio::runtime::Runtime>,
    root: PathBuf,
    app: &'static str,
    id: u64,
) {
    let path = root.join("native-suite.json");
    let prefs: Preferences = std::fs::read(&path)
        .ok()
        .and_then(|v| serde_json::from_slice(&v).ok())
        .unwrap_or_default();
    ui.set_suite_show_welcome(prefs.welcome);
    ui.set_suite_auto(prefs.auto);
    ui.set_suite_welcome(prefs.welcome);
    ui.set_suite_update(tr(
        ui.get_es(),
        "Aún no se ha consultado el catálogo.",
        "Catalogue not checked yet.",
    ));
    let weak = ui.as_weak();
    let runtime = rt.clone();
    ui.on_suite_command(move |cmd| {
        let Some(ui) = weak.upgrade() else { return };
        match cmd.as_str() {
            "close" => {
                ui.set_suite_welcome(false);
                ui.set_suite_open(false);
            }
            "open" => {
                ui.set_suite_open(true);
            }
            "preferences" => {
                let p = Preferences {
                    welcome: ui.get_suite_show_welcome(),
                    auto: ui.get_suite_auto(),
                };
                let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                    std::fs::create_dir_all(&root)?;
                    let mut f = tempfile::NamedTempFile::new_in(&root)?;
                    use std::io::Write;
                    f.write_all(&serde_json::to_vec(&p)?)?;
                    f.persist(&path)?;
                    Ok(())
                })();
                if result.is_err() {
                    ui.set_suite_update(tr(
                        ui.get_es(),
                        "No se pudieron guardar las preferencias.",
                        "Could not save preferences.",
                    ));
                }
            }
            "check" => check(&ui, &runtime, app, id),
            "download" => {
                let u = ui.get_suite_url();
                if trusted(u.as_str(), app) {
                    if open::that(u.as_str()).is_err() {
                        ui.set_suite_update(tr(
                            ui.get_es(),
                            "No se pudo abrir la descarga.",
                            "Could not open download.",
                        ));
                    }
                }
            }
            "coffee" => {
                let _ = open::that("https://github.com/sponsors/LuisSantiago");
            }
            "website" => {
                let _ = open::that("https://www.dadoestudio.com/");
            }
            "releases" => {
                let _ = open::that(format!("https://github.com/LuisSantiago/{app}/releases"));
            }
            "feedback" if !ui.get_suite_sending() => {
                let (kind, title, message, email, lang) = (
                    ui.get_suite_kind().to_string(),
                    ui.get_suite_title().to_string(),
                    ui.get_suite_message().to_string(),
                    ui.get_suite_email().to_string(),
                    if ui.get_es() { "es" } else { "en" }.to_owned(),
                );
                let weak = ui.as_weak();
                ui.set_suite_sending(true);
                ui.set_suite_feedback_status("".into());
                runtime.spawn(async move {
                    let result = feedback::submit_feedback(kind, title, message, email, lang).await;
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        ui.set_suite_sending(false);
                        match result {
                            Ok(()) => {
                                ui.set_suite_feedback_status(tr(
                                    ui.get_es(),
                                    "Mensaje enviado. ¡Gracias!",
                                    "Message sent. Thank you!",
                                ));
                                ui.set_suite_title("".into());
                                ui.set_suite_message("".into());
                            }
                            Err(e) => ui.set_suite_feedback_status(
                                format!("{}: {e}", tr(ui.get_es(), "No enviado", "Not sent"))
                                    .into(),
                            ),
                        }
                    });
                });
            }
            _ => {}
        }
    });
    if prefs.auto {
        check(ui, &rt, app, id);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn filters_legacy_foreign_incompatible_and_draft() {
        let url="https://github.com/LuisSantiago/DadoPass/releases/download/v1.0.0/DadoPass_1.0.0_native_x64_portable.zip";
        let rows = vec![
            json!({"application_id":3,"status":"published","version":"1.0.0","windows_x64_zip_url":url}),
            json!({"application_id":2,"status":"published","version":"99.0.0","windows_x64_zip_url":url}),
            json!({"application_id":3,"status":"draft","version":"99.0.0","windows_x64_zip_url":url}),
            json!({"application_id":3,"status":"published","version":"9.0.0","windows_x64_zip_url":"https://github.com/LuisSantiago/DadoPass/releases/download/v9/DadoPass_9.zip"}),
        ];
        assert_eq!(
            latest(&rows, "DadoPass", 3, "windows", "x86_64")
                .unwrap()
                .version,
            Version::new(1, 0, 0)
        );
        assert!(latest(&rows, "DadoPass", 3, "linux", "x86_64").is_none());
        assert!(!trusted("https://github.com.evil.test/LuisSantiago/DadoPass/releases/download/v1/DadoPass_native_x64.zip","DadoPass"));
    }
}
