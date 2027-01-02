use crate::tokenize::fold_case;
use std::sync::Arc;

use crate::language::Language;
use crate::lexicon::Lexicon;

pub const CONTEXT_WORDS: usize = 12;

#[derive(Debug, Default, Clone)]
pub struct BaseDictionary {
    lexicons: Vec<Arc<Lexicon>>,
    languages: Vec<Option<Language>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LanguageMix(Vec<f64>);

impl BaseDictionary {
    pub fn new(lexicons: Vec<Arc<Lexicon>>) -> Self {
        let languages = vec![None; lexicons.len()];
        Self {
            lexicons,
            languages,
        }
    }

    pub fn for_languages(languages: &[Language]) -> Self {
        let mut unique: Vec<Language> = Vec::new();
        let mut lexicons = Vec::new();
        for &language in languages {
            if !unique.contains(&language)
                && let Some(pack) = language.pack()
            {
                unique.push(language);
                lexicons.push(pack.lexicon);
            }
        }
        Self {
            lexicons,
            languages: unique.into_iter().map(Some).collect(),
        }
    }

    pub fn weight(&self, mix: &LanguageMix, language: Language) -> f64 {
        self.languages
            .iter()
            .zip(&mix.0)
            .filter(|(candidate, _)| **candidate == Some(language))
            .map(|(_, weight)| weight)
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.lexicons.is_empty()
    }

    pub fn mix(&self, previous: &[&str]) -> LanguageMix {
        let mut evidence = vec![1.0; self.lexicons.len()];
        if self.lexicons.len() > 1 {
            for word in previous.iter().rev().take(CONTEXT_WORDS) {
                let key = fold_case(word);
                let matches: Vec<bool> = self
                    .lexicons
                    .iter()
                    .map(|lexicon| lexicon.contains(&key))
                    .collect();
                if matches.iter().all(|&found| found) {
                    continue;
                }
                for (weight, found) in evidence.iter_mut().zip(matches) {
                    if found {
                        *weight += 1.0;
                    }
                }
            }
        }
        let squared: Vec<f64> = evidence.iter().map(|weight| weight * weight).collect();
        let total: f64 = squared.iter().sum();
        LanguageMix(squared.into_iter().map(|weight| weight / total).collect())
    }

    pub fn conditional(&self, mix: &LanguageMix, previous: Option<&str>, key: &str) -> f64 {
        self.conditionals(mix, previous, key)
            .map(|(_, weight, conditional)| weight * conditional)
            .sum()
    }

    pub fn conditionals<'a>(
        &'a self,
        mix: &'a LanguageMix,
        previous: Option<&'a str>,
        key: &'a str,
    ) -> impl Iterator<Item = (Option<Language>, f64, f64)> + 'a {
        self.languages.iter().zip(&self.lexicons).zip(&mix.0).map(
            move |((language, lexicon), weight)| {
                (*language, *weight, lexicon.conditional(previous, key))
            },
        )
    }

    pub fn contains(&self, key: &str) -> bool {
        self.lexicons.iter().any(|lexicon| lexicon.contains(key))
    }

    pub fn completions<'a>(
        &'a self,
        prefix_lower: &'a str,
        limit: usize,
    ) -> impl Iterator<Item = &'a str> + 'a {
        self.lexicons
            .iter()
            .flat_map(move |lexicon| lexicon.completions(prefix_lower).take(limit))
    }

    pub fn followers<'a>(&'a self, previous: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.lexicons
            .iter()
            .flat_map(move |lexicon| lexicon.followers(previous))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bilingual() -> BaseDictionary {
        let english = Arc::new(Lexicon::parse(
            "the 100\nbut 40\nthank 30\nyou 50\nbook 10\nmen 5\n",
        ));
        let azerbaijani = Arc::new(Lexicon::parse(
            "bu 100\nbir 80\nsən 40\nmən 60\nkitab 20\nsağ 30\nol 25\n",
        ));
        BaseDictionary::new(vec![english, azerbaijani])
    }

    #[test]
    fn mix_follows_the_language_of_recent_words() {
        let dictionary = bilingual();
        let english = dictionary.mix(&["thank", "you", "the"]);
        let azerbaijani = dictionary.mix(&["sağ", "ol", "mən"]);
        assert!(english.0[0] > 0.9);
        assert!(azerbaijani.0[1] > 0.9);
        assert_eq!(dictionary.mix(&[]).0, vec![0.5, 0.5]);
    }

    #[test]
    fn conditional_prefers_the_active_language() {
        let dictionary = bilingual();
        let english = dictionary.mix(&["thank", "you"]);
        let azerbaijani = dictionary.mix(&["sağ", "ol"]);
        assert!(
            dictionary.conditional(&english, None, "but")
                > dictionary.conditional(&english, None, "bu")
        );
        assert!(
            dictionary.conditional(&azerbaijani, None, "bu")
                > dictionary.conditional(&azerbaijani, None, "but")
        );
    }

    #[test]
    fn completions_and_membership_span_all_languages() {
        let dictionary = bilingual();
        let mut words: Vec<&str> = dictionary.completions("b", 10).collect();
        words.sort_unstable();
        assert_eq!(words, vec!["bir", "book", "bu", "but"]);
        assert!(dictionary.contains("kitab"));
        assert!(dictionary.contains("book"));
    }
}
