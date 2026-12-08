use crate::tokenize::fold_case;
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::sync::OnceLock;

const ENGLISH: &str = include_str!("../data/en_30k.txt");
const ENGLISH_BIGRAMS: &str = include_str!("../data/en_bigrams.txt");
const AZERBAIJANI: &str = include_str!("../data/az_30k.txt");

#[derive(Debug, Default)]
struct Followers {
    total: u64,
    next: HashMap<String, u64>,
}

const BIGRAM_WEIGHT: f64 = 0.7;

#[derive(Debug, Default)]
pub struct Lexicon {
    probabilities: BTreeMap<String, f64>,
    followers: HashMap<String, Followers>,
}

impl Lexicon {
    pub fn parse(source: &str) -> Self {
        let entries: Vec<(&str, u64)> = source
            .lines()
            .filter_map(|line| {
                let (word, count) = line.split_once(' ')?;
                Some((word, count.trim().parse().ok()?))
            })
            .collect();
        let total: u64 = entries.iter().map(|(_, count)| count).sum();
        if total == 0 {
            return Self::default();
        }
        let probabilities = entries
            .into_iter()
            .map(|(word, count)| (fold_case(word), count as f64 / total as f64))
            .collect();
        Self {
            probabilities,
            followers: HashMap::new(),
        }
    }

    pub fn with_bigrams(mut self, source: &str) -> Self {
        for line in source.lines() {
            let mut fields = line.split(' ');
            let (Some(previous), Some(next), Some(count)) =
                (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let Ok(count) = count.trim().parse::<u64>() else {
                continue;
            };
            let followers = self.followers.entry(fold_case(previous)).or_default();
            followers.total += count;
            *followers.next.entry(fold_case(next)).or_default() += count;
        }
        self
    }

    pub fn conditional(&self, previous: Option<&str>, key: &str) -> f64 {
        let unigram = self.probability(key);
        let Some(followers) = previous.and_then(|previous| self.followers.get(previous)) else {
            return unigram;
        };
        let Some(&count) = followers.next.get(key) else {
            return unigram;
        };
        let bigram = count as f64 / followers.total as f64;
        unigram.max(BIGRAM_WEIGHT * bigram + (1.0 - BIGRAM_WEIGHT) * unigram)
    }

    pub fn followers<'a>(&'a self, previous: &str) -> impl Iterator<Item = &'a str> + 'a {
        self.followers
            .get(previous)
            .into_iter()
            .flat_map(|followers| followers.next.keys().map(String::as_str))
    }

    pub fn english() -> &'static Self {
        static ENGLISH_LEXICON: OnceLock<Lexicon> = OnceLock::new();
        ENGLISH_LEXICON.get_or_init(|| Self::parse(ENGLISH).with_bigrams(ENGLISH_BIGRAMS))
    }

    pub fn azerbaijani() -> &'static Self {
        static AZERBAIJANI_LEXICON: OnceLock<Lexicon> = OnceLock::new();
        AZERBAIJANI_LEXICON.get_or_init(|| Self::parse(AZERBAIJANI))
    }

    pub fn probability(&self, key: &str) -> f64 {
        self.probabilities.get(key).copied().unwrap_or(0.0)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.probabilities.contains_key(key)
    }

    pub fn completions<'a>(&'a self, prefix_lower: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.probabilities
            .range::<str, _>((Bound::Included(prefix_lower), Bound::Unbounded))
            .take_while(move |(key, _)| key.starts_with(prefix_lower))
            .map(|(key, _)| key.as_str())
    }

    pub fn len(&self) -> usize {
        self.probabilities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.probabilities.is_empty()
    }
}

pub fn display_form(key: &str) -> String {
    match key.split_once('\'') {
        Some(("i", rest)) => format!("I'{rest}"),
        None if key == "i" => "I".to_owned(),
        _ => key.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_lexicon_loads_common_words() {
        let lexicon = Lexicon::english();
        assert!(lexicon.len() >= 25_000);
        assert!(lexicon.probability("the") > lexicon.probability("because"));
        assert!(lexicon.contains("tomorrow"));
    }

    #[test]
    fn azerbaijani_lexicon_loads_common_words() {
        let lexicon = Lexicon::azerbaijani();
        assert!(lexicon.len() >= 25_000);
        assert!(lexicon.probability("və") > lexicon.probability("azərbaycan"));
        assert!(lexicon.contains("üçün"));
        assert!(!lexicon.contains("the"));
    }

    #[test]
    fn completions_follow_prefix() {
        let lexicon = Lexicon::parse("hello 10\nhelp 5\nworld 3\n");
        let mut words: Vec<&str> = lexicon.completions("hel").collect();
        words.sort_unstable();
        assert_eq!(words, vec!["hello", "help"]);
        assert!((lexicon.probability("hello") - 10.0 / 18.0).abs() < 1e-9);
    }

    #[test]
    fn bigrams_condition_on_previous_word() {
        let lexicon = Lexicon::parse("regarding 50\nregards 10\nhappened 40\nhappy 20\n")
            .with_bigrams("kind regards 9\nkind of 1\nbe happy 5\n");
        assert!(
            lexicon.conditional(Some("kind"), "regards")
                > lexicon.conditional(Some("kind"), "regarding")
        );
        assert!(lexicon.conditional(None, "regarding") > lexicon.conditional(None, "regards"));
        assert!(
            lexicon.conditional(Some("be"), "happy") > lexicon.conditional(Some("be"), "happened")
        );
        assert_eq!(lexicon.followers("kind").count(), 2);
    }

    #[test]
    fn words_missing_from_a_truncated_follower_list_keep_their_prior() {
        let lexicon = Lexicon::parse("tomorrow 30\nknow 50\nare 40\n")
            .with_bigrams("you know 90\nyou are 80\n");
        assert_eq!(
            lexicon.conditional(Some("you"), "tomorrow"),
            lexicon.probability("tomorrow")
        );
        assert!(lexicon.conditional(Some("you"), "know") >= lexicon.probability("know"));
    }

    #[test]
    fn capitalizes_english_i() {
        assert_eq!(display_form("i"), "I");
        assert_eq!(display_form("i'm"), "I'm");
        assert_eq!(display_form("it"), "it");
    }
}
