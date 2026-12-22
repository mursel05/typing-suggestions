use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

const ENGLISH: &str = include_str!("../data/en_rules.txt");

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rules {
    alphabet: BTreeSet<char>,
    uppercase: HashMap<char, char>,
}

impl Rules {
    pub fn parse(source: &str) -> Self {
        let mut rules = Self::default();
        for line in source.lines() {
            let mut fields = line.split_whitespace();
            match (fields.next(), fields.next(), fields.next()) {
                (Some("alphabet"), Some(letters), None) => rules.alphabet.extend(letters.chars()),
                (Some("uppercase"), Some(lower), Some(upper)) => {
                    if let (Some(lower), Some(upper)) = (single_char(lower), single_char(upper)) {
                        rules.uppercase.insert(lower, upper);
                    }
                }
                _ => {}
            }
        }
        rules
    }

    pub fn english() -> Arc<Self> {
        static ENGLISH_RULES: LazyLock<Arc<Rules>> =
            LazyLock::new(|| Arc::new(Rules::parse(ENGLISH)));
        Arc::clone(&ENGLISH_RULES)
    }

    pub fn alphabet(&self) -> impl Iterator<Item = char> + '_ {
        self.alphabet.iter().copied()
    }

    pub fn changes_casing(&self) -> bool {
        !self.uppercase.is_empty()
    }

    pub fn uppercase(&self, letter: char) -> Option<char> {
        self.uppercase.get(&letter).copied()
    }
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_alphabet_and_capital_letters() {
        let rules = Rules::parse("alphabet abə\r\nuppercase i İ\r\n");
        assert_eq!(rules.alphabet().collect::<Vec<_>>(), ['a', 'b', 'ə']);
        assert_eq!(rules.uppercase('i'), Some('İ'));
        assert_eq!(rules.uppercase('a'), None);
    }

    #[test]
    fn unknown_and_malformed_lines_are_ignored() {
        let rules = Rules::parse("vowels aeiou\nuppercase ij IJ\nalphabet\n\n");
        assert_eq!(rules, Rules::default());
    }
}
