use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::lexicon::Lexicon;
use crate::neural::{NeuralError, NextWordModel};
use crate::rules::Rules;

const CATALOG: &str = include_str!("../data/languages.txt");
const MIN_CODE_LEN: usize = 2;
const MAX_CODE_LEN: usize = 8;

static INSTALLED: LazyLock<RwLock<HashMap<Language, LanguagePack>>> =
    LazyLock::new(Default::default);
static ENGLISH_PACK: LazyLock<LanguagePack> = LazyLock::new(|| LanguagePack {
    lexicon: Lexicon::english(),
    model: NextWordModel::english(),
    rules: Rules::english(),
});

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Language {
    code: [u8; MAX_CODE_LEN],
}

#[derive(Debug, Clone)]
pub struct LanguagePack {
    pub lexicon: Arc<Lexicon>,
    pub model: Option<Arc<NextWordModel>>,
    pub rules: Arc<Rules>,
}

impl LanguagePack {
    pub fn parse(
        words: &str,
        bigrams: Option<&str>,
        model: Option<&[u8]>,
        rules: Option<&str>,
    ) -> Result<Self, LanguagePackError> {
        let mut lexicon = Lexicon::parse(words);
        if lexicon.is_empty() {
            return Err(LanguagePackError::EmptyDictionary);
        }
        if let Some(bigrams) = bigrams {
            lexicon = lexicon.with_bigrams(bigrams);
        }
        Ok(Self {
            lexicon: Arc::new(lexicon),
            model: model.map(NextWordModel::parse).transpose()?.map(Arc::new),
            rules: Arc::new(rules.map(Rules::parse).unwrap_or_default()),
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LanguagePackError {
    #[error("the dictionary has no words")]
    EmptyDictionary,
    #[error(transparent)]
    Model(#[from] NeuralError),
}

impl Language {
    pub const ENGLISH: Self = Self::from_static(b"en");
    pub const AZERBAIJANI: Self = Self::from_static(b"az");

    const fn from_static(bytes: &[u8]) -> Self {
        let mut code = [0; MAX_CODE_LEN];
        let mut index = 0;
        while index < bytes.len() {
            code[index] = bytes[index];
            index += 1;
        }
        Self { code }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let valid = (MIN_CODE_LEN..=MAX_CODE_LEN).contains(&text.len())
            && text.bytes().all(|byte| byte.is_ascii_lowercase());
        valid.then(|| Self::from_static(text.as_bytes()))
    }

    pub fn downloadable() -> impl Iterator<Item = (Self, &'static str)> {
        CATALOG.lines().filter_map(|line| {
            let (code, name) = line.trim().split_once(' ')?;
            Some((Self::parse(code)?, name.trim()))
        })
    }

    pub fn all() -> impl Iterator<Item = Self> {
        std::iter::once(Self::ENGLISH).chain(Self::downloadable().map(|(language, _)| language))
    }

    pub fn code(&self) -> &str {
        let length = self
            .code
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(MAX_CODE_LEN);
        std::str::from_utf8(&self.code[..length]).unwrap_or_default()
    }

    pub fn name(&self) -> &str {
        if *self == Self::ENGLISH {
            return "English";
        }
        Self::downloadable()
            .find(|(language, _)| language == self)
            .map_or_else(|| self.code(), |(_, name)| name)
    }

    pub fn is_built_in(self) -> bool {
        self == Self::ENGLISH
    }

    pub fn is_downloadable(self) -> bool {
        Self::downloadable().any(|(language, _)| language == self)
    }

    pub fn pack(self) -> Option<LanguagePack> {
        if self.is_built_in() {
            return Some(ENGLISH_PACK.clone());
        }
        INSTALLED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&self)
            .cloned()
    }

    pub fn install(self, pack: LanguagePack) {
        INSTALLED
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self, pack);
    }
}

impl fmt::Debug for Language {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Self::parse(&code)
            .ok_or_else(|| D::Error::custom(format!("invalid language code `{code}`")))
    }
}

#[cfg(test)]
pub(crate) mod test_packs {
    use super::*;

    pub(crate) fn install_azerbaijani() -> LanguagePack {
        static PACK: LazyLock<LanguagePack> = LazyLock::new(|| {
            LanguagePack::parse(
                include_str!("../data/az/words.txt"),
                None,
                Some(include_bytes!("../data/az/nwp.bin")),
                Some(include_str!("../data/az/rules.txt")),
            )
            .unwrap()
        });
        Language::AZERBAIJANI.install(PACK.clone());
        PACK.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_short_lowercase_words() {
        assert_eq!(Language::parse("az"), Some(Language::AZERBAIJANI));
        assert_eq!(Language::parse("en"), Some(Language::ENGLISH));
        for bad in ["", "a", "AZ", "a/z", "..", "toolongcode"] {
            assert_eq!(Language::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn catalog_lists_downloadable_languages_by_name() {
        assert!(Language::AZERBAIJANI.is_downloadable());
        assert!(!Language::ENGLISH.is_downloadable());
        assert_eq!(Language::AZERBAIJANI.name(), "Azerbaijani");
        assert_eq!(Language::all().next(), Some(Language::ENGLISH));
    }

    #[test]
    fn languages_parse_from_short_codes() {
        #[derive(Deserialize)]
        struct Wrapper {
            languages: Vec<Language>,
        }
        let parsed: Wrapper = toml::from_str("languages = [\"en\", \"az\"]").unwrap();
        assert_eq!(
            parsed.languages,
            vec![Language::ENGLISH, Language::AZERBAIJANI]
        );
    }

    #[test]
    fn unusable_pack_files_are_rejected() {
        assert!(LanguagePack::parse("", None, None, None).is_err());
        assert!(LanguagePack::parse("salam 3\n", None, Some(b"junk"), None).is_err());
        assert!(LanguagePack::parse("salam 3\n", None, None, None).is_ok());
    }
}
