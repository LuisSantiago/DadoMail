use serde_json::{json, Value};

const DEFAULT_APP_ID: u32 = 0; // DadoMail identity must be configured; never send as another Dado app.
fn app_id() -> u32 {
    option_env!("DADO_FEEDBACK_APP_ID")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_APP_ID)
}

fn payload(
    id: u32,
    kind: &str,
    title: &str,
    description: &str,
    email: &str,
    language: &str,
) -> Result<Value, String> {
    let (title, description, email) = (title.trim(), description.trim(), email.trim());
    if title.is_empty()
        || title.chars().count() > 180
        || description.is_empty()
        || description.chars().count() > 6000
        || email.chars().count() > 254
    {
        return Err("Invalid feedback fields".into());
    }
    if !email.is_empty() {
        let valid = email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !email.contains(char::is_whitespace)
        });
        if !valid {
            return Err("Invalid email".into());
        }
    }
    let version = env!("CARGO_PKG_VERSION");
    let platform = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
    let lang = language.chars().take(16).collect::<String>();
    let email_value = if email.is_empty() {
        Value::Null
    } else {
        json!(email)
    };
    // These are three distinct TrailBase record schemas. Never send unknown columns.
    match kind {
        "bugs" => Ok(
            json!({"app_id":id,"title":title,"description":format!("{description}\n\nLanguage: {lang}"),"app_version":version,"platform":platform,"email":email_value}),
        ),
        "feature_requests" => Ok(
            json!({"app_id":id,"title":title,"description":format!("{description}\n\nVersion: {version}\nPlatform: {platform}\nLanguage: {lang}"),"email":email_value}),
        ),
        "contacts" if !email.is_empty() => Ok(
            json!({"app_id":id,"subject":title,"message":format!("{description}\n\nVersion: {version}\nPlatform: {platform}\nLanguage: {lang}"),"email":email}),
        ),
        "contacts" => Err("Email required for contact".into()),
        _ => Err("Unsupported feedback category".into()),
    }
}

pub async fn submit_feedback(
    kind: String,
    title: String,
    description: String,
    email: String,
    language: String,
) -> Result<(), String> {
    let id = app_id();
    if id == 0 {
        return Err("DadoMail aún no tiene identificador de soporte. No se ha enviado el mensaje; utiliza el repositorio de GitHub.".into());
    }
    let data = payload(id, &kind, &title, &description, &email, &language)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Cannot initialize feedback transport")?;
    let response = client
        .post(format!("https://dadoapi.in.com.es/api/records/v1/{kind}"))
        .json(&data)
        .send()
        .await
        .map_err(|_| "NETWORK")?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn keys(value: &Value) -> Vec<&str> {
        let mut keys = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys
    }
    #[test]
    fn distinct_trailbase_schemas() {
        let bug = payload(DEFAULT_APP_ID, "bugs", " title ", "message", "", "en").unwrap();
        assert_eq!(
            keys(&bug),
            vec![
                "app_id",
                "app_version",
                "description",
                "email",
                "platform",
                "title"
            ]
        );
        assert_eq!(bug["app_id"], DEFAULT_APP_ID);
        assert!(bug["email"].is_null());
        let feature = payload(
            DEFAULT_APP_ID,
            "feature_requests",
            "title",
            "message",
            "person@example.com",
            "en",
        )
        .unwrap();
        assert_eq!(
            keys(&feature),
            vec!["app_id", "description", "email", "title"]
        );
        assert_eq!(feature["email"], "person@example.com");
        let contact = payload(
            DEFAULT_APP_ID,
            "contacts",
            "subject",
            "message",
            "person@example.com",
            "es",
        )
        .unwrap();
        assert_eq!(
            keys(&contact),
            vec!["app_id", "email", "message", "subject"]
        );
        assert_eq!(contact["subject"], "subject");
    }
    #[test]
    fn rejects_invalid_fields() {
        for (kind, title, message, email) in [
            ("contacts", "t", "m", ""),
            ("bugs", " ", "m", ""),
            ("bugs", "t", "m", "bad"),
            ("unknown", "t", "m", ""),
        ] {
            assert!(payload(DEFAULT_APP_ID, kind, title, message, email, "en").is_err());
        }
    }
}
