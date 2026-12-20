use crate::tokenize::fold_case;
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::tokenize::{Token, has_connector, tokenize};

pub type WordId = u32;

pub const BOS: WordId = 0;

const MAX_WORD_CHARS: usize = 40;
const MAX_COMPOUND_CHARS: usize = 64;
const MAX_DIGITS_PER_WORD: usize = 2;
const MAX_DIGIT_RUN: usize = 5;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Successors {
    total: u32,
    next: HashMap<WordId, u32>,
}

impl Successors {
    fn add(&mut self, id: WordId) {
        self.add_times(id, 1);
    }

    fn add_times(&mut self, id: WordId, times: u32) {
        self.total = self.total.saturating_add(times);
        let count = self.next.entry(id).or_default();
        *count = count.saturating_add(times);
    }

    pub fn count(&self, id: WordId) -> u32 {
        self.next.get(&id).copied().unwrap_or(0)
    }

    pub fn probability(&self, id: WordId) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        f64::from(self.count(id)) / f64::from(self.total)
    }

    pub fn ids(&self) -> impl Iterator<Item = WordId> + '_ {
        self.next.keys().copied()
    }

    fn retain_at_least(&mut self, min_count: u32) {
        self.next.retain(|_, count| *count >= min_count);
        self.total = self
            .next
            .values()
            .fold(0u32, |total, count| total.saturating_add(*count));
    }

    fn remove(&mut self, id: WordId) {
        if let Some(count) = self.next.remove(&id) {
            self.total = self.total.saturating_sub(count);
        }
    }

    fn is_empty(&self) -> bool {
        self.next.is_empty()
    }

    fn len(&self) -> usize {
        self.next.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Word {
    key: String,
    count: u32,
    forms: Vec<(String, u32)>,
}

impl Word {
    fn new(key: String) -> Self {
        Self {
            key,
            count: 0,
            forms: Vec::new(),
        }
    }

    fn record_form(&mut self, form: &str) {
        match self.forms.iter_mut().find(|(existing, _)| existing == form) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => self.forms.push((form.to_owned(), 1)),
        }
    }

    fn display(&self) -> &str {
        self.forms
            .iter()
            .max_by_key(|(_, count)| *count)
            .map_or(self.key.as_str(), |(form, _)| form.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    words: Vec<Word>,
    total: u64,
    bigrams: HashMap<WordId, Successors>,
    trigrams: HashMap<(WordId, WordId), Successors>,
    #[serde(skip)]
    index: BTreeMap<String, WordId>,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            words: vec![Word::new(String::new())],
            total: 0,
            bigrams: HashMap::new(),
            trigrams: HashMap::new(),
            index: BTreeMap::new(),
        }
    }

    pub fn learn(&mut self, text: &str) {
        self.learn_tokens([BOS, BOS], text);
    }

    pub fn learn_after(&mut self, context: &str, text: &str) {
        let initial = self.context_state(context);
        self.learn_tokens(initial, text);
    }

    fn context_state(&mut self, context: &str) -> [WordId; 2] {
        let mut state = [BOS, BOS];
        for token in tokenize(context) {
            match token {
                Token::Word(word) if is_learnable(word) => {
                    state = [state[1], self.intern(word)];
                }
                Token::Word(_) | Token::Boundary => state = [BOS, BOS],
            }
        }
        state
    }

    fn learn_tokens(&mut self, initial: [WordId; 2], text: &str) {
        let mut context = initial;
        for token in tokenize(text) {
            let Token::Word(word) = token else {
                context = [BOS, BOS];
                continue;
            };
            if !is_learnable(word) {
                context = [BOS, BOS];
                continue;
            }
            let sentence_start = context[1] == BOS;
            let id = self.observe_word(word, sentence_start, 1);
            self.bigrams.entry(context[1]).or_default().add(id);
            self.trigrams
                .entry((context[0], context[1]))
                .or_default()
                .add(id);
            context = [context[1], id];
        }
    }

    fn intern(&mut self, word: &str) -> WordId {
        let key = fold_case(word);
        if let Some(&id) = self.index.get(&key) {
            return id;
        }
        let id = WordId::try_from(self.words.len()).unwrap_or(WordId::MAX);
        self.words.push(Word::new(key.clone()));
        self.index.insert(key, id);
        id
    }

    fn observe_word(&mut self, word: &str, sentence_start: bool, times: u32) -> WordId {
        let id = self.intern(word);
        let entry = &mut self.words[id as usize];
        entry.count = entry.count.saturating_add(times);
        if !sentence_start || entry.forms.is_empty() || !is_title_case(word) {
            entry.record_form(word);
        }
        self.total = self.total.saturating_add(u64::from(times));
        id
    }

    pub fn add_phrase(&mut self, text: &str, times: u32) -> usize {
        let mut added = 0;
        let mut context: [Option<WordId>; 2] = [None, None];
        for token in tokenize(text) {
            let word = match token {
                Token::Word(word) if is_learnable(word) => word,
                Token::Word(_) | Token::Boundary => {
                    context = [None, None];
                    continue;
                }
            };
            let id = self.observe_word(word, false, times);
            if let Some(previous) = context[1] {
                self.bigrams
                    .entry(previous)
                    .or_default()
                    .add_times(id, times);
                if let Some(first) = context[0] {
                    self.trigrams
                        .entry((first, previous))
                        .or_default()
                        .add_times(id, times);
                }
            }
            context = [context[1], Some(id)];
            added += 1;
        }
        added
    }

    pub fn id(&self, word: &str) -> Option<WordId> {
        self.index.get(&fold_case(word)).copied()
    }

    pub fn key(&self, id: WordId) -> &str {
        &self.words[id as usize].key
    }

    pub fn display(&self, id: WordId) -> &str {
        self.words[id as usize].display()
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn has_forms(&self, id: WordId) -> bool {
        self.words
            .get(id as usize)
            .is_some_and(|word| !word.forms.is_empty())
    }

    pub fn count(&self, id: WordId) -> u32 {
        self.words.get(id as usize).map_or(0, |word| word.count)
    }

    pub fn unigram_probability(&self, id: WordId) -> f64 {
        if self.total == 0 || id == BOS {
            return 0.0;
        }
        f64::from(self.count(id)) / self.total as f64
    }

    pub fn bigram(&self, previous: WordId) -> Option<&Successors> {
        self.bigrams.get(&previous)
    }

    pub fn trigram(&self, first: WordId, second: WordId) -> Option<&Successors> {
        self.trigrams.get(&(first, second))
    }

    pub fn completions<'a>(&'a self, prefix_lower: &'a str) -> impl Iterator<Item = WordId> + 'a {
        self.index
            .range::<str, _>((
                std::ops::Bound::Included(prefix_lower),
                std::ops::Bound::Unbounded,
            ))
            .take_while(move |(key, _)| key.starts_with(prefix_lower))
            .map(|(_, &id)| id)
    }

    pub fn vocabulary_size(&self) -> usize {
        self.words.len() - 1
    }

    pub fn ngram_entries(&self) -> usize {
        self.bigrams.values().map(Successors::len).sum::<usize>()
            + self.trigrams.values().map(Successors::len).sum::<usize>()
    }

    pub fn prune(&mut self, min_count: u32) {
        for successors in self.bigrams.values_mut() {
            successors.retain_at_least(min_count);
        }
        self.bigrams.retain(|_, successors| !successors.is_empty());
        for successors in self.trigrams.values_mut() {
            successors.retain_at_least(min_count);
        }
        self.trigrams.retain(|_, successors| !successors.is_empty());
    }

    pub fn forget(&mut self, word: &str) -> bool {
        let Some(id) = self.id(word) else {
            return false;
        };
        let entry = &mut self.words[id as usize];
        let had_data = entry.count > 0;
        self.total = self.total.saturating_sub(u64::from(entry.count));
        entry.count = 0;
        entry.forms.clear();
        self.bigrams.remove(&id);
        self.trigrams
            .retain(|&(first, second), _| first != id && second != id);
        for successors in self.bigrams.values_mut().chain(self.trigrams.values_mut()) {
            successors.remove(id);
        }
        self.bigrams.retain(|_, successors| !successors.is_empty());
        self.trigrams.retain(|_, successors| !successors.is_empty());
        had_data
    }

    pub fn words_by_count(&self) -> Vec<(&str, u32)> {
        let mut words: Vec<(&str, u32)> = self
            .words
            .iter()
            .skip(1)
            .filter(|word| word.count > 0)
            .map(|word| (word.display(), word.count))
            .collect();
        words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        words
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_stdvec(self)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, postcard::Error> {
        let mut model: Self = postcard::from_bytes(bytes)?;
        if model.words.is_empty() {
            model.words.push(Word::new(String::new()));
        }
        if !model.ngram_ids_are_known() {
            return Err(postcard::Error::DeserializeBadEncoding);
        }
        model.index = model
            .words
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(id, word)| Some((word.key.clone(), WordId::try_from(id).ok()?)))
            .collect();
        Ok(model)
    }

    fn ngram_ids_are_known(&self) -> bool {
        let known = |id: &WordId| (*id as usize) < self.words.len();
        let bigrams = self
            .bigrams
            .iter()
            .all(|(id, successors)| known(id) && successors.next.keys().all(known));
        let trigrams = self.trigrams.iter().all(|((first, second), successors)| {
            known(first) && known(second) && successors.next.keys().all(known)
        });
        bigrams && trigrams
    }
}

fn is_learnable(word: &str) -> bool {
    let chars = word.chars().count();
    if !word.chars().any(char::is_alphabetic) {
        return false;
    }
    if has_connector(word) {
        return chars <= MAX_COMPOUND_CHARS && longest_digit_run(word) <= MAX_DIGIT_RUN;
    }
    let digits = word.chars().filter(char::is_ascii_digit).count();
    chars <= MAX_WORD_CHARS && digits <= MAX_DIGITS_PER_WORD
}

fn longest_digit_run(word: &str) -> usize {
    word.split(|c: char| !c.is_ascii_digit())
        .map(str::len)
        .max()
        .unwrap_or(0)
}

fn is_title_case(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(char::is_uppercase) && chars.all(|c| !c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_counts_and_ngrams() {
        let mut model = Model::new();
        model.learn("see you soon. see you later");
        let see = model.id("see").unwrap();
        let you = model.id("you").unwrap();
        let soon = model.id("soon").unwrap();
        assert_eq!(model.count(see), 2);
        assert_eq!(model.bigram(see).unwrap().count(you), 2);
        assert_eq!(model.trigram(see, you).unwrap().count(soon), 1);
        assert_eq!(model.trigram(BOS, BOS).unwrap().count(see), 2);
    }

    #[test]
    fn skips_numbers_and_long_tokens() {
        let mut model = Model::new();
        model.learn("card 4111111111111111 and mp3 and 2024");
        assert!(model.id("4111111111111111").is_none());
        assert!(model.id("2024").is_none());
        assert!(model.id("mp3").is_some());
    }

    #[test]
    fn learns_emails_links_and_versions_but_not_long_numbers() {
        let mut model = Model::new();
        model.learn(
            "mail Mursal.Test05@gmail.com or see github.com/mursel05/typing-suggestions for v0.2.0. \
             IBAN AZ21NABZ00000000137010001944 card 4111-1111-1111-1111 code 482913 at x.y123456z",
        );
        for word in [
            "mursal.test05@gmail.com",
            "github.com/mursel05/typing-suggestions",
            "v0.2.0",
        ] {
            assert!(model.id(word).is_some(), "{word} should be learned");
        }
        assert_eq!(
            model.display(model.id("mursal.test05@gmail.com").unwrap()),
            "Mursal.Test05@gmail.com"
        );
        for word in [
            "az21nabz00000000137010001944",
            "4111-1111-1111-1111",
            "482913",
            "x.y123456z",
            "gmail",
        ] {
            assert!(model.id(word).is_none(), "{word} should not be learned");
        }
    }

    #[test]
    fn add_phrase_counts_words_and_links_them_without_sentence_context() {
        let mut model = Model::new();
        assert_eq!(model.add_phrase("best regards", 3), 2);
        let best = model.id("best").unwrap();
        let regards = model.id("regards").unwrap();
        assert_eq!(model.count(best), 3);
        assert_eq!(model.bigram(best).unwrap().count(regards), 3);
        assert!(model.bigram(BOS).is_none());
        assert_eq!(model.add_phrase("482913", 3), 0);
    }

    #[test]
    fn keeps_mid_sentence_casing() {
        let mut model = Model::new();
        model.learn("The repo is on GitHub. Push to GitHub now. The end");
        let the = model.id("the").unwrap();
        let github = model.id("github").unwrap();
        assert_eq!(model.display(github), "GitHub");
        assert_eq!(model.display(the), "The");
        model.learn("in the end");
        model.learn("in the box");
        assert_eq!(model.display(the), "the");
    }

    #[test]
    fn completions_scan_prefix_range() {
        let mut model = Model::new();
        model.learn("hello help helmet world");
        let mut keys: Vec<&str> = model.completions("hel").map(|id| model.key(id)).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["hello", "helmet", "help"]);
    }

    #[test]
    fn roundtrips_through_bytes() {
        let mut model = Model::new();
        model.learn("one two three. one two four");
        let restored = Model::from_bytes(&model.to_bytes().unwrap()).unwrap();
        let one = restored.id("one").unwrap();
        let two = restored.id("two").unwrap();
        assert_eq!(restored.bigram(one).unwrap().count(two), 2);
        assert_eq!(restored.vocabulary_size(), 4);
    }

    #[test]
    fn learn_after_uses_context_without_counting_it() {
        let mut model = Model::new();
        model.learn_after("I like green", " tea a lot");
        let green = model.id("green").unwrap();
        let tea = model.id("tea").unwrap();
        let like = model.id("like").unwrap();
        assert_eq!(model.count(green), 0);
        assert_eq!(model.count(tea), 1);
        assert_eq!(model.bigram(green).unwrap().count(tea), 1);
        assert_eq!(model.trigram(like, green).unwrap().count(tea), 1);
    }

    #[test]
    fn learn_after_sentence_end_starts_fresh() {
        let mut model = Model::new();
        model.learn_after("Done.", " Next one");
        let next = model.id("next").unwrap();
        assert_eq!(model.trigram(BOS, BOS).unwrap().count(next), 1);
    }

    #[test]
    fn forget_removes_a_word_and_its_ngrams() {
        let mut model = Model::new();
        model.learn("see you soon. see you later. secret plan here");
        assert!(model.forget("Secret"));
        let secret = model.id("secret").unwrap();
        let plan = model.id("plan").unwrap();
        assert_eq!(model.count(secret), 0);
        assert!(model.bigram(secret).is_none());
        assert_eq!(model.trigram(BOS, BOS).unwrap().count(secret), 0);
        assert_eq!(model.bigram(BOS).unwrap().count(secret), 0);
        assert!(model.trigram(secret, plan).is_none());
        assert_eq!(model.total(), 8);
        assert!(!model.forget("secret"));
        assert!(!model.forget("unknown"));
        assert!(
            model
                .words_by_count()
                .iter()
                .all(|(word, _)| *word != "secret")
        );
        assert_eq!(model.words_by_count()[0], ("see", 2));
    }

    fn corrupt_copy(model: &Model, edit: impl FnOnce(&mut Model)) -> Vec<u8> {
        let mut copy = model.clone();
        edit(&mut copy);
        copy.to_bytes().unwrap()
    }

    #[test]
    fn rejects_models_whose_ngrams_point_past_the_vocabulary() {
        let mut model = Model::new();
        model.learn("one two three");
        let one = model.id("one").unwrap();
        let past = WordId::try_from(model.words.len()).unwrap();
        let dangling_successor = corrupt_copy(&model, |copy| {
            copy.bigrams.entry(one).or_default().add(past);
        });
        let dangling_bigram = corrupt_copy(&model, |copy| {
            copy.bigrams.entry(past).or_default().add(one);
        });
        let dangling_trigram = corrupt_copy(&model, |copy| {
            copy.trigrams.entry((one, past)).or_default().add(one);
        });
        for bytes in [dangling_successor, dangling_bigram, dangling_trigram] {
            assert!(Model::from_bytes(&bytes).is_err());
        }
    }

    #[test]
    fn never_panics_on_truncated_or_garbage_model_bytes() {
        let mut model = Model::new();
        model.learn("see you soon. see you later. mail me at a.b@example.com");
        let bytes = model.to_bytes().unwrap();
        for end in 0..bytes.len() {
            let _ = Model::from_bytes(&bytes[..end]);
        }
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..2000 {
            let mut mutated = bytes.clone();
            for _ in 0..1 + next() % 4 {
                let index = (next() as usize) % mutated.len();
                mutated[index] = next() as u8;
            }
            if let Ok(restored) = Model::from_bytes(&mutated) {
                for id in restored.completions("") {
                    let _ = restored.display(id);
                }
                let _ = restored.words_by_count();
            }
        }
        for length in [1usize, 7, 64, 4096] {
            let noise: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            let _ = Model::from_bytes(&noise);
        }
        assert!(Model::from_bytes(&[0xff; 16]).is_err());
    }

    #[test]
    fn prune_drops_rare_ngrams() {
        let mut model = Model::new();
        model.learn("a b. a b. a c");
        model.prune(2);
        let a = model.id("a").unwrap();
        let b = model.id("b").unwrap();
        let c = model.id("c").unwrap();
        assert_eq!(model.bigram(a).unwrap().count(b), 2);
        assert_eq!(model.bigram(a).unwrap().count(c), 0);
    }
}
