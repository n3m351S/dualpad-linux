use directories::ProjectDirs;
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    PtBr,
    En,
    Es,
}

impl Locale {
    pub const ALL: [Self; 3] = [Self::PtBr, Self::En, Self::Es];

    pub fn code(self) -> &'static str {
        match self {
            Self::PtBr => "pt-BR",
            Self::En => "en",
            Self::Es => "es",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PtBr => "Português (Brasil)",
            Self::En => "English",
            Self::Es => "Español",
        }
    }

    pub fn parse(value: &str) -> Self {
        let language = value.split(['.', '@', '_', '-']).next().unwrap_or(value);
        match language.to_ascii_lowercase().as_str() {
            "en" => Self::En,
            "es" => Self::Es,
            "pt" => Self::PtBr,
            _ => Self::PtBr,
        }
    }

    pub fn detect_from(locales: &[(&str, Option<String>)]) -> Self {
        locales
            .iter()
            .find_map(|(name, value)| {
                value
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .map(|v| (*name, Self::parse(v)))
            })
            .map_or(Self::PtBr, |(_, locale)| locale)
    }

    pub fn detect_system() -> Self {
        Self::detect_from(&[
            ("LC_ALL", std::env::var("LC_ALL").ok()),
            ("LC_MESSAGES", std::env::var("LC_MESSAGES").ok()),
            ("LANG", std::env::var("LANG").ok()),
        ])
    }
}

#[derive(Deserialize)]
struct SavedPreference {
    language: String,
}

pub fn preference_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "CraftAnything", "DualPad")
        .map(|dirs| dirs.config_dir().join("language.json"))
}

pub fn load_locale(path: &Path, system_locale: Locale) -> Locale {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<SavedPreference>(&text).ok())
        .map(|saved| Locale::parse(&saved.language))
        .unwrap_or(system_locale)
}

pub fn save_locale(path: &Path, locale: Locale) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Caminho de preferência inválido.".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Não foi possível criar as preferências: {error}"))?;
    let data = serde_json::json!({"language": locale.code()});
    let encoded = serde_json::to_vec_pretty(&data)
        .map_err(|error| format!("Não foi possível salvar o idioma: {error}"))?;
    fs::write(path, encoded).map_err(|error| format!("Não foi possível salvar o idioma: {error}"))
}

fn pt_br() -> &'static HashMap<String, String> {
    static RESOURCES: OnceLock<HashMap<String, String>> = OnceLock::new();
    RESOURCES.get_or_init(|| {
        serde_json::from_str(include_str!("../locales/pt-BR.json"))
            .expect("built-in pt-BR translations must be valid")
    })
}

fn en() -> &'static HashMap<String, String> {
    static RESOURCES: OnceLock<HashMap<String, String>> = OnceLock::new();
    RESOURCES.get_or_init(|| {
        serde_json::from_str(include_str!("../locales/en.json"))
            .expect("built-in English translations must be valid")
    })
}

fn es() -> &'static HashMap<String, String> {
    static RESOURCES: OnceLock<HashMap<String, String>> = OnceLock::new();
    RESOURCES.get_or_init(|| {
        serde_json::from_str(include_str!("../locales/es.json"))
            .expect("built-in Spanish translations must be valid")
    })
}

pub fn text(locale: Locale, key: &str) -> String {
    let translated = match locale {
        Locale::PtBr => pt_br().get(key),
        Locale::En => en().get(key),
        Locale::Es => es().get(key),
    };
    translated
        .or_else(|| pt_br().get(key))
        .map_or_else(|| key.to_owned(), Clone::clone)
}

pub fn interpolate(locale: Locale, key: &str, values: &[(&str, String)]) -> String {
    let mut result = text(locale, key);
    for (name, value) in values {
        result = result.replace(&format!("{{{name}}}"), value);
    }
    result
}

