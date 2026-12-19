//! Separate persistent settings for the default profile and each character.

use crate::app::AppSettings;
use std::io;
use std::path::{Path, PathBuf};

pub enum LaunchArgs {
    Run(Option<String>),
    Help,
}

pub fn parse_launch_args(args: impl IntoIterator<Item = String>) -> Result<LaunchArgs, String> {
    let args: Vec<_> = args.into_iter().collect();
    let name = match args.as_slice() {
        [] => return Ok(LaunchArgs::Run(None)),
        [flag] if flag == "--help" || flag == "-h" => return Ok(LaunchArgs::Help),
        [name] if !name.starts_with('-') => name,
        [flag, name] if flag == "--character" || flag == "--" => name,
        _ => return Err("Usage: eve-weapon-intel [--character] [\"Character Name\"]".into()),
    };
    let name = name.trim();
    // Bound the encoded filename length on Windows and Unix. Real character
    // names are much shorter than this limit.
    if name.is_empty() || name.to_lowercase().len() > 75 || name.chars().any(char::is_control) {
        return Err("Invalid character name (expected 1–75 UTF-8 bytes)".into());
    }
    Ok(LaunchArgs::Run(Some(name.to_owned())))
}

pub fn same_character(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn profile_filename(character: &str) -> String {
    // Reversible, case-insensitive encoding: no path separators, reserved
    // Windows names, trailing dots/spaces or collisions between nicknames.
    let mut name = String::from("character-");
    for byte in character.trim().to_lowercase().bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            name.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            write!(&mut name, "%{byte:02x}").expect("writing to a String");
        }
    }
    name.push_str(".json");
    name
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    root: Option<PathBuf>,
    character: Option<String>,
}

impl SettingsStore {
    pub fn system(character: Option<String>) -> Self {
        let root = directories::ProjectDirs::from("com", "eveweaponintel", "EVE Weapon Intel")
            .map(|dirs| dirs.config_dir().to_path_buf());
        Self { root, character }
    }

    pub fn disabled() -> Self {
        Self { root: None, character: None }
    }

    #[cfg(test)]
    pub(crate) fn for_test(root: PathBuf, character: Option<&str>) -> Self {
        Self { root: Some(root), character: character.map(str::to_owned) }
    }


    pub fn character(&self) -> Option<&str> {
        self.character.as_deref()
    }

    fn path(&self) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        Some(match &self.character {
            None => root.join("settings.json"),
            Some(character) => root.join("profiles").join(profile_filename(character)),
        })
    }

    pub fn load(&self) -> AppSettings {
        let Some(root) = &self.root else { return AppSettings::default(); };
        let default_path = root.join("settings.json");
        let defaults = match read_settings(&default_path) {
            Ok(settings) => settings,
            Err(error) if error.kind() == io::ErrorKind::NotFound => AppSettings::default(),
            Err(error) => {
                eprintln!("Could not read default settings: {error}");
                AppSettings::default()
            }
        };
        if self.character.is_none() {
            return defaults;
        }
        let path = self.path().expect("settings root exists");
        match read_settings(&path) {
            Ok(mut settings) => {
                // A profile created before the first manual log selection
                // can still inherit the subsequently configured directory.
                if settings.log_directory.is_none() && defaults.log_directory.is_some() {
                    settings.log_directory = defaults.log_directory;
                    if let Err(error) = self.save(&settings) {
                        eprintln!("Could not inherit log directory: {error}");
                    }
                }
                settings
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Create the character's own file immediately, even when
                // the user never changes any setting in this run.
                if let Err(error) = self.save(&defaults) {
                    eprintln!("Could not create character settings: {error}");
                }
                defaults
            }
            Err(error) => {
                eprintln!("Could not read character settings: {error}");
                defaults
            }
        }
    }

    pub fn save(&self, settings: &AppSettings) -> io::Result<()> {
        let Some(path) = self.path() else { return Ok(()); };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
        // Atomic replacement prevents another profile's startup from seeing
        // a partially written default file. Different profiles have distinct
        // destinations and temporary files.
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = std::fs::write(&temp, contents).and_then(|_| std::fs::rename(&temp, &path));
        if result.is_err() { let _ = std::fs::remove_file(temp); }
        result
    }
}

