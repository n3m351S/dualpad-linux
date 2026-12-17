use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub left_deadzone: f32,
    pub right_deadzone: f32,
    pub sensitivity: f32,
    pub curve: f32,
    pub rumble: f32,
    #[serde(default = "default_motor_intensity")]
    pub rumble_large: f32,
    #[serde(default = "default_motor_intensity")]
    pub rumble_small: f32,
    pub lightbar: [u8; 3],
    pub mappings: Vec<Mapping>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mapping {
    pub control: String,
    pub action: String,
}

fn default_motor_intensity() -> f32 {
    1.0
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: "Padrão".into(),
            left_deadzone: 0.0,
            right_deadzone: 0.0,
            sensitivity: 1.0,
            curve: 1.0,
            rumble: 0.0,
            rumble_large: 1.0,
            rumble_small: 1.0,
            lightbar: [80, 190, 255],
            mappings: [
                "Cross", "Circle", "Square", "Triangle", "L1", "R1", "L2", "R2", "L3", "R3",
                "Options", "Share", "PS", "Touchpad",
            ]
            .into_iter()
            .map(|control| Mapping {
                control: control.into(),
                action: control.into(),
            })
            .collect(),
        }
    }
}

pub fn apply_stick(x: f32, y: f32, deadzone: f32, sensitivity: f32, curve: f32) -> (f32, f32) {
    let magnitude = (x * x + y * y).sqrt().min(1.0);
    if magnitude <= deadzone || magnitude == 0.0 {
        return (0.0, 0.0);
    }
    let normalized = ((magnitude - deadzone) / (1.0 - deadzone))
        .clamp(0.0, 1.0)
        .powf(curve)
        * sensitivity;
    let scale = normalized.min(1.0) / magnitude;
    ((x * scale).clamp(-1.0, 1.0), (y * scale).clamp(-1.0, 1.0))
}

pub fn directory() -> Option<PathBuf> {
    ProjectDirs::from("io", "CraftAnything", "DualPad")
        .map(|dirs| dirs.config_dir().join("profiles"))
}

pub fn active_profile_path() -> Option<PathBuf> {
    ProjectDirs::from("io", "CraftAnything", "DualPad")
        .map(|dirs| dirs.config_dir().join("active-profile"))
}

pub fn load_active_name() -> Option<String> {
    fs::read_to_string(active_profile_path()?).ok().map(|name| name.trim().to_string())
}

pub fn save_active_name(name: &str) {
    if let Some(path) = active_profile_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, name);
    }
}

pub fn load_all() -> (Vec<Profile>, Vec<String>) {
    let Some(dir) = directory() else {
        return (
            vec![Profile::default()],
            vec!["Não foi possível localizar a pasta de configuração.".into()],
        );
    };
    let mut profiles = Vec::new();
    let mut errors = Vec::new();
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) if entry.path().extension().is_some_and(|ext| ext == "json") => {
                        let path = entry.path();
                        match fs::read_to_string(&path) {
                            Ok(text) => match serde_json::from_str::<Profile>(&text) {
                                Ok(profile) => profiles.push(profile),
                                Err(error) => errors
                                    .push(format!("Perfil inválido {}: {error}", path.display())),
                            },
                            Err(error) => errors
                                .push(format!("Não foi possível ler {}: {error}", path.display())),
                        }
                    }
                    Ok(_) => {}
                    Err(error) => errors.push(format!(
                        "Não foi possível listar a pasta de perfis: {error}"
                    )),
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => errors.push(format!("Não foi possível listar perfis: {error}")),
    }
    if profiles.is_empty() {
        profiles.push(Profile::default());
    }
    profiles.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    (profiles, errors)
}

pub fn save(profile: &Profile) -> Result<PathBuf, String> {
    let dir = directory()
        .ok_or_else(|| "Não foi possível localizar a pasta de configuração.".to_string())?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Não foi possível criar a pasta de perfis: {e}"))?;
    let safe_name: String = profile
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dir.join(format!(
        "{}.json",
        if safe_name.is_empty() {
            "perfil"
        } else {
            &safe_name
        }
    ));
    let data = serde_json::to_string_pretty(profile)
        .map_err(|e| format!("Erro ao serializar o perfil: {e}"))?;
    fs::write(&path, data).map_err(|e| format!("Não foi possível salvar o perfil: {e}"))?;
    Ok(path)
}

pub fn import(path: &str) -> Result<Profile, String> {
    let data =
        fs::read_to_string(path).map_err(|e| format!("Não foi possível abrir o perfil: {e}"))?;
    serde_json::from_str(&data).map_err(|e| format!("Arquivo de perfil inválido: {e}"))
}

pub fn export(profile: &Profile, path: &str) -> Result<(), String> {
    let data = serde_json::to_string_pretty(profile)
        .map_err(|e| format!("Erro ao serializar o perfil: {e}"))?;
    fs::write(path, data).map_err(|e| format!("Não foi possível exportar o perfil: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{apply_stick, Profile};

    #[test]
    fn existing_profiles_default_independent_motor_scales() {
        let old_profile = r#"{"name":"legacy","left_deadzone":0.0,"right_deadzone":0.0,"sensitivity":1.0,"curve":1.0,"rumble":0.5,"lightbar":[80,190,255],"mappings":[]}"#;
        let profile: Profile = serde_json::from_str(old_profile).unwrap();

        assert_eq!(profile.rumble_large, 1.0);
        assert_eq!(profile.rumble_small, 1.0);
    }

    #[test]
    fn deadzone_suppresses_small_stick_input() {
        assert_eq!(apply_stick(0.03, 0.02, 0.08, 1.0, 1.0), (0.0, 0.0));
    }

    #[test]
    fn zero_deadzone_preserves_small_linear_input() {
        assert_eq!(apply_stick(0.03, 0.02, 0.0, 1.0, 1.0), (0.03, 0.02));
    }

    #[test]
    fn sensitivity_clamps_stick_output() {
        assert_eq!(apply_stick(0.8, 0.0, 0.1, 2.0, 1.0), (1.0, 0.0));
    }
}
