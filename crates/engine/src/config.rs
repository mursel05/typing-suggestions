use std::fs;
use std::io;
use std::path::Path;

use predictor::{Language, PredictorConfig, Token, fold_case, tokenize};
use serde::{Deserialize, Serialize};

const DEFAULT_BLOCKED_APPS: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "dashlane.exe",
    "lastpass.exe",
    "windowsterminal.exe",
    "openconsole.exe",
    "conhost.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "code.exe",
    "cursor.exe",
    "devenv.exe",
    "idea64.exe",
    "rider64.exe",
    "webstorm64.exe",
    "pycharm64.exe",
    "clion64.exe",
    "mstsc.exe",
    "vmconnect.exe",
];

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("config file is invalid: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("config could not be serialized: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Rgb {
    pub fn parse_hex(value: &str) -> Option<Self> {
        let hex = value.strip_prefix('#').unwrap_or(value);
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let channel = |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
        Some(Self {
            red: channel(0..2)?,
            green: channel(2..4)?,
            blue: channel(4..6)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub font_family: String,
    pub color: String,
    pub opacity: u8,
    pub font_scale: f32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            font_family: "Segoe UI".into(),
            color: "#8c8c8c".into(),
            opacity: 230,
            font_scale: 0.8,
        }
    }
}

impl OverlayConfig {
    pub fn rgb(&self) -> Rgb {
        Rgb::parse_hex(&self.color).unwrap_or(Rgb {
            red: 140,
            green: 140,
            blue: 140,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Enabled,
    Learn,
    BaseDictionary,
    TypoCorrection,
    CheckForUpdates,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub learn: bool,
    pub base_dictionary: bool,
    pub languages: Vec<Language>,
    pub typo_correction: bool,
    pub next_word_model: bool,
    pub never_suggest: Vec<String>,
    pub encrypt_model: bool,
    pub check_for_updates: bool,
    pub blocked_apps: Vec<String>,
    pub max_phrase_words: usize,
    pub min_confidence: f64,
    pub short_prefix_confidence: f64,
    pub min_word_count: u32,
    pub max_model_ngrams: usize,
    pub overlay: OverlayConfig,
}

impl Default for Config {
    fn default() -> Self {
        let predictor = PredictorConfig::default();
        Self {
            enabled: true,
            learn: true,
            base_dictionary: true,
            languages: vec![Language::ENGLISH],
            typo_correction: true,
            next_word_model: true,
            never_suggest: Vec::new(),
            encrypt_model: true,
            check_for_updates: true,
            blocked_apps: DEFAULT_BLOCKED_APPS
                .iter()
                .map(|&app| app.to_owned())
                .collect(),
            max_phrase_words: predictor.max_phrase_words,
            min_confidence: predictor.min_confidence,
            short_prefix_confidence: predictor.short_prefix_confidence,
            min_word_count: predictor.min_word_count,
            max_model_ngrams: 2_000_000,
            overlay: OverlayConfig::default(),
        }
    }
}

impl Config {
    pub fn load_or_create(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(toml::from_str(&text)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save(path)?;
                Ok(config)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("toml.tmp");
        fs::write(&temporary, toml::to_string_pretty(self)?)?;
        fs::rename(&temporary, path)?;
        Ok(())
    }

    pub fn is_on(&self, toggle: Toggle) -> bool {
        match toggle {
            Toggle::Enabled => self.enabled,
            Toggle::Learn => self.learn,
            Toggle::BaseDictionary => self.base_dictionary,
            Toggle::TypoCorrection => self.typo_correction,
            Toggle::CheckForUpdates => self.check_for_updates,
        }
    }

    pub fn set(&mut self, toggle: Toggle, on: bool) {
        match toggle {
            Toggle::Enabled => self.enabled = on,
            Toggle::Learn => self.learn = on,
            Toggle::BaseDictionary => {
                self.base_dictionary = on;
                if on && self.languages.is_empty() {
                    self.languages.push(Language::ENGLISH);
                }
            }
            Toggle::TypoCorrection => self.typo_correction = on,
            Toggle::CheckForUpdates => self.check_for_updates = on,
        }
    }

    pub fn set_language(&mut self, language: Language, on: bool) {
        if on {
            if !self.languages.contains(&language) {
                self.languages.push(language);
                self.languages
                    .sort_by_key(|&selected| Language::all().position(|known| known == selected));
            }
        } else if self.languages == [language] {
            self.base_dictionary = false;
        } else {
            self.languages.retain(|&selected| selected != language);
        }
    }

    pub fn is_blocked(&self, executable: &str) -> bool {
        let name = app_name(executable);
        self.blocked_apps
            .iter()
            .any(|blocked| blocked.eq_ignore_ascii_case(name))
    }

    pub fn set_blocked(&mut self, executable: &str, blocked: bool) {
        let name = app_name(executable);
        self.blocked_apps
            .retain(|existing| !existing.eq_ignore_ascii_case(name));
        if blocked {
            self.blocked_apps.push(name.to_ascii_lowercase());
        }
    }

    pub fn add_never_suggest(&mut self, word: &str) -> bool {
        let word = word.trim().to_lowercase();
        if word.is_empty()
            || self
                .never_suggest
                .iter()
                .any(|existing| existing.to_lowercase() == word)
        {
            return false;
        }
        self.never_suggest.push(word);
        true
    }

    pub fn allow_suggesting(&mut self, text: &str) -> bool {
        let words: Vec<String> = tokenize(text)
            .into_iter()
            .filter_map(|token| match token {
                Token::Word(word) => Some(fold_case(word)),
                Token::Boundary => None,
            })
            .collect();
        let before = self.never_suggest.len();
        self.never_suggest
            .retain(|existing| !words.contains(&fold_case(existing.trim())));
        self.never_suggest.len() != before
    }

    pub fn predictor_config(&self) -> PredictorConfig {
        PredictorConfig {
            max_phrase_words: self.max_phrase_words,
            min_confidence: self.min_confidence,
            short_prefix_confidence: self.short_prefix_confidence,
            min_word_count: self.min_word_count,
            base_dictionary: self.base_dictionary,
            languages: self.languages.clone(),
            typo_correction: self.typo_correction,
            neural: self.next_word_model,
            never_suggest: self.never_suggest.clone(),
            ..PredictorConfig::default()
        }
    }
}

pub fn app_name(executable: &str) -> &str {
    executable.rsplit(['\\', '/']).next().unwrap_or(executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_off_the_last_language_turns_the_dictionaries_off_and_keeps_it() {
        let mut config = Config::default();
        config.set_language(Language::ENGLISH, false);
        assert!(!config.base_dictionary);
        assert_eq!(config.languages, vec![Language::ENGLISH]);
        config.set(Toggle::BaseDictionary, true);
        assert!(config.is_on(Toggle::BaseDictionary));
    }

    #[test]
    fn languages_stay_unique_and_in_catalog_order() {
        let all: Vec<Language> = Language::all().collect();
        let mut config = Config {
            languages: Vec::new(),
            ..Config::default()
        };
        for &language in all.iter().rev() {
            config.set_language(language, true);
            config.set_language(language, true);
        }
        assert_eq!(config.languages, all);
        config.set_language(Language::ENGLISH, false);
        assert_eq!(config.languages, all[1..]);
    }

    #[test]
    fn allow_suggesting_removes_blocked_words_of_an_added_phrase() {
        let mut config = Config::default();
        config.add_never_suggest("Regards");
        config.add_never_suggest("hello");
        assert!(config.allow_suggesting("best regards"));
        assert_eq!(config.never_suggest, vec!["hello".to_owned()]);
        assert!(!config.allow_suggesting("best regards"));
    }

    #[test]
    fn blocklist_matches_case_insensitively_and_by_file_name() {
        let config = Config::default();
        assert!(config.is_blocked(r"C:\Program Files\KeePass\KeePass.exe"));
        assert!(config.is_blocked("CODE.EXE"));
        assert!(!config.is_blocked("notepad.exe"));
    }

    #[test]
    fn set_blocked_adds_and_removes_by_file_name() {
        let mut config = Config::default();
        config.set_blocked(r"C:\Windows\Notepad.EXE", true);
        assert!(config.is_blocked("notepad.exe"));
        config.set_blocked(r"C:\Windows\Notepad.EXE", true);
        let count = config
            .blocked_apps
            .iter()
            .filter(|app| app.eq_ignore_ascii_case("notepad.exe"))
            .count();
        assert_eq!(count, 1);
        config.set_blocked("NOTEPAD.exe", false);
        assert!(!config.is_blocked("notepad.exe"));
        config.set_blocked("code.exe", false);
        assert!(!config.is_blocked("code.exe"));
    }

    #[test]
    fn partial_file_fills_defaults() {
        let config: Config =
            toml::from_str("learn = false\n[overlay]\ncolor = \"#102030\"").unwrap();
        assert!(!config.learn);
        assert!(config.enabled);
        assert_eq!(
            config.overlay.rgb(),
            Rgb {
                red: 0x10,
                green: 0x20,
                blue: 0x30
            }
        );
        assert_eq!(config.overlay.font_family, "Segoe UI");
    }

    #[test]
    fn saves_atomically_and_never_overwrites_an_unreadable_file() {
        let folder = std::env::temp_dir().join(format!("engine-config-{}", std::process::id()));
        let path = folder.join("config.toml");
        let mut config = Config::default();
        config.set_blocked("secret-app.exe", true);
        config.save(&path).unwrap();
        assert!(!path.with_extension("toml.tmp").exists());
        assert!(
            Config::load_or_create(&path)
                .unwrap()
                .is_blocked("secret-app.exe")
        );

        fs::write(&path, "blocked_apps = [\"keepass.exe\"\nencrypt_model = ").unwrap();
        assert!(matches!(
            Config::load_or_create(&path),
            Err(ConfigError::Parse(_))
        ));
        assert!(fs::read_to_string(&path).unwrap().contains("keepass.exe"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn roundtrips_through_toml() {
        let config = Config::default();
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn keeps_a_turned_off_model_encryption_setting() {
        let config: Config = toml::from_str("encrypt_model = false").unwrap();
        let saved = toml::to_string_pretty(&config).unwrap();
        assert!(!toml::from_str::<Config>(&saved).unwrap().encrypt_model);
    }

    #[test]
    fn rejects_bad_colors() {
        assert_eq!(Rgb::parse_hex("#12345"), None);
        assert_eq!(Rgb::parse_hex("zzzzzz"), None);
    }
}