fn read_settings(path: &Path) -> io::Result<AppSettings> {
    let bytes = std::fs::read(path)?;
    let settings = serde_json::from_slice::<AppSettings>(&bytes).map_err(io::Error::other)?;
    Ok(settings.normalized())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn arguments_support_a_quoted_nickname_and_default_profile() {
        assert!(matches!(parse_launch_args(Vec::<String>::new()), Ok(LaunchArgs::Run(None))));
        assert!(matches!(parse_launch_args(["Alpha Pilot".into()]), Ok(LaunchArgs::Run(Some(name))) if name == "Alpha Pilot"));
        assert!(matches!(parse_launch_args(["--character".into(), "Beta Pilot".into()]), Ok(LaunchArgs::Run(Some(name))) if name == "Beta Pilot"));
        assert!(parse_launch_args(["Alpha".into(), "Beta".into()]).is_err());
    }

    #[test]
    fn profile_paths_are_safe_and_distinct() {
        assert_eq!(profile_filename("Alpha Pilot"), profile_filename("alpha PILOT"));
        assert_ne!(profile_filename("Alpha/Beta"), profile_filename("Alpha%2fBeta"));
        assert!(!profile_filename("../CON:玩家").contains('/'));
        assert!(!profile_filename("../CON:玩家").contains(':'));
        assert!(same_character("Alpha Pilot", " alpha PILOT "));
    }

    #[test]
    fn new_profiles_inherit_defaults_but_save_independently() {
        let root = std::env::temp_dir().join(format!("eve-profiles-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let store = |character: Option<&str>| SettingsStore { root: Some(root.clone()), character: character.map(str::to_owned) };
        let default_store = store(None);
        let mut defaults = default_store.load();
        defaults.sort_by_damage = true;
        defaults.hide_npc = true;
        defaults.transparency_percent = 55;
        defaults.hotkey = crate::hotkey::HotkeyConfig::parse("Ctrl+Alt+F5").unwrap();
        defaults.focus_only = true;
        defaults.auto_overlay = false;
        defaults.show_outgoing = true;
        defaults.outgoing_newest_left = true;
        defaults.outgoing_hit_palette = crate::outgoing_window::HitPalette::Blue;
        defaults.outgoing_window.size = [130.0, 32.0];
        defaults.log_directory = Some(root.join("Gamelogs"));
        default_store.save(&defaults).unwrap();
        let a = store(Some("Alpha Pilot"));
        let b = store(Some("Beta Pilot"));
        let mut alpha = a.load();
        assert!(a.path().unwrap().is_file());
        assert_eq!(alpha.log_directory, defaults.log_directory);
        assert!(alpha.sort_by_damage);
        assert!(alpha.hide_npc);
        assert_eq!(alpha.hotkey, defaults.hotkey);
        assert!(alpha.focus_only);
        assert!(!alpha.auto_overlay);
        assert!(alpha.show_outgoing);
        assert!(alpha.outgoing_newest_left);
        assert_eq!(alpha.outgoing_hit_palette, crate::outgoing_window::HitPalette::Blue);
        assert_eq!(alpha.outgoing_window.size, [130.0, 32.0]);
        alpha.transparency_percent = 90;
        alpha.window_position = Some([101.0, 202.0]);
        alpha.sort_by_damage = false;
        alpha.hide_npc = false;
        alpha.hotkey = crate::hotkey::HotkeyConfig::parse("Ctrl+F10").unwrap();
        alpha.focus_only = false;
        alpha.auto_overlay = true;
        alpha.show_outgoing = false;
        alpha.outgoing_newest_left = false;
        alpha.outgoing_hit_palette = crate::outgoing_window::HitPalette::Red;
        alpha.outgoing_window.size = [100.0, 26.0];
        a.save(&alpha).unwrap();
        assert_eq!(b.load().transparency_percent, 55);
        assert!(b.load().sort_by_damage);
        assert!(b.load().hide_npc);
        assert_eq!(b.load().hotkey, defaults.hotkey);
        assert!(b.load().focus_only);
        assert!(!b.load().auto_overlay);
        assert!(b.load().show_outgoing);
        assert!(b.load().outgoing_newest_left);
        assert_eq!(b.load().outgoing_hit_palette, crate::outgoing_window::HitPalette::Blue);
        assert_eq!(default_store.load().outgoing_hit_palette, crate::outgoing_window::HitPalette::Blue);
        assert!(default_store.load().outgoing_newest_left);
        assert_eq!(b.load().outgoing_window.size, [130.0, 32.0]);
        assert_eq!(default_store.load().hotkey, defaults.hotkey);
        assert!(default_store.load().focus_only);
        assert!(!default_store.load().auto_overlay);
        assert_eq!(a.load().hotkey, alpha.hotkey);
        assert!(!a.load().focus_only);
        assert!(a.load().auto_overlay);
        assert!(!a.load().show_outgoing);
        assert!(!a.load().outgoing_newest_left);
        assert_eq!(a.load().outgoing_hit_palette, crate::outgoing_window::HitPalette::Red);
        assert_eq!(a.load().outgoing_window.size, [100.0, 26.0]);
        assert_eq!(default_store.load().transparency_percent, 55);
        assert_eq!(a.load().window_position, Some([101.0, 202.0]));
        assert!(!a.load().sort_by_damage);
        assert!(!a.load().hide_npc);
        assert_eq!(a.path(), store(Some("ALPHA PILOT")).path());
        std::fs::remove_dir_all(root).unwrap();
    }
}
