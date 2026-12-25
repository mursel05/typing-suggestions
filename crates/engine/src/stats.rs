use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub shown: u64,
    pub accepted: u64,
    pub characters_saved: u64,
    #[serde(skip)]
    dirty: bool,
}

impl Stats {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save_if_changed(&mut self, path: &Path) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::write(path, text)?;
        self.dirty = false;
        Ok(())
    }

    pub fn record_shown(&mut self) {
        self.shown += 1;
        self.dirty = true;
    }

    pub fn record_accepted(&mut self, inserted: &str, erased: usize) {
        self.accepted += 1;
        let typed_instead = inserted.chars().count() + erased;
        self.characters_saved += typed_instead.saturating_sub(1) as u64;
        self.dirty = true;
    }

    pub fn acceptance_rate(&self) -> Option<f64> {
        (self.shown > 0).then_some(self.accepted as f64 / self.shown as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_saved_characters_minus_the_tab_press() {
        let mut stats = Stats::default();
        stats.record_shown();
        stats.record_shown();
        stats.record_accepted("elopment", 0);
        stats.record_accepted("meeting", 7);
        assert_eq!(stats.accepted, 2);
        assert_eq!(stats.characters_saved, 7 + 13);
        assert_eq!(stats.acceptance_rate(), Some(1.0));
    }

    #[test]
    fn saves_only_when_changed_and_loads_back() {
        let path = std::env::temp_dir().join(format!("stats-test-{}.toml", std::process::id()));
        let mut stats = Stats::default();
        stats.save_if_changed(&path).unwrap();
        assert!(!path.exists());
        stats.record_shown();
        stats.save_if_changed(&path).unwrap();
        let loaded = Stats::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(loaded.shown, 1);
        assert_eq!(Stats::load(&path), Stats::default());
    }
}
