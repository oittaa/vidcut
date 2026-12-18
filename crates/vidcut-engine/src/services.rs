use vidcut_base::{Error, Result};
use vidcut_commands::{ServiceKeyAnswer, ServiceStatusInfo, ServicesInfo};
use vidcut_project::speech::{SpeechModel, SpeechService};

const KEYCHAIN: &str = "vidcut";

fn variable(service: SpeechService) -> &'static str {
    match service {
        SpeechService::Xai => "XAI_API_KEY",
        SpeechService::Google => "GEMINI_API_KEY",
    }
}

fn account(service: SpeechService) -> &'static str {
    match service {
        SpeechService::Xai => "xai",
        SpeechService::Google => "google",
    }
}

fn entry(service: SpeechService) -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN, account(service))
        .map_err(|e| Error::internal(format!("the keychain: {e}")))
}

fn kept_secret(raw: &str) -> Option<&str> {
    let key = raw.trim();
    if key.is_empty() { None } else { Some(key) }
}

fn from_environment(service: SpeechService) -> Option<String> {
    std::env::var(variable(service))
        .ok()
        .and_then(|raw| kept_secret(&raw).map(str::to_string))
}

fn from_keychain(service: SpeechService) -> Option<String> {
    entry(service).ok()?.get_password().ok()
}

pub(crate) fn key(model: SpeechModel) -> Result<Option<String>> {
    let Some(service) = model.service() else {
        return Ok(None);
    };
    Ok(from_environment(service).or_else(|| from_keychain(service)))
}

pub(crate) fn source(service: SpeechService) -> Option<&'static str> {
    if from_environment(service).is_some() {
        Some("environment")
    } else if from_keychain(service).is_some() {
        Some("keychain")
    } else {
        None
    }
}

pub(crate) fn describe() -> ServicesInfo {
    let one = |service: SpeechService| ServiceStatusInfo {
        key: source(service).map(str::to_string),
        variable: variable(service).to_string(),
        keychain: keyring::Entry::store_status().is_ok(),
    };
    ServicesInfo {
        xai: one(SpeechService::Xai),
        google: one(SpeechService::Google),
    }
}

pub(crate) fn set_key(
    service: SpeechService,
    key: Option<&str>,
    dry_run: bool,
) -> Result<ServiceKeyAnswer> {
    let key = key.map(str::trim).unwrap_or_default();
    if key.is_empty() {
        return Err(Error::usage(
            "give the key (the CLI reads it from standard input)",
        ));
    }
    if !dry_run {
        entry(service)?.set_password(key).map_err(|e| {
            Error::invalid(format!(
                "the keychain didn't keep the key ({e}): set {} instead",
                variable(service)
            ))
        })?;
    }
    Ok(ServiceKeyAnswer {
        service,
        key: Some("keychain".to_string()),
    })
}

pub(crate) fn remove_key(service: SpeechService, dry_run: bool) -> Result<ServiceKeyAnswer> {
    if !dry_run {
        match entry(service)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(Error::invalid(format!("the keychain: {e}"))),
        }
    }
    Ok(ServiceKeyAnswer { service, key: None })
}

#[cfg(test)]
mod tests {
    use super::kept_secret;

    #[test]
    fn an_environment_key_loses_its_surrounding_space() {
        assert_eq!(kept_secret("  sk-test \n"), Some("sk-test"));
    }
}
