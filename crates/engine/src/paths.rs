use std::path::PathBuf;

const APP_DIR: &str = "typing-suggestions";

#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    #[error("could not resolve the user's {0} directory")]
    Missing(&'static str),
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config: PathBuf,
    pub model: PathBuf,
    pub log: PathBuf,
    pub stats: PathBuf,
    pub update_state: PathBuf,
    pub downloads: PathBuf,
    pub languages: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Result<Self, PathsError> {
        let config_dir = dirs::config_dir()
            .ok_or(PathsError::Missing("config"))?
            .join(APP_DIR);
        let data_dir = dirs::data_local_dir()
            .ok_or(PathsError::Missing("local data"))?
            .join(APP_DIR);
        Ok(Self {
            config: config_dir.join("config.toml"),
            model: data_dir.join("model.bin"),
            log: data_dir.join("typing-suggestions.log"),
            stats: data_dir.join("stats.toml"),
            update_state: data_dir.join("update.toml"),
            downloads: data_dir.join("updates"),
            languages: data_dir.join("languages"),
        })
    }
}
