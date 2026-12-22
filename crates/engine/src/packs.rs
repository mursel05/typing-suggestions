use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use predictor::{Language, LanguagePack, LanguagePackError};

const WORDS_FILE: &str = "words.txt";
const BIGRAMS_FILE: &str = "bigrams.txt";
const MODEL_FILE: &str = "nwp.bin";
const RULES_FILE: &str = "rules.txt";
const VERSION_FILE: &str = "version";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackFile {
    pub name: &'static str,
    pub required: bool,
}

pub const PACK_FILES: [PackFile; 4] = [
    PackFile {
        name: WORDS_FILE,
        required: true,
    },
    PackFile {
        name: BIGRAMS_FILE,
        required: false,
    },
    PackFile {
        name: MODEL_FILE,
        required: false,
    },
    PackFile {
        name: RULES_FILE,
        required: false,
    },
];

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("language file I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("the {0:?} language files are unusable: {1}")]
    Unusable(Language, LanguagePackError),
}

fn pack_folder(root: &Path, language: Language) -> PathBuf {
    root.join(language.code())
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn parse(
    language: Language,
    words: &[u8],
    bigrams: Option<&[u8]>,
    model: Option<&[u8]>,
    rules: Option<&[u8]>,
) -> Result<LanguagePack, PackError> {
    let bigrams = bigrams.map(String::from_utf8_lossy);
    let rules = rules.map(String::from_utf8_lossy);
    LanguagePack::parse(
        &String::from_utf8_lossy(words),
        bigrams.as_deref(),
        model,
        rules.as_deref(),
    )
    .map_err(|error| PackError::Unusable(language, error))
}

pub fn load(root: &Path, language: Language) -> Result<(), PackError> {
    let folder = pack_folder(root, language);
    let words = fs::read(folder.join(WORDS_FILE))?;
    let bigrams = read_optional(&folder.join(BIGRAMS_FILE))?;
    let model = read_optional(&folder.join(MODEL_FILE))?;
    let rules = read_optional(&folder.join(RULES_FILE))?;
    let pack = parse(
        language,
        &words,
        bigrams.as_deref(),
        model.as_deref(),
        rules.as_deref(),
    )?;
    language.install(pack);
    Ok(())
}

pub fn load_configured(root: &Path, languages: &[Language]) -> Vec<(Language, PackError)> {
    languages
        .iter()
        .filter(|language| language.is_downloadable())
        .filter(|&&language| pack_folder(root, language).is_dir())
        .filter_map(|&language| Some((language, load(root, language).err()?)))
        .collect()
}

pub fn installed_version(root: &Path, language: Language) -> Option<String> {
    fs::read_to_string(pack_folder(root, language).join(VERSION_FILE))
        .ok()
        .map(|version| version.trim().to_owned())
}

pub fn needed(
    root: &Path,
    languages: &[Language],
    version: &str,
    include_outdated: bool,
) -> Vec<Language> {
    languages
        .iter()
        .copied()
        .filter(|language| language.is_downloadable())
        .filter(|&language| {
            language.pack().is_none()
                || (include_outdated
                    && installed_version(root, language).as_deref() != Some(version))
        })
        .collect()
}

pub fn install(
    root: &Path,
    language: Language,
    version: &str,
    files: &[(&str, Vec<u8>)],
) -> Result<(), PackError> {
    let find = |wanted: &str| {
        files
            .iter()
            .find(|(name, _)| *name == wanted)
            .map(|(_, bytes)| bytes.as_slice())
    };
    parse(
        language,
        find(WORDS_FILE).unwrap_or_default(),
        find(BIGRAMS_FILE),
        find(MODEL_FILE),
        find(RULES_FILE),
    )?;
    let folder = pack_folder(root, language);
    let staging = root.join(format!("{}.part", language.code()));
    remove_folder(&staging)?;
    fs::create_dir_all(&staging)?;
    for file in PACK_FILES {
        if let Some(bytes) = find(file.name) {
            fs::write(staging.join(file.name), bytes)?;
        }
    }
    fs::write(staging.join(VERSION_FILE), version)?;
    remove_folder(&folder)?;
    fs::rename(&staging, &folder)?;
    Ok(())
}

fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("engine-packs-{name}-{}", std::process::id()))
    }

    #[test]
    fn installs_loads_and_tracks_the_version_of_a_pack() {
        let root = temporary("install");
        let wanted = [Language::ENGLISH, Language::AZERBAIJANI];
        assert!(load_configured(&root, &wanted).is_empty());
        let files = [
            (WORDS_FILE, "salam 5\nsabah 3\n".as_bytes().to_vec()),
            (RULES_FILE, "uppercase i İ\n".as_bytes().to_vec()),
        ];
        install(&root, Language::AZERBAIJANI, "1.0.0", &files).unwrap();
        assert!(load_configured(&root, &wanted).is_empty());
        assert!(
            Language::AZERBAIJANI
                .pack()
                .unwrap()
                .lexicon
                .contains("salam")
        );
        assert_eq!(
            Language::AZERBAIJANI.pack().unwrap().rules.uppercase('i'),
            Some('İ')
        );
        assert!(needed(&root, &wanted, "1.0.0", true).is_empty());
        assert_eq!(
            needed(&root, &wanted, "1.1.0", true),
            vec![Language::AZERBAIJANI]
        );
        assert!(needed(&root, &wanted, "1.1.0", false).is_empty());
        install(&root, Language::AZERBAIJANI, "1.1.0", &files).unwrap();
        assert_eq!(
            installed_version(&root, Language::AZERBAIJANI).as_deref(),
            Some("1.1.0")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unusable_files_leave_the_installed_pack_alone() {
        let root = temporary("broken");
        let good = [(WORDS_FILE, b"salam 5\n".to_vec())];
        install(&root, Language::AZERBAIJANI, "1.0.0", &good).unwrap();
        let broken = [
            (WORDS_FILE, b"salam 5\n".to_vec()),
            (MODEL_FILE, b"junk".to_vec()),
        ];
        assert!(install(&root, Language::AZERBAIJANI, "1.1.0", &broken).is_err());
        assert!(install(&root, Language::AZERBAIJANI, "1.1.0", &[]).is_err());
        assert_eq!(
            installed_version(&root, Language::AZERBAIJANI).as_deref(),
            Some("1.0.0")
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
