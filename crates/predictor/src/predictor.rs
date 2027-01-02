use crate::tokenize::fold_case;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::dictionary::{BaseDictionary, CONTEXT_WORDS, LanguageMix};
use crate::language::Language;
use crate::lexicon::{Lexicon, display_form};
use crate::model::{BOS, Model, Successors, WordId};
use crate::neural::{Distribution, NextWordModel};
use crate::rules::Rules;
use crate::tokenize::{Token, is_joiner, recent_words, sentence_words, split_context, tokenize};

const MAX_COMPLETION_SCAN: usize = 4096;
const DICTIONARY_PRIOR_WEIGHT: f64 = 20_000.0;
const SHORT_PREFIX_CHARS: usize = 3;
const MIN_PREFIX_CHARS: usize = 1;
const SUFFIX_MIN_PREFIX_CHARS: usize = 2;
const TYPO_MIN_PREFIX_CHARS: usize = 4;
const NEURAL_WEIGHT: f64 = 0.8;
const NEURAL_COMPLETIONS: usize = 8;
const NEURAL_MIN_GENERATED_PROBABILITY: f32 = 1e-10;
const NEURAL_MIN_LANGUAGE_WEIGHT: f64 = 0.5;
const TYPO_SCAN_PER_VARIANT: usize = 256;
const TYPO_MIN_SHARE: f64 = 0.5;
const TYPO_MAX_EXTRA_CHARS: usize = 3;
const TYPO_TRANSPOSITION_WEIGHT: f64 = 1.0;
const TYPO_EDIT_WEIGHT: f64 = 0.5;

#[derive(Debug, Clone, PartialEq)]
pub struct PredictorConfig {
    pub min_suffix_chars: usize,
    pub min_word_count: u32,
    pub min_confidence: f64,
    pub first_letter_confidence: f64,
    pub short_prefix_confidence: f64,
    pub next_word_min_probability: f64,
    pub phrase_min_probability: f64,
    pub next_word_min_count: u32,
    pub max_phrase_words: usize,
    pub base_dictionary: bool,
    pub languages: Vec<Language>,
    pub typo_correction: bool,
    pub never_suggest: Vec<String>,
    pub sentence_opener_min_probability: f64,
    pub neural: bool,
    pub neural_next_word_min_probability: f64,
    pub neural_phrase_min_probability: f64,
}

