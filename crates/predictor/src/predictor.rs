use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::model::{BOS, Model, Successors, WordId};
use crate::tokenize::split_context;

const MAX_COMPLETION_SCAN: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct PredictorConfig {
    pub min_suffix_chars: usize,
    pub min_word_count: u32,
    pub min_confidence: f64,
    pub next_word_min_probability: f64,
    pub phrase_min_probability: f64,
    pub next_word_min_count: u32,
    pub max_phrase_words: usize,
}

impl Default for PredictorConfig {
    fn default() -> Self {
        Self {
            min_suffix_chars: 2,
            min_word_count: 2,
            min_confidence: 0.3,
            next_word_min_probability: 0.4,
            phrase_min_probability: 0.55,
            next_word_min_count: 3,
            max_phrase_words: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("model file I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("model file is corrupt: {0}")]
    Codec(#[from] postcard::Error),
}

#[derive(Debug, Clone, Copy)]
struct ContextIds {
    first: Option<WordId>,
    second: Option<WordId>,
}

#[derive(Debug, Default)]
pub struct Predictor {
    model: Model,
    config: PredictorConfig,
}

impl Predictor {
    pub fn new(config: PredictorConfig) -> Self {
        Self {
            model: Model::new(),
            config,
        }
    }

    pub fn with_model(model: Model, config: PredictorConfig) -> Self {
        Self { model, config }
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn set_config(&mut self, config: PredictorConfig) {
        self.config = config;
    }

    pub fn learn(&mut self, text: &str) {
        self.model.learn(text);
    }

    pub fn learn_after(&mut self, context: &str, text: &str) {
        self.model.learn_after(context, text);
    }

    pub fn prune_if_larger_than(&mut self, max_ngram_entries: usize) -> bool {
        if self.model.ngram_entries() <= max_ngram_entries {
            return false;
        }
        self.model.prune(2);
        true
    }

    pub fn load(path: &Path, config: PredictorConfig) -> Result<Self, PersistError> {
        let bytes = fs::read(path)?;
        Ok(Self::with_model(Model::from_bytes(&bytes)?, config))
    }

    pub fn load_or_default(path: &Path, config: PredictorConfig) -> Result<Self, PersistError> {
        match Self::load(path, config.clone()) {
            Err(PersistError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                Ok(Self::new(config))
            }
            result => result,
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), PersistError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, self.model.to_bytes()?)?;
        fs::rename(&temporary, path)?;
        Ok(())
    }

    pub fn suggest(&self, before_caret: &str) -> Option<Suggestion> {
        let context = split_context(before_caret);
        let ids = self.context_ids(&context.previous);

        if context.partial.is_empty() {
            let after_space = before_caret.ends_with([' ', '\t']);
            if !after_space || context.previous.is_empty() {
                return None;
            }
            let first = self.next_word(ids, self.config.next_word_min_probability)?;
            let mut text = self.model.display(first).to_owned();
            self.extend_phrase(&mut text, ids.second, first, false);
            return Some(Suggestion { text });
        }

        let (word, suffix) = self.complete_word(context.partial, ids)?;
        let mut text = suffix;
        self.extend_phrase(&mut text, ids.second, word, is_shouting(context.partial));
        Some(Suggestion { text })
    }

    fn context_ids(&self, previous: &[&str]) -> ContextIds {
        match previous {
            [] => ContextIds {
                first: Some(BOS),
                second: Some(BOS),
            },
            [only] => ContextIds {
                first: Some(BOS),
                second: self.model.id(only),
            },
            [.., first, second] => {
                let second = self.model.id(second);
                ContextIds {
                    first: second.and(self.model.id(first)),
                    second,
                }
            }
        }
    }

    fn trigram(&self, ids: ContextIds) -> Option<&Successors> {
        self.model.trigram(ids.first?, ids.second?)
    }

    fn bigram(&self, ids: ContextIds) -> Option<&Successors> {
        self.model.bigram(ids.second?)
    }

    fn interpolated(&self, ids: ContextIds, id: WordId) -> f64 {
        let trigram = self.trigram(ids);
        let bigram = self.bigram(ids);
        let unigram = self.model.unigram_probability(id);
        match (trigram, bigram) {
            (Some(trigram), Some(bigram)) => {
                0.6 * trigram.probability(id) + 0.3 * bigram.probability(id) + 0.1 * unigram
            }
            (None, Some(bigram)) => 0.75 * bigram.probability(id) + 0.25 * unigram,
            _ => unigram,
        }
    }

    fn complete_word(&self, partial: &str, ids: ContextIds) -> Option<(WordId, String)> {
        let prefix = partial.to_lowercase();
        let mut candidates: HashSet<WordId> = HashSet::new();
        let successors = [self.trigram(ids), self.bigram(ids)];
        for successor in successors.into_iter().flatten() {
            candidates.extend(
                successor
                    .ids()
                    .filter(|&id| self.model.key(id).starts_with(&prefix)),
            );
        }
        candidates.extend(self.model.completions(&prefix).take(MAX_COMPLETION_SCAN));

        let mut total = 0.0;
        let mut best: Option<(WordId, f64)> = None;
        for id in candidates {
            let score = self.interpolated(ids, id);
            total += score;
            let longer = self.model.key(id).len() > prefix.len();
            let frequent = self.model.count(id) >= self.config.min_word_count;
            if longer && frequent && best.is_none_or(|(_, top)| score > top) {
                best = Some((id, score));
            }
        }

        let (id, score) = best?;
        if total <= 0.0 || score / total < self.config.min_confidence {
            return None;
        }
        let suffix = self.suffix(partial, &prefix, id);
        (suffix.chars().count() >= self.config.min_suffix_chars).then_some((id, suffix))
    }

    fn suffix(&self, partial: &str, prefix: &str, id: WordId) -> String {
        let key = self.model.key(id);
        let display = self.model.display(id);
        let source = if display.chars().count() == key.chars().count() {
            display
        } else {
            key
        };
        let rest: String = source.chars().skip(prefix.chars().count()).collect();
        if is_shouting(partial) {
            rest.to_uppercase()
        } else {
            rest
        }
    }

    fn next_word(&self, ids: ContextIds, min_probability: f64) -> Option<WordId> {
        let bigram = self.bigram(ids)?;
        let trigram = self.trigram(ids);
        let pool = trigram.unwrap_or(bigram);
        let min_count = self.config.next_word_min_count;

        pool.ids()
            .filter(|&id| id != BOS && pool.count(id) >= min_count)
            .map(|id| {
                let probability = match trigram {
                    Some(trigram) => 0.7 * trigram.probability(id) + 0.3 * bigram.probability(id),
                    None => bigram.probability(id),
                };
                (id, probability)
            })
            .filter(|&(_, probability)| probability >= min_probability)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    fn extend_phrase(
        &self,
        text: &mut String,
        previous: Option<WordId>,
        last: WordId,
        uppercase: bool,
    ) {
        let mut ids = ContextIds {
            first: previous,
            second: Some(last),
        };
        for _ in 0..self.config.max_phrase_words {
            let Some(next) = self.next_word(ids, self.config.phrase_min_probability) else {
                break;
            };
            text.push(' ');
            let display = self.model.display(next);
            if uppercase {
                text.push_str(&display.to_uppercase());
            } else {
                text.push_str(display);
            }
            ids = ContextIds {
                first: ids.second,
                second: Some(next),
            };
        }
    }
}

fn is_shouting(partial: &str) -> bool {
    let letters: Vec<char> = partial.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trained(corpus: &[&str]) -> Predictor {
        let mut predictor = Predictor::default();
        for text in corpus {
            predictor.learn(text);
        }
        predictor
    }

    fn suggest(predictor: &Predictor, text: &str) -> Option<String> {
        predictor.suggest(text).map(|suggestion| suggestion.text)
    }

    #[test]
    fn completes_frequent_word() {
        let predictor = trained(&["development is fun", "development takes time", "devil"]);
        assert_eq!(suggest(&predictor, "I love dev"), Some("elopment".into()));
    }

    #[test]
    fn ignores_words_seen_once() {
        let predictor = trained(&["xylophone"]);
        assert_eq!(suggest(&predictor, "xy"), None);
    }

    #[test]
    fn context_picks_between_candidates() {
        let predictor = trained(&[
            "please send the report",
            "please send the report",
            "please send the report",
            "the recipe was great",
            "the recipe was great",
            "the recipe was great",
            "the recipe was great",
        ]);
        assert_eq!(
            suggest(&predictor, "send the re")
                .as_deref()
                .map(first_word),
            Some("port")
        );
        assert_eq!(
            suggest(&predictor, "the re").as_deref().map(first_word),
            Some("cipe")
        );
    }

    #[test]
    fn predicts_next_word_after_space() {
        let predictor = trained(&["thank you very much"; 4]);
        assert_eq!(suggest(&predictor, "thank "), Some("you very much".into()));
    }

    #[test]
    fn no_prediction_without_space() {
        let predictor = trained(&["thank you very much"; 4]);
        assert_eq!(suggest(&predictor, "thank,"), None);
        assert_eq!(suggest(&predictor, ""), None);
    }

    #[test]
    fn extends_completion_into_phrase() {
        let predictor = trained(&["best regards, Mursal"; 4]);
        assert_eq!(suggest(&predictor, "Best reg"), Some("ards Mursal".into()));
    }

    #[test]
    fn keeps_typed_shouting_case() {
        let predictor = trained(&["important notice"; 3]);
        assert_eq!(suggest(&predictor, "IMPO"), Some("RTANT NOTICE".into()));
    }

    #[test]
    fn skips_short_suffix() {
        let predictor = trained(&["cats cats cats"]);
        assert_eq!(suggest(&predictor, "cat"), None);
    }

    #[test]
    fn ambiguous_prefix_is_suppressed() {
        let predictor = trained(&[
            "alpha", "alpha", "almond", "almond", "alright", "alright", "also", "also", "altitude",
            "altitude",
        ]);
        assert_eq!(suggest(&predictor, "al"), None);
    }

    #[test]
    fn saves_and_loads() {
        let predictor = trained(&["persistence works"; 3]);
        let path = std::env::temp_dir().join(format!("predictor-test-{}.bin", std::process::id()));
        predictor.save(&path).unwrap();
        let restored = Predictor::load(&path, PredictorConfig::default()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(suggest(&restored, "persi"), Some("stence works".into()));
    }

    fn first_word(text: &str) -> &str {
        text.split(' ').next().unwrap_or(text)
    }
}
