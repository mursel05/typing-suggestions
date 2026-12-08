use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::OnceLock;

const ENGLISH: &str = include_str!("../data/en_30k.txt");

#[derive(Debug, Default)]
pub struct Lexicon {
    probabilities: BTreeMap<String, f64>,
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
            .map(|(word, count)| (word.to_lowercase(), count as f64 / total as f64))
            .collect();
        Self { probabilities }
    }

    pub fn english() -> &'static Self {
        static ENGLISH_LEXICON: OnceLock<Lexicon> = OnceLock::new();
        ENGLISH_LEXICON.get_or_init(|| Self::parse(ENGLISH))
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
    fn completions_follow_prefix() {
        let lexicon = Lexicon::parse("hello 10\nhelp 5\nworld 3\n");
        let mut words: Vec<&str> = lexicon.completions("hel").collect();
        words.sort_unstable();
        assert_eq!(words, vec!["hello", "help"]);
        assert!((lexicon.probability("hello") - 10.0 / 18.0).abs() < 1e-9);
    }

    #[test]
    fn capitalizes_english_i() {
        assert_eq!(display_form("i"), "I");
        assert_eq!(display_form("i'm"), "I'm");
        assert_eq!(display_form("it"), "it");
    }
}