pub fn dynamic_text(locale: Locale, source: &str) -> String {
    if let Some((key, _)) = pt_br().iter().find(|(_, value)| value.as_str() == source) {
        return text(locale, key);
    }
    if let Some(value) = match locale {
        Locale::PtBr => pt_br().get(source),
        Locale::En => en().get(source),
        Locale::Es => es().get(source),
    } {
        return value.clone();
    }
    if source.contains(" · ") {
        return source
            .split(" · ")
            .map(|part| dynamic_text(locale, part))
            .collect::<Vec<_>>()
            .join(" · ");
    }
    for (prefix, key) in [
        (
            "Não foi possível criar a pasta de perfis: ",
            "notice.profile_directory_error",
        ),
        (
            "Erro ao serializar o perfil: ",
            "notice.profile_serialize_error",
        ),
        (
            "Não foi possível salvar o perfil: ",
            "notice.profile_write_error",
        ),
        (
            "Não foi possível abrir o perfil: ",
            "notice.profile_open_error",
        ),
        ("Arquivo de perfil inválido: ", "notice.profile_invalid"),
        (
            "Não foi possível exportar o perfil: ",
            "notice.profile_export_error",
        ),
        ("Não foi possível listar perfis: ", "notice.profiles_error"),
        (
            "Não foi possível criar as preferências: ",
            "notice.preference_directory_error",
        ),
        (
            "Não foi possível salvar o idioma: ",
            "notice.preference_write_error",
        ),
        (
            "Não foi possível listar a pasta de perfis: ",
            "notice.profile_list_directory_error",
        ),
        ("Falha ao salvar captura: ", "notice.screenshot_error"),
        (
            "Falha ao salvar autoteste: ",
            "notice.profile_self_test_error",
        ),
    ] {
        if let Some(error) = source.strip_prefix(prefix) {
            return interpolate(locale, key, &[("error", error.to_owned())]);
        }
    }
    if let Some(rest) = source.strip_prefix("Perfil inválido ") {
        if let Some((path, error)) = rest.split_once(": ") {
            return interpolate(
                locale,
                "notice.profile_invalid",
                &[("error", format!("{path}: {error}"))],
            );
        }
    }
    if let Some(rest) = source.strip_prefix("Não foi possível ler ") {
        if let Some((path, error)) = rest.split_once(": ") {
            return interpolate(
                locale,
                "notice.profile_read_error",
                &[("path", path.to_owned()), ("error", error.to_owned())],
            );
        }
    }
    source.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_os_locales_and_falls_back_to_portuguese() {
        assert_eq!(
            Locale::detect_from(&[("LANG", Some("en_US.UTF-8".into()))]),
            Locale::En
        );
        assert_eq!(
            Locale::detect_from(&[("LANG", Some("es_ES.UTF-8".into()))]),
            Locale::Es
        );
        assert_eq!(
            Locale::detect_from(&[("LANG", Some("pt_BR.UTF-8".into()))]),
            Locale::PtBr
        );
        assert_eq!(
            Locale::detect_from(&[("LANG", Some("fr_FR.UTF-8".into()))]),
            Locale::PtBr
        );
        assert_eq!(
            Locale::detect_from(&[("LC_ALL", None), ("LANG", Some("en_US".into()))]),
            Locale::En
        );
    }

    #[test]
    fn language_selection_is_immediate_and_translation_resources_are_available() {
        assert_eq!(text(Locale::PtBr, "nav.home"), "Início");
        assert_eq!(text(Locale::En, "nav.home"), "Home");
        assert_eq!(text(Locale::Es, "nav.home"), "Inicio");
    }

    #[test]
    fn manual_language_preference_persists_across_loads() {
        let path =
            std::env::temp_dir().join(format!("dualpad-language-test-{}.json", std::process::id()));
        save_locale(&path, Locale::Es).unwrap();
        assert_eq!(load_locale(&path, Locale::En), Locale::Es);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_translation_falls_back_to_brazilian_portuguese_then_key() {
        assert_eq!(text(Locale::Es, "nav.home"), "Inicio");
        assert_eq!(
            text(Locale::En, "test.fallback_probe"),
            "Texto em português usado para testar o fallback"
        );
        assert_eq!(text(Locale::En, "missing.key"), "missing.key");
    }

    #[test]
    fn translation_resources_cover_about_and_all_supported_languages() {
        for locale in Locale::ALL {
            assert_ne!(text(locale, "about.title"), "about.title");
            assert_ne!(text(locale, "about.licenses"), "about.licenses");
            assert_ne!(text(locale, "settings.language"), "settings.language");
            assert_ne!(text(locale, "notice.about.license"), "notice.about.license");
            assert_ne!(
                text(locale, "settings.minimize_on_close"),
                "settings.minimize_on_close"
            );
            assert_ne!(
                text(locale, "settings.minimize_to_tray"),
                "settings.minimize_to_tray"
            );
            assert_ne!(
                text(locale, "settings.start_with_system"),
                "settings.start_with_system"
            );
            assert_ne!(text(locale, "tray.open"), "tray.open");
            assert_ne!(text(locale, "tray.quit"), "tray.quit");
            for key in [
                "about.description",
                "about.author",
                "about.credits",
                "about.credits_text",
                "about.license_note",
                "about.project_license",
                "about.system",
                "about.os",
                "about.arch",
                "about.native",
            ] {
                assert_ne!(
                    text(locale, key),
                    key,
                    "{key} missing for {}",
                    locale.code()
                );
            }
        }
        let portuguese: HashMap<String, String> =
            serde_json::from_str(include_str!("../locales/pt-BR.json")).unwrap();
        let english: HashMap<String, String> =
            serde_json::from_str(include_str!("../locales/en.json")).unwrap();
        let spanish: HashMap<String, String> =
            serde_json::from_str(include_str!("../locales/es.json")).unwrap();
        for key in portuguese
            .keys()
            .filter(|key| key.as_str() != "test.fallback_probe")
        {
            assert!(
                english.contains_key(key),
                "English translation missing {key}"
            );
            assert!(
                spanish.contains_key(key),
                "Spanish translation missing {key}"
            );
        }
    }

    #[test]
    fn formatted_text_replaces_dynamic_values() {
        assert_eq!(
            interpolate(Locale::En, "about.version", &[("version", "1.2.3".into())]),
            "Version 1.2.3"
        );
        assert_eq!(
            dynamic_text(Locale::En, "Não foi possível salvar o perfil: disk full"),
            "Could not save profile: disk full"
        );
    }
}
