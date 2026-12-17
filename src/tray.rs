use crate::i18n::{text, Locale};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TrayPreferences {
    pub minimize_on_close: bool,
    pub minimize_to_tray: bool,
    pub start_with_system: bool,
    pub start_minimized: bool,
}

impl Default for TrayPreferences {
    fn default() -> Self {
        Self {
            minimize_on_close: false,
            minimize_to_tray: false,
            start_with_system: false,
            start_minimized: false,
        }
    }
}

pub fn preference_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "CraftAnything", "DualPad")
        .map(|dirs| dirs.config_dir().join("tray.json"))
}

pub fn load_preferences(path: &Path) -> TrayPreferences {
    let Some(data) = fs::read_to_string(path).ok() else {
        return TrayPreferences::default();
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&data) else {
        return TrayPreferences::default();
    };
    if let Some(object) = value.as_object_mut() {
        if !object.contains_key("start_minimized") {
            // Preserve the previous XDG behavior, which launched minimized
            // whenever both autostart and minimize-to-tray were enabled.
            let legacy_start_minimized = object
                .get("start_with_system")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
                && object
                    .get("minimize_to_tray")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
            object.insert(
                "start_minimized".to_string(),
                serde_json::Value::Bool(legacy_start_minimized),
            );
        }
    }
    serde_json::from_value(value).unwrap_or_default()
}

pub fn save_preferences(path: &Path, preferences: TrayPreferences) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Caminho de preferência inválido.".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Não foi possível criar as preferências: {error}"))?;
    let data = serde_json::to_vec_pretty(&preferences)
        .map_err(|error| format!("Não foi possível salvar a bandeja: {error}"))?;
    fs::write(path, data).map_err(|error| format!("Não foi possível salvar a bandeja: {error}"))
}

fn autostart_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).map(|home| {
        home.join(".config")
            .join("autostart")
            .join("dualpad-linux.desktop")
    })
}

pub fn set_autostart(enabled: bool, start_minimized: bool) -> Result<(), String> {
    let path = autostart_path()
        .ok_or_else(|| "Não foi possível localizar o diretório pessoal.".to_string())?;
    if !enabled {
        match fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(format!(
                    "Não foi possível remover a inicialização automática: {error}"
                ));
            }
        }
    }

    let executable = std::env::current_exe()
        .map_err(|error| format!("Não foi possível localizar o executável: {error}"))?;
    let executable = executable.to_string_lossy();
    let args = if start_minimized { " --minimized" } else { "" };
    fs::create_dir_all(path.parent().unwrap_or(&path))
        .map_err(|error| format!("Não foi possível criar a pasta de inicialização: {error}"))?;
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=DualPad Linux\nComment=DualPad Linux controller manager\nExec=\"{}\"{}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        executable.replace('"', "\\\""),
        args
    );
    fs::write(path, desktop)
        .map_err(|error| format!("Não foi possível criar a inicialização automática: {error}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    Quit,
}

pub struct TrayController {
    _icon: TrayIcon,
    open_item_id: String,
    quit_item_id: String,
}

impl TrayController {
    pub fn new(locale: Locale) -> Result<Self, String> {
        gtk::init().map_err(|error| format!("Não foi possível inicializar GTK: {error}"))?;
        // Draw a compact controller silhouette on transparency; tray-icon's
        // Linux backend writes this RGBA image to its temporary icon file.
        let mut pixels = vec![0; 32 * 32 * 4];
        for y in 6..27 {
            for x in 3..29 {
                let body =
                    ((x as f32 - 16.0) / 12.0).powi(2) + ((y as f32 - 14.0) / 7.0).powi(2) <= 1.0;
                let handles = ((x as f32 - 8.0) / 4.5).powi(2) + ((y as f32 - 21.0) / 6.0).powi(2)
                    <= 1.0
                    || ((x as f32 - 24.0) / 4.5).powi(2) + ((y as f32 - 21.0) / 6.0).powi(2) <= 1.0;
                if body || handles {
                    let offset = (y * 32 + x) * 4;
                    pixels[offset..offset + 4].copy_from_slice(&[68, 151, 242, 255]);
                }
            }
        }
        for &(x, y) in &[(9, 13), (9, 17), (7, 15), (11, 15), (20, 13), (23, 16)] {
            let offset = (y * 32 + x) * 4;
            pixels[offset..offset + 4].copy_from_slice(&[20, 52, 91, 255]);
        }
        let icon = Icon::from_rgba(pixels, 32, 32)
            .map_err(|error| format!("Não foi possível criar o ícone da bandeja: {error}"))?;
        let menu = Menu::new();
        let open_item = MenuItem::new(text(locale, "tray.open"), true, None);
        let quit_item = MenuItem::new(text(locale, "tray.quit"), true, None);
        let open_item_id = open_item.id().0.clone();
        let quit_item_id = quit_item.id().0.clone();
        menu.append(&open_item)
            .map_err(|error| format!("Não foi possível criar o menu da bandeja: {error}"))?;
        menu.append(&quit_item)
            .map_err(|error| format!("Não foi possível criar o menu da bandeja: {error}"))?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("DualPad Linux")
            .with_icon(icon)
            .build()
            .map_err(|error| format!("Não foi possível criar a bandeja: {error}"))?;
        Ok(Self {
            _icon: tray,
            open_item_id,
            quit_item_id,
        })
    }

    pub fn poll_action(&self) -> Option<TrayAction> {
        gtk::main_iteration_do(false);
        // tray-icon does not emit TrayIconEvent on Linux (including KDE/Wayland).
        // Drain the channel in case this controller is used on a platform that does.
        while TrayIconEvent::receiver().try_recv().is_ok() {}
        let mut action = None;
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id.0 == self.quit_item_id {
                action = Some(TrayAction::Quit);
            } else if event.id.0 == self.open_item_id && action.is_none() {
                action = Some(TrayAction::Open);
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_preferences_are_independent_and_default_to_disabled() {
        let prefs = TrayPreferences::default();
        assert!(!prefs.minimize_on_close);
        assert!(!prefs.minimize_to_tray);
        assert!(!prefs.start_with_system);
        assert!(!prefs.start_minimized);
        let prefs = TrayPreferences {
            minimize_on_close: true,
            minimize_to_tray: false,
            start_with_system: true,
            start_minimized: false,
        };
        assert!(prefs.minimize_on_close);
        assert!(!prefs.minimize_to_tray);
        assert!(prefs.start_with_system);
        assert!(!prefs.start_minimized);
    }

    #[test]
    fn tray_preferences_round_trip() {
        let path =
            std::env::temp_dir().join(format!("dualpad-tray-test-{}.json", std::process::id()));
        let prefs = TrayPreferences {
            minimize_on_close: true,
            minimize_to_tray: true,
            start_with_system: false,
            start_minimized: true,
        };
        save_preferences(&path, prefs).unwrap();
        assert_eq!(load_preferences(&path), prefs);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn tray_menu_strings_exist_in_all_languages() {
        for locale in Locale::ALL {
            assert_ne!(text(locale, "tray.open"), "tray.open");
            assert_ne!(text(locale, "tray.quit"), "tray.quit");
        }
    }
}