impl Default for PredictorConfig {
    fn default() -> Self {
        Self {
            min_suffix_chars: 2,
            min_word_count: 2,
            min_confidence: 0.25,
            first_letter_confidence: 0.35,
            short_prefix_confidence: 0.45,
            next_word_min_probability: 0.4,
            phrase_min_probability: 0.55,
            next_word_min_count: 3,
            max_phrase_words: 3,
            base_dictionary: false,
            languages: vec![Language::ENGLISH],
            typo_correction: true,
            never_suggest: Vec::new(),
            sentence_opener_min_probability: 0.5,
            neural: true,
            neural_next_word_min_probability: 0.37,
            neural_phrase_min_probability: 0.65,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub erase: usize,
}

impl Suggestion {
    fn append(text: String) -> Self {
        Self { text, erase: 0 }
    }

    pub fn is_correction(&self) -> bool {
        self.erase > 0
    }
}

pub trait Sealer {
    fn seal(&self, plain: Vec<u8>) -> io::Result<Vec<u8>>;
    fn open(&self, stored: Vec<u8>) -> io::Result<Vec<u8>>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Plain;

impl Sealer for Plain {
    fn seal(&self, plain: Vec<u8>) -> io::Result<Vec<u8>> {
        Ok(plain)
    }

    fn open(&self, stored: Vec<u8>) -> io::Result<Vec<u8>> {
        Ok(stored)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("model file I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("model file is corrupt: {0}")]
    Codec(#[from] postcard::Error),
    #[error("model file could not be decrypted: {0}")]
    Unsealable(io::Error),
}

#[derive(Debug)]
struct NeuralPrior {
    language: Language,
    model: Arc<NextWordModel>,
    distribution: Arc<Distribution>,
    weight: f64,
}

#[derive(Debug)]
struct Prior {
    mix: LanguageMix,
    neural: Vec<NeuralPrior>,
    expand_suffixes: bool,
}

#[derive(Debug, Clone, Copy)]
struct ContextIds {
    first: Option<WordId>,
    second: Option<WordId>,
}

#[derive(Debug)]
struct RankedCompletion {
    key: String,
    id: Option<WordId>,
    score: f64,
}

#[derive(Debug, Default)]
struct Ranking {
    ranked: Vec<RankedCompletion>,
    total: f64,
}

#[derive(Debug)]
struct Completion {
    id: Option<WordId>,
    key: String,
    suffix: String,
    confidence: f64,
}

#[derive(Debug)]
struct NextWord {
    id: Option<WordId>,
    key: String,
    display: String,
    probability: f64,
}

struct TypedWord<'a> {
    head: &'a str,
    partial: &'a str,
    prefix: &'a str,
    previous: Option<&'a str>,
}

#[derive(Debug)]
pub struct Predictor {
    model: Model,
    config: PredictorConfig,
    dictionary: BaseDictionary,
    suppressed: HashSet<String>,
    neural: Vec<(Language, Arc<NextWordModel>)>,
    alphabet: Vec<char>,
}

impl Default for Predictor {
    fn default() -> Self {
        Self::new(PredictorConfig::default())
    }
}

fn neural_for(config: &PredictorConfig) -> Vec<(Language, Arc<NextWordModel>)> {
    if !(config.base_dictionary && config.neural) {
        return Vec::new();
    }
    config
        .languages
        .iter()
        .filter_map(|&language| Some((language, language.pack()?.model?)))
        .collect()
}

fn alphabet_for(config: &PredictorConfig) -> Vec<char> {
    let configured = config
        .languages
        .iter()
        .filter_map(|language| Some(language.pack()?.rules));
    let letters: BTreeSet<char> = std::iter::once(Rules::english())
        .chain(configured)
        .flat_map(|rules| rules.alphabet().collect::<Vec<_>>())
        .collect();
    letters.into_iter().collect()
}

fn suppressed_for(config: &PredictorConfig) -> HashSet<String> {
    config
        .never_suggest
        .iter()
        .map(|word| fold_case(word.trim()))
        .filter(|word| !word.is_empty())
        .collect()
}

fn dictionary_for(config: &PredictorConfig) -> BaseDictionary {
    if config.base_dictionary {
        BaseDictionary::for_languages(&config.languages)
    } else {
        BaseDictionary::default()
    }
}

impl Predictor {
    pub fn new(config: PredictorConfig) -> Self {
        Self {
            model: Model::new(),
            dictionary: dictionary_for(&config),
            suppressed: suppressed_for(&config),
            neural: neural_for(&config),
            alphabet: alphabet_for(&config),
            config,
        }
    }

    pub fn with_model(model: Model, config: PredictorConfig) -> Self {
        Self {
            model,
            dictionary: dictionary_for(&config),
            suppressed: suppressed_for(&config),
            neural: neural_for(&config),
            alphabet: alphabet_for(&config),
            config,
        }
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn set_config(&mut self, config: PredictorConfig) {
        self.dictionary = dictionary_for(&config);
        self.suppressed = suppressed_for(&config);
        self.neural = neural_for(&config);
        self.alphabet = alphabet_for(&config);
        self.config = config;
    }

    pub fn learn(&mut self, text: &str) {
        self.model.learn(text);
    }

    pub fn add(&mut self, text: &str) -> usize {
        let times = self
            .config
            .min_word_count
            .max(self.config.next_word_min_count)
            .max(1);
        for token in tokenize(text) {
            if let Token::Word(word) = token {
                self.suppressed.remove(&fold_case(word));
            }
        }
        self.model.add_phrase(text, times)
    }

    pub fn forget(&mut self, word: &str) -> bool {
        let key = fold_case(word);
        let removed = self.model.forget(&key);
        self.suppressed.insert(key);
        removed
    }

    pub fn reset(&mut self) {
        self.model = Model::new();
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

    pub fn load(
        path: &Path,
        config: PredictorConfig,
        sealer: &dyn Sealer,
    ) -> Result<Self, PersistError> {
        let bytes = sealer
            .open(fs::read(path)?)
            .map_err(PersistError::Unsealable)?;
        Ok(Self::with_model(Model::from_bytes(&bytes)?, config))
    }

    pub fn load_or_recover(
        path: &Path,
        config: PredictorConfig,
        sealer: &dyn Sealer,
    ) -> Result<(Self, Option<PathBuf>), PersistError> {
        match Self::load_or_default(path, config.clone(), sealer) {
            Ok(predictor) => Ok((predictor, None)),
            Err(PersistError::Codec(_) | PersistError::Unsealable(_)) => {
                let aside = unreadable_copy_path(path);
                fs::rename(path, &aside)?;
                Ok((Self::new(config), Some(aside)))
            }
            Err(error) => Err(error),
        }
    }

    pub fn load_or_default(
        path: &Path,
        config: PredictorConfig,
        sealer: &dyn Sealer,
    ) -> Result<Self, PersistError> {
        match Self::load(path, config.clone(), sealer) {
            Err(PersistError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                Ok(Self::new(config))
            }
            result => result,
        }
    }

    pub fn save(&self, path: &Path, sealer: &dyn Sealer) -> Result<(), PersistError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, sealer.seal(self.model.to_bytes()?)?)?;
        fs::rename(&temporary, path)?;
        Ok(())
    }

    pub fn suggest(&self, before_caret: &str) -> Option<Suggestion> {
        let context = split_context(before_caret);
        let ids = self.context_ids(&context.previous);

        if context.partial.is_empty() {
            let after_space = before_caret.ends_with([' ', '\t']);
            if !after_space {
                return None;
            }
            let min_probability = if !context.previous.is_empty() {
                self.config.next_word_min_probability
            } else if context.after_sentence_end {
                self.config.sentence_opener_min_probability
            } else {
                return None;
            };
            let prior = self.prior(before_caret, "");
            let mut words = self.context_keys(before_caret);
            let next = self.likeliest_next_word(
                ids,
                &words,
                &prior,
                min_probability,
                self.config.neural_next_word_min_probability,
            )?;
            let mut text = if context.after_sentence_end {
                self.capitalize(&next.display)
            } else {
                next.display
            };
            words.push(next.key);
            self.extend_phrase(&mut text, ids.second, next.id, words, &prior, false);
            return Some(Suggestion::append(text));
        }

        let previous = context.previous.last().map(|word| fold_case(word));
        let prior = self.prior(before_caret, context.partial);
        let prefix = self.fold_typed(context.partial, &prior.mix);
        let ranking = self.rank_completions(&prefix, ids, previous.as_deref(), &prior, 1);
        let completion = self.complete_word(context.partial, &prefix, &ranking);
        let head = &before_caret[..before_caret.len() - context.partial.len()];
        let typed = TypedWord {
            head,
            partial: context.partial,
            prefix: &prefix,
            previous: previous.as_deref(),
        };
        let to_beat = completion
            .as_ref()
            .map_or(0.0, |completion| completion.confidence);
        if let Some(text) = self.continue_after_word(&typed, ids, &prior, &ranking, to_beat) {
            return Some(Suggestion::append(text));
        }
        let Some(completion) = completion else {
            let likely_name = !context.previous.is_empty()
                && context
                    .partial
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase)
                && !is_shouting(context.partial);
            if likely_name {
                return None;
            }
            let mut corrected =
                self.correct_word(context.partial, ids, previous.as_deref(), &prior)?;
            if context.after_sentence_end && !is_shouting(&corrected) {
                corrected = self.capitalize(&corrected);
            }
            return Some(Suggestion {
                text: corrected,
                erase: context.partial.chars().count(),
            });
        };
        let mut text = completion.suffix;
        let words = self.sentence_keys(head, &completion.key);
        self.extend_phrase(
            &mut text,
            ids.second,
            completion.id,
            words,
            &prior,
            is_shouting(context.partial),
        );
        Some(Suggestion::append(text))
    }

    fn continue_after_word(
        &self,
        typed: &TypedWord,
        ids: ContextIds,
        prior: &Prior,
        ranking: &Ranking,
        to_beat: f64,
    ) -> Option<String> {
        let id = self.model.id(typed.prefix);
        let plain_word = typed
            .partial
            .chars()
            .all(|c| c.is_alphabetic() || is_joiner(c));
        if !plain_word
            || is_shouting(typed.partial)
            || ranking.total <= 0.0
            || !self.is_known(typed.prefix, id)
        {
            return None;
        }
        let score = self.score(ids, typed.prefix, id, typed.previous, prior);
        let finished = (score / ranking.total).min(1.0);
        let personal_min = self.config.next_word_min_probability / finished;
        let neural_min = self.config.neural_next_word_min_probability / finished;
        if finished <= to_beat || (personal_min > 1.0 && neural_min > 1.0) {
            return None;
        }
        let mut words = self.context_keys(typed.head);
        words.push(typed.prefix.to_owned());
        let after_word = ContextIds {
            first: ids.second,
            second: id,
        };
        let next = self.likeliest_next_word(after_word, &words, prior, personal_min, neural_min)?;
        if finished * next.probability <= to_beat {
            return None;
        }
        let mut text = format!(" {}", next.display);
        words.push(next.key);
        self.extend_phrase(&mut text, id, next.id, words, prior, false);
        Some(text)
    }

    fn likeliest_next_word(
        &self,
        ids: ContextIds,
        words: &[String],
        prior: &Prior,
        personal_min: f64,
        neural_min: f64,
    ) -> Option<NextWord> {
        if let Some((id, probability)) = self.next_word(ids, personal_min) {
            return Some(NextWord {
                id: Some(id),
                key: self.model.key(id).to_owned(),
                display: self.model.display(id).to_owned(),
                probability,
            });
        }
        let neural = prior.neural.first()?;
        let distribution = neural.model.distribution(words);
        let (key, probability) = neural.model.top_word(&distribution)?;
        let probability = f64::from(probability);
        if probability < neural_min || self.suppressed.contains(&key) {
            return None;
        }
        let id = self.model.id(&key);
        Some(NextWord {
            display: self.display(&key, id),
            id,
            key,
            probability,
        })
    }

    fn correct_word(
        &self,
        partial: &str,
        ids: ContextIds,
        previous: Option<&str>,
        prior: &Prior,
    ) -> Option<String> {
        if !self.config.typo_correction {
            return None;
        }
        let prefix = self.fold_typed(partial, &prior.mix);
        let chars: Vec<char> = prefix.chars().collect();
        if chars.len() < TYPO_MIN_PREFIX_CHARS || !chars.iter().all(|c| c.is_alphabetic()) {
            return None;
        }
        if self.has_known_completion(&prefix) {
            return None;
        }
        let mut scored: HashMap<String, (Option<WordId>, f64)> = HashMap::new();
        for (variant, weight) in single_edits(&chars, &self.alphabet) {
            let keys: Vec<String> = self
                .model
                .completions(&variant)
                .take(TYPO_SCAN_PER_VARIANT)
                .map(|id| self.model.key(id).to_owned())
                .chain(
                    self.dictionary
                        .completions(&variant, TYPO_SCAN_PER_VARIANT)
                        .map(str::to_owned),
                )
                .collect();
            for key in keys {
                let length = key.chars().count();
                if length < chars.len() || length > chars.len() + TYPO_MAX_EXTRA_CHARS {
                    continue;
                }
                let id = self.model.id(&key);
                if self.suppressed.contains(&key) || !self.is_known(&key, id) {
                    continue;
                }
                let score = weight * self.score(ids, &key, id, previous, prior);
                let entry = scored.entry(key).or_insert((id, 0.0));
                entry.1 = entry.1.max(score);
            }
        }
        let total: f64 = scored.values().map(|(_, score)| score).sum();
        let (key, (id, score)) = scored
            .into_iter()
            .max_by(|a, b| a.1.1.total_cmp(&b.1.1).then_with(|| b.0.cmp(&a.0)))?;
        if total <= 0.0 || score / total < TYPO_MIN_SHARE {
            return None;
        }
        let display = self.display(&key, id);
        Some(if is_shouting(partial) {
            self.shout(&key, &display)
        } else if partial.chars().next().is_some_and(char::is_uppercase) {
            self.capitalize(&display)
        } else {
            display
        })
    }

    fn fold_typed(&self, typed: &str, mix: &LanguageMix) -> String {
        let plain = fold_case(typed);
        if !self.config.base_dictionary {
            return plain;
        }
        let plain_is_known = self.has_known_completion(&plain);
        self.config
            .languages
            .iter()
            .find_map(|&language| {
                let rules = language.pack()?.rules;
                let lowered: String = typed
                    .chars()
                    .map(|letter| rules.lowercase(letter).unwrap_or(letter))
                    .collect();
                if lowered == typed {
                    return None;
                }
                let alternative = fold_case(&lowered);
                let language_leads =
                    self.dictionary.weight(mix, language) > NEURAL_MIN_LANGUAGE_WEIGHT;
                let preferred = if self.has_known_completion(&alternative) {
                    language_leads || !plain_is_known
                } else {
                    language_leads && !plain_is_known
                };
                preferred.then_some(alternative)
            })
            .unwrap_or(plain)
    }

    fn capitalize(&self, word: &str) -> String {
        let capital = word.chars().next().and_then(|first| {
            self.casing_rules(&fold_case(word))
                .and_then(|rules| rules.uppercase(first))
        });
        capitalize_with(word, capital)
    }

    fn shout(&self, key: &str, text: &str) -> String {
        let Some(rules) = self.casing_rules(key) else {
            return text.to_uppercase();
        };
        text.chars()
            .fold(String::with_capacity(text.len()), |mut shouted, letter| {
                match rules.uppercase(letter) {
                    Some(capital) => shouted.push(capital),
                    None => shouted.extend(letter.to_uppercase()),
                }
                shouted
            })
    }

    fn casing_rules(&self, key: &str) -> Option<Arc<Rules>> {
        if !self.config.base_dictionary || Lexicon::english().contains(key) {
            return None;
        }
        self.config.languages.iter().find_map(|&language| {
            let pack = language.pack()?;
            let knows_word = pack.rules.changes_casing()
                && (pack.lexicon.contains(key)
                    || self
                        .neural
                        .iter()
                        .any(|(other, model)| *other == language && model.covers(key)));
            knows_word.then_some(pack.rules)
        })
    }

    fn is_known(&self, key: &str, id: Option<WordId>) -> bool {
        id.is_some_and(|id| self.model.count(id) >= self.config.min_word_count)
            || self.dictionary.contains(key)
    }

    fn has_known_completion(&self, prefix: &str) -> bool {
        self.dictionary.completions(prefix, 1).next().is_some()
            || self
                .model
                .completions(prefix)
                .take(MAX_COMPLETION_SCAN)
                .any(|id| self.model.count(id) >= self.config.min_word_count)
    }

    fn neural_top(
        &self,
        model: &NextWordModel,
        distribution: &Distribution,
        min_probability: f64,
    ) -> Option<(String, String)> {
        let (key, probability) = model.top_word(distribution)?;
        if f64::from(probability) < min_probability || self.suppressed.contains(&key) {
            return None;
        }
        let display = self.display(&key, self.model.id(&key));
        Some((key, display))
    }

    fn display(&self, key: &str, id: Option<WordId>) -> String {
        match id {
            Some(id) if self.model.has_forms(id) => self.model.display(id).to_owned(),
            _ => display_form(key),
        }
    }

    fn context_keys(&self, head: &str) -> Vec<String> {
        sentence_words(head).into_iter().map(fold_case).collect()
    }

    fn sentence_keys(&self, head: &str, completed: &str) -> Vec<String> {
        let mut keys = self.context_keys(head);
        keys.push(completed.to_owned());
        keys
    }

    fn prior(&self, before_caret: &str, partial: &str) -> Prior {
        let mix = self
            .dictionary
            .mix(&recent_words(before_caret, CONTEXT_WORDS + 1));
        let head = &before_caret[..before_caret.len() - partial.len()];
        let mut words = None;
        let neural = self
            .neural
            .iter()
            .filter_map(|(language, model)| {
                let language = *language;
                let weight = self.dictionary.weight(&mix, language);
                (weight >= NEURAL_MIN_LANGUAGE_WEIGHT).then(|| {
                    let words = words.get_or_insert_with(|| {
                        sentence_words(head)
                            .into_iter()
                            .map(fold_case)
                            .collect::<Vec<_>>()
                    });
                    NeuralPrior {
                        language,
                        model: Arc::clone(model),
                        distribution: model.distribution(words),
                        weight,
                    }
                })
            })
            .collect();
        Prior {
            mix,
            neural,
            expand_suffixes: partial.chars().count() >= SUFFIX_MIN_PREFIX_CHARS,
        }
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

    fn unigram(&self, key: &str, id: Option<WordId>, previous: Option<&str>, prior: &Prior) -> f64 {
        if self.dictionary.is_empty() {
            return id.map_or(0.0, |id| self.model.unigram_probability(id));
        }
        let count = id.map_or(0.0, |id| f64::from(self.model.count(id)));
        let observed = self.model.total() as f64;
        let mut dictionary = 0.0;
        let mut adjustment = 0.0;
        for (language, weight, conditional) in
            self.dictionary.conditionals(&prior.mix, previous, key)
        {
            dictionary += weight * conditional;
            for neural in prior
                .neural
                .iter()
                .filter(|neural| language == Some(neural.language))
            {
                let probability = if prior.expand_suffixes {
                    neural.model.probability(&neural.distribution, key)
                } else {
                    neural.model.rough_probability(&neural.distribution, key)
                };
                if let Some(probability) = probability {
                    adjustment += neural.weight * NEURAL_WEIGHT * (probability - conditional);
                }
            }
        }
        dictionary += adjustment;
        (count + DICTIONARY_PRIOR_WEIGHT * dictionary.max(0.0))
            / (observed + DICTIONARY_PRIOR_WEIGHT)
    }

    fn score(
        &self,
        ids: ContextIds,
        key: &str,
        id: Option<WordId>,
        previous: Option<&str>,
        prior: &Prior,
    ) -> f64 {
        let unigram = self.unigram(key, id, previous, prior);
        let Some(id) = id else {
            return match (self.trigram(ids), self.bigram(ids)) {
                (Some(_), Some(_)) => 0.1 * unigram,
                (None, Some(_)) => 0.25 * unigram,
                _ => unigram,
            };
        };
        match (self.trigram(ids), self.bigram(ids)) {
            (Some(trigram), Some(bigram)) => {
                0.6 * trigram.probability(id) + 0.3 * bigram.probability(id) + 0.1 * unigram
            }
            (None, Some(bigram)) => 0.75 * bigram.probability(id) + 0.25 * unigram,
            _ => unigram,
        }
    }

    fn rank_completions(
        &self,
        prefix: &str,
        ids: ContextIds,
        previous: Option<&str>,
        prior: &Prior,
        keep: usize,
    ) -> Ranking {
        let prefix_chars = prefix.chars().count();
        if prefix_chars < MIN_PREFIX_CHARS {
            return Ranking::default();
        }
        let mut candidates: HashSet<String> = HashSet::new();
        let successors = [self.trigram(ids), self.bigram(ids)];
        for successor in successors.into_iter().flatten() {
            candidates.extend(
                successor
                    .ids()
                    .map(|id| self.model.key(id))
                    .filter(|key| key.starts_with(prefix))
                    .map(str::to_owned),
            );
        }
        candidates.extend(
            self.model
                .completions(prefix)
                .take(MAX_COMPLETION_SCAN)
                .map(|id| self.model.key(id).to_owned()),
        );
        candidates.extend(
            self.dictionary
                .completions(prefix, MAX_COMPLETION_SCAN)
                .map(str::to_owned),
        );
        if let Some(previous) = previous {
            candidates.extend(
                self.dictionary
                    .followers(previous)
                    .filter(|key| key.starts_with(prefix))
                    .map(str::to_owned),
            );
        }

        let generated: HashSet<String> = prior
            .neural
            .iter()
            .flat_map(|neural| {
                neural
                    .model
                    .completions(&neural.distribution, prefix, NEURAL_COMPLETIONS)
            })
            .filter(|&(_, probability)| probability >= NEURAL_MIN_GENERATED_PROBABILITY)
            .map(|(word, _)| word)
            .collect();
        candidates.extend(generated.iter().cloned());

        let mut total = 0.0;
        let mut ranked: Vec<RankedCompletion> = Vec::new();
        for key in candidates {
            if self.suppressed.contains(&key) {
                continue;
            }
            let id = self.model.id(&key);
            let score = self.score(ids, &key, id, previous, prior);
            total += score;
            let long_enough = key.chars().count() >= prefix_chars + self.config.min_suffix_chars;
            if long_enough && (self.is_known(&key, id) || generated.contains(&key)) {
                ranked.push(RankedCompletion { key, id, score });
            }
        }
        let best_first = |a: &RankedCompletion, b: &RankedCompletion| {
            b.score.total_cmp(&a.score).then_with(|| a.key.cmp(&b.key))
        };
        if ranked.len() > keep {
            ranked.select_nth_unstable_by(keep, best_first);
            ranked.truncate(keep);
        }
        ranked.sort_by(best_first);
        Ranking { ranked, total }
    }

    fn complete_word(&self, partial: &str, prefix: &str, ranking: &Ranking) -> Option<Completion> {
        let best = ranking.ranked.first()?;
        let required = match prefix.chars().count() {
            1 => self.config.first_letter_confidence,
            chars if chars <= SHORT_PREFIX_CHARS => self.config.short_prefix_confidence,
            _ => self.config.min_confidence,
        }
        .max(self.config.min_confidence);
        if ranking.total <= 0.0 {
            return None;
        }
        let confidence = best.score / ranking.total;
        if confidence < required {
            return None;
        }
        Some(Completion {
            id: best.id,
            key: best.key.clone(),
            suffix: self.suffix(partial, prefix, &best.key, best.id),
            confidence,
        })
    }

    pub fn alternatives(&self, before_caret: &str, limit: usize) -> Vec<String> {
        let context = split_context(before_caret);
        if context.partial.is_empty() {
            return Vec::new();
        }
        let ids = self.context_ids(&context.previous);
        let previous = context.previous.last().map(|word| fold_case(word));
        let prior = self.prior(before_caret, context.partial);
        let prefix = self.fold_typed(context.partial, &prior.mix);
        let Ranking { ranked, .. } =
            self.rank_completions(&prefix, ids, previous.as_deref(), &prior, limit);
        ranked
            .into_iter()
            .map(|completion| self.suffix(context.partial, &prefix, &completion.key, completion.id))
            .collect()
    }

    fn suffix(&self, partial: &str, prefix: &str, key: &str, id: Option<WordId>) -> String {
        let display = self.display(key, id);
        let source = if display.chars().count() == key.chars().count() {
            display.as_str()
        } else {
            key
        };
        let rest: String = source.chars().skip(prefix.chars().count()).collect();
        if is_shouting(partial) {
            self.shout(key, &rest)
        } else {
            rest
        }
    }

    fn next_word(&self, ids: ContextIds, min_probability: f64) -> Option<(WordId, f64)> {
        let bigram = self.bigram(ids)?;
        let trigram = self.trigram(ids);
        let pool = trigram.unwrap_or(bigram);
        let min_count = self.config.next_word_min_count;

        pool.ids()
            .filter(|&id| {
                id != BOS
                    && pool.count(id) >= min_count
                    && !self.suppressed.contains(self.model.key(id))
            })
            .map(|id| {
                let probability = match trigram {
                    Some(trigram) => 0.7 * trigram.probability(id) + 0.3 * bigram.probability(id),
                    None => bigram.probability(id),
                };
                (id, probability)
            })
            .filter(|&(_, probability)| probability >= min_probability)
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn extend_phrase(
        &self,
        text: &mut String,
        previous: Option<WordId>,
        last: Option<WordId>,
        mut words: Vec<String>,
        prior: &Prior,
        uppercase: bool,
    ) {
        let mut ids = ContextIds {
            first: previous,
            second: last,
        };
        let neural = prior.neural.first().map(|neural| neural.model.as_ref());
        for _ in 0..self.config.max_phrase_words {
            let Some((id, key, display)) = self.next_phrase_word(ids, &words, neural) else {
                break;
            };
            text.push(' ');
            if uppercase {
                text.push_str(&self.shout(&key, &display));
            } else {
                text.push_str(&display);
            }
            ids = ContextIds {
                first: ids.second,
                second: id,
            };
            words.push(key);
        }
    }

    fn next_phrase_word(
        &self,
        ids: ContextIds,
        words: &[String],
        neural: Option<&NextWordModel>,
    ) -> Option<(Option<WordId>, String, String)> {
        if let Some((next, _)) = self.next_word(ids, self.config.phrase_min_probability) {
            return Some((
                Some(next),
                self.model.key(next).to_owned(),
                self.model.display(next).to_owned(),
            ));
        }
        let model = neural?;
        let distribution = model.distribution(words);
        let (key, display) = self.neural_top(
            model,
            &distribution,
            self.config.neural_phrase_min_probability,
        )?;
        Some((self.model.id(&key), key, display))
    }
}

fn single_edits(chars: &[char], alphabet: &[char]) -> Vec<(String, f64)> {
    let collect = |letters: &[char]| letters.iter().collect::<String>();
    let mut edits = Vec::new();
    for index in 0..chars.len().saturating_sub(1) {
        if chars[index] != chars[index + 1] {
            let mut swapped = chars.to_vec();
            swapped.swap(index, index + 1);
            edits.push((collect(&swapped), TYPO_TRANSPOSITION_WEIGHT));
        }
    }
    for index in 0..chars.len() {
        let mut removed = chars.to_vec();
        removed.remove(index);
        edits.push((collect(&removed), TYPO_EDIT_WEIGHT));
        for &letter in alphabet.iter().filter(|&&letter| letter != chars[index]) {
            let mut replaced = chars.to_vec();
            replaced[index] = letter;
            edits.push((collect(&replaced), TYPO_EDIT_WEIGHT));
        }
    }
    for index in 0..=chars.len() {
        for &letter in alphabet {
            let mut inserted = chars.to_vec();
            inserted.insert(index, letter);
            edits.push((collect(&inserted), TYPO_EDIT_WEIGHT));
        }
    }
    edits
}

fn capitalize_with(word: &str, capital: Option<char>) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(_) if capital.is_some() => capital.into_iter().chain(chars).collect(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn is_shouting(partial: &str) -> bool {
    let letters: Vec<char> = partial.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase())
}

fn unreadable_copy_path(path: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let stem = path
        .file_stem()
        .map_or_else(|| "model".into(), |stem| stem.to_string_lossy());
    path.with_file_name(format!("{stem}.unreadable-{stamp}.bin"))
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

    fn bilingual() -> Predictor {
        crate::language::test_packs::install_azerbaijani();
        Predictor::new(PredictorConfig {
            base_dictionary: true,
            languages: vec![Language::ENGLISH, Language::AZERBAIJANI],
            ..PredictorConfig::default()
        })
    }

    #[test]
    fn completes_an_email_typed_twice_and_continues_after_its_symbols() {
        let predictor = trained(&[
            "reach me at mursal.h05@gmail.com today",
            "my mail is mursal.h05@gmail.com.",
        ]);
        assert_eq!(
            suggest(&predictor, "send it to murs").as_deref(),
            Some("al.h05@gmail.com")
        );
        assert_eq!(
            suggest(&predictor, "send it to mursal.h05@").as_deref(),
            Some("gmail.com")
        );
        assert_eq!(suggest(&predictor, "it ended.").as_deref(), None);
    }

    #[test]
    fn added_words_and_phrases_are_suggested_at_once() {
        let mut predictor = bilingual();
        predictor.forget("typing-suggestions");
        assert_eq!(predictor.add("@mursel05"), 1);
        assert_eq!(predictor.add("typing-suggestions"), 1);
        assert_eq!(predictor.add("best regards"), 2);
        assert_eq!(suggest(&predictor, "ping @murs").as_deref(), Some("el05"));
        assert_eq!(
            suggest(&predictor, "the typing-sug").as_deref(),
            Some("gestions")
        );
        assert_eq!(suggest(&predictor, "best ").as_deref(), Some("regards"));
        assert_eq!(predictor.add("4111 1111 1111 1111"), 0);
    }

    #[test]
    fn completes_azerbaijani_words_from_the_base_dictionary() {
        let predictor = bilingual();
        assert_eq!(
            suggest(&predictor, "Bu gün Azərbayc").as_deref(),
            Some("an")
        );
        assert_eq!(
            suggest(&predictor, "Bu layihə üçün təşəkk")
                .as_deref()
                .map(first_word),
            Some("ür")
        );
    }

    #[test]
    fn dotted_capital_i_completes_like_lowercase() {
        let predictor = bilingual();
        assert_eq!(
            suggest(&predictor, "Bu barədə İnformas")
                .as_deref()
                .map(first_word),
            suggest(&predictor, "Bu barədə informas")
                .as_deref()
                .map(first_word)
        );
        assert!(suggest(&predictor, "Bu barədə İnformas").is_some());
    }

    #[test]
    fn english_context_still_prefers_english_words() {
        let predictor = bilingual();
        assert_eq!(
            suggest(&predictor, "Can we schedule the meet")
                .as_deref()
                .map(first_word),
            Some("ing")
        );
    }

    #[test]
    fn corrects_one_typo_when_the_prefix_matches_nothing() {
        let predictor = bilingual();
        let corrected = predictor.suggest("Thanks for the informaiton").unwrap();
        assert_eq!(corrected.text, "information");
        assert_eq!(corrected.erase, 11);
        assert!(corrected.is_correction());
        assert_eq!(
            predictor.suggest("Becuase").map(|s| s.text).as_deref(),
            Some("Because")
        );
        assert_eq!(
            predictor
                .suggest("Bu gün Hörmətlu")
                .map(|s| s.text)
                .as_deref(),
            None
        );
        assert_eq!(
            predictor.suggest("hörmətlu").map(|s| s.text).as_deref(),
            Some("hörmətli")
        );
    }

    #[test]
    fn leaves_capitalized_words_mid_sentence_and_unknown_jargon_alone() {
        let predictor = bilingual();
        assert_eq!(predictor.suggest("Hi Mursa"), None);
        assert_eq!(predictor.suggest("deploy to kubernetes"), None);
        assert_eq!(predictor.suggest("the qwrt"), None);
    }

    #[test]
    fn typo_letters_come_from_the_configured_languages() {
        let current: BTreeSet<char> = "abcdefghijklmnopqrstuvwxyzçəğıöşü".chars().collect();
        let bilingual: BTreeSet<char> = bilingual().alphabet.into_iter().collect();
        assert_eq!(bilingual, current);
        let english: String = Predictor::default().alphabet.into_iter().collect();
        assert_eq!(english, "abcdefghijklmnopqrstuvwxyz");
    }

    #[test]
    fn typo_correction_can_be_turned_off() {
        let predictor = Predictor::new(PredictorConfig {
            base_dictionary: true,
            typo_correction: false,
            ..PredictorConfig::default()
        });
        assert_eq!(predictor.suggest("the meetign"), None);
    }

    #[test]
    fn forgotten_and_never_suggest_words_are_not_suggested() {
        let mut predictor = trained(&["development is fun"; 4]);
        assert_eq!(
            suggest(&predictor, "dev").as_deref().map(first_word),
            Some("elopment")
        );
        assert!(predictor.forget("Development"));
        assert_eq!(suggest(&predictor, "dev"), None);
        predictor.learn("development again");
        predictor.learn("development again");
        assert_eq!(suggest(&predictor, "dev"), None);

        let predictor = Predictor::new(PredictorConfig {
            base_dictionary: true,
            never_suggest: vec!["Information".to_owned()],
            ..PredictorConfig::default()
        });
        assert_ne!(
            predictor.suggest("Thanks for the informat").map(|s| s.text),
            Some("ion".to_owned())
        );
    }

    #[test]
    fn sentence_openers_are_predicted_and_capitalized() {
        let predictor = trained(&["thanks for that", "thanks again", "thanks a lot", "ok"]);
        assert_eq!(
            suggest(&predictor, "Got it. ").as_deref().map(first_word),
            Some("Thanks")
        );
        assert_eq!(suggest(&predictor, "Got it "), None);
        assert_eq!(suggest(&predictor, ""), None);
    }

    #[test]
    fn corrections_after_a_sentence_end_are_capitalized() {
        let predictor = bilingual();
        assert_eq!(
            predictor
                .suggest("Done. becuase")
                .map(|s| s.text)
                .as_deref(),
            Some("Because")
        );
        assert_eq!(
            predictor
                .suggest("Oldu. İnformasyia")
                .map(|s| s.text)
                .as_deref(),
            Some("İnformasiya")
        );
        assert_eq!(
            predictor.suggest("done becuase").map(|s| s.text).as_deref(),
            Some("because")
        );
    }

    #[test]
    fn alternatives_include_dictionary_words_after_a_learned_word_pair() {
        let mut predictor = with_dictionary();
        for _ in 0..5 {
            predictor.learn("check the schedule");
        }
        let alternatives = predictor.alternatives("the sch", 3);
        assert_eq!(alternatives.first().map(String::as_str), Some("edule"));
        assert_eq!(alternatives.len(), 3);
    }

    #[test]
    fn alternatives_rank_completions_best_first() {
        let predictor = trained(&[
            "report", "report", "report", "report", "repair", "repair", "replace", "replace",
            "replace",
        ]);
        assert_eq!(
            predictor.alternatives("the rep", 3),
            vec!["ort".to_owned(), "lace".to_owned(), "air".to_owned()]
        );
        assert_eq!(predictor.alternatives("the rep", 1), vec!["ort".to_owned()]);
        assert!(predictor.alternatives("the ", 3).is_empty());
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
    fn suggests_the_next_word_right_after_a_finished_word() {
        let predictor = trained(&["thank you very much"; 4]);
        assert_eq!(
            suggest(&predictor, "thank").as_deref(),
            Some(" you very much")
        );
    }

    #[test]
    fn finishes_the_word_or_starts_the_next_whichever_is_likelier() {
        let mostly_finished = trained(&[
            "report ready",
            "report ready",
            "report ready",
            "report ready",
            "reporting now",
        ]);
        assert_eq!(
            suggest(&mostly_finished, "report").as_deref(),
            Some(" ready")
        );
        let mostly_longer = trained(&[
            "report ready",
            "report ready",
            "reporting now",
            "reporting now",
            "reporting now",
            "reporting now",
        ]);
        assert_eq!(
            suggest(&mostly_longer, "report").as_deref(),
            Some("ing now")
        );
    }

    #[test]
    fn completes_after_one_letter_only_when_the_word_is_clear() {
        let clear = trained(&["zebra crossing"; 3]);
        assert_eq!(suggest(&clear, "z").as_deref(), Some("ebra crossing"));
        let ambiguous = trained(&["apple", "apple", "avocado", "avocado", "apricot", "apricot"]);
        assert_eq!(suggest(&ambiguous, "a"), None);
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
    fn shouting_follows_the_capital_letters_of_the_language() {
        let predictor = bilingual();
        assert_eq!(
            suggest(&predictor, "BU BARƏDƏ İNFORMAS").as_deref(),
            Some("İYA")
        );
        assert_eq!(
            suggest(&predictor, "Oldu. İNFORMASYİA").as_deref(),
            Some("İNFORMASİYA")
        );
        assert_eq!(
            suggest(&predictor, "Thanks for the INFORMAT").as_deref(),
            Some("ION")
        );
    }

    #[test]
    fn capital_i_is_read_with_the_lowercase_letter_of_the_language() {
        let mut predictor = bilingual();
        predictor.learn("qızılgül qızılgül");
        assert_eq!(suggest(&predictor, "QIZILG").as_deref(), Some("ÜL"));
        assert_eq!(
            predictor.fold_typed("QIZ", &predictor.dictionary.mix(&[])),
            "qız"
        );
        assert_eq!(
            predictor.fold_typed("INFORMAT", &predictor.dictionary.mix(&[])),
            "informat"
        );
        assert_eq!(
            predictor.fold_typed("IN", &predictor.dictionary.mix(&["thank", "you", "very"])),
            "in"
        );
        assert_eq!(
            Predictor::default().fold_typed("QIZ", &Predictor::default().dictionary.mix(&[])),
            "qiz"
        );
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

    struct Xor;

    impl Sealer for Xor {
        fn seal(&self, plain: Vec<u8>) -> io::Result<Vec<u8>> {
            Ok(plain.into_iter().map(|byte| byte ^ 0x5a).collect())
        }

        fn open(&self, stored: Vec<u8>) -> io::Result<Vec<u8>> {
            self.seal(stored)
        }
    }

    #[test]
    fn saves_and_loads_through_a_sealer() {
        let predictor = trained(&["persistence works"; 3]);
        let path =
            std::env::temp_dir().join(format!("predictor-sealed-{}.bin", std::process::id()));
        predictor.save(&path, &Xor).unwrap();
        let stored = std::fs::read(&path).unwrap();
        assert!(!stored.windows(11).any(|window| window == b"persistence"));
        let restored = Predictor::load(&path, PredictorConfig::default(), &Xor).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(suggest(&restored, "persi"), Some("stence works".into()));
    }

    #[test]
    fn saves_and_loads() {
        let predictor = trained(&["persistence works"; 3]);
        let path = std::env::temp_dir().join(format!("predictor-test-{}.bin", std::process::id()));
        predictor.save(&path, &Plain).unwrap();
        let restored = Predictor::load(&path, PredictorConfig::default(), &Plain).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(suggest(&restored, "persi"), Some("stence works".into()));
    }

    #[test]
    fn moves_a_corrupt_model_aside_and_starts_fresh() {
        let folder = std::env::temp_dir().join(format!("predictor-recover-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("model.bin");
        std::fs::write(&path, [0xff; 32]).unwrap();
        assert!(matches!(
            Predictor::load(&path, PredictorConfig::default(), &Plain),
            Err(PersistError::Codec(_))
        ));
        let (predictor, aside) =
            Predictor::load_or_recover(&path, PredictorConfig::default(), &Plain).unwrap();
        let aside = aside.expect("the corrupt file is kept for the user");
        assert_eq!(predictor.model().vocabulary_size(), 0);
        assert!(!path.exists());
        assert_eq!(std::fs::read(&aside).unwrap(), vec![0xff; 32]);

        let (_, untouched) =
            Predictor::load_or_recover(&path, PredictorConfig::default(), &Plain).unwrap();
        assert!(untouched.is_none());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn moves_a_model_that_cannot_be_decrypted_aside() {
        struct Refuses;
        impl Sealer for Refuses {
            fn seal(&self, plain: Vec<u8>) -> io::Result<Vec<u8>> {
                Ok(plain)
            }
            fn open(&self, _: Vec<u8>) -> io::Result<Vec<u8>> {
                Err(io::Error::other("wrong user"))
            }
        }
        let folder = std::env::temp_dir().join(format!("predictor-unseal-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("model.bin");
        trained(&["kept words"; 3]).save(&path, &Plain).unwrap();
        let (_, aside) =
            Predictor::load_or_recover(&path, PredictorConfig::default(), &Refuses).unwrap();
        let aside = aside.unwrap();
        let restored = Predictor::load(&aside, PredictorConfig::default(), &Plain).unwrap();
        assert!(restored.model().vocabulary_size() > 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn with_dictionary() -> Predictor {
        Predictor::new(PredictorConfig {
            base_dictionary: true,
            ..PredictorConfig::default()
        })
    }

    #[test]
    fn base_dictionary_completes_common_words_without_training() {
        let predictor = with_dictionary();
        assert_eq!(suggest(&predictor, "see you tomor"), Some("row".into()));
        assert_eq!(suggest(&predictor, "Plea"), Some("se".into()));
        assert!(matches!(
            suggest(&predictor, "because we discu").as_deref(),
            Some("ss" | "ssed")
        ));
    }

    #[test]
    fn next_word_model_predicts_from_the_whole_sentence() {
        let predictor = with_dictionary();
        assert_eq!(
            suggest(&predictor, "Thank ").as_deref().map(first_word),
            Some("you")
        );
        let without = Predictor::new(PredictorConfig {
            base_dictionary: true,
            neural: false,
            ..PredictorConfig::default()
        });
        assert_eq!(suggest(&without, "Thank "), None);
    }

    #[test]
    fn built_in_next_word_model_extends_completions_into_phrases() {
        let predictor = with_dictionary();
        assert_eq!(suggest(&predictor, "My na").as_deref(), Some("me is"));
        assert_eq!(
            suggest(&predictor, "I am looking forw").as_deref(),
            Some("ard to")
        );
    }

    #[test]
    fn phrase_words_need_high_confidence_and_can_be_turned_off() {
        let strict = Predictor::new(PredictorConfig {
            base_dictionary: true,
            neural_phrase_min_probability: 0.99,
            ..PredictorConfig::default()
        });
        assert_eq!(suggest(&strict, "My na").as_deref(), Some("me"));
        let single = Predictor::new(PredictorConfig {
            base_dictionary: true,
            max_phrase_words: 0,
            ..PredictorConfig::default()
        });
        assert_eq!(
            suggest(&single, "I am looking forw").as_deref(),
            Some("ard")
        );
    }

    #[test]
    fn learned_phrases_continue_after_dictionary_words() {
        let mut predictor = with_dictionary();
        for _ in 0..4 {
            predictor.learn("the quarterly report deadline");
        }
        assert_eq!(
            suggest(&predictor, "send the quarter").as_deref(),
            Some("ly report deadline")
        );
    }

    #[test]
    fn personal_words_win_over_dictionary() {
        let mut predictor = with_dictionary();
        for _ in 0..3 {
            predictor.learn("Haxverdiyev ships typing suggestions");
        }
        assert_eq!(
            suggest(&predictor, "Haxv"),
            Some("erdiyev ships typing suggestions".into())
        );
        for _ in 0..4 {
            predictor.learn("the schedule moved. the schedule moved");
        }
        assert_eq!(
            suggest(&predictor, "the sch").as_deref().map(first_word),
            Some("edule")
        );
    }

    #[test]
    fn a_few_personal_sightings_do_not_override_common_words() {
        let mut predictor = with_dictionary();
        predictor.learn("tomography scan. tomography report. tomography results");
        predictor.learn(&"filler words here ".repeat(600));
        assert_eq!(
            suggest(&predictor, "see you tomo")
                .as_deref()
                .map(first_word),
            Some("rrow")
        );
    }

    #[test]
    fn dictionary_can_be_disabled() {
        let predictor = Predictor::default();
        assert_eq!(suggest(&predictor, "see you tomor"), None);
    }

    fn first_word(text: &str) -> &str {
        text.split(' ').next().unwrap_or(text)
    }
}
