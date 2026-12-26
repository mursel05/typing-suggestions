#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<'a> {
    Word(&'a str),
    Boundary,
}

pub fn fold_case(word: &str) -> String {
    let lower = word.to_lowercase();
    if lower.contains('\u{307}') {
        lower.replace("i\u{307}", "i")
    } else {
        lower
    }
}

pub fn is_joiner(c: char) -> bool {
    matches!(c, '\'' | '’' | '-' | '_')
}

pub fn is_sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '\n' | '\r' | ';' | ':' | '…')
}

pub fn has_text_ahead_on_line(after_caret: &str) -> bool {
    after_caret
        .chars()
        .take_while(|&c| !is_line_break(c))
        .any(|c| !c.is_whitespace() && !is_zero_width(c))
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}')
}

fn is_zero_width(c: char) -> bool {
    matches!(c, '\u{200b}' | '\u{feff}')
}

const MAX_CONNECTOR_RUN: usize = 3;

pub fn is_connector(c: char) -> bool {
    is_joiner(c) || matches!(c, '.' | '@' | '/' | '\\' | ':' | '+' | '#' | '~')
}

pub fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || is_connector(c)
}

fn is_prefix_mark(c: char) -> bool {
    matches!(c, '@' | '#')
}

fn connector_run_end(chars: &[(usize, char)], from: usize) -> usize {
    chars[from..]
        .iter()
        .position(|&(_, c)| !is_connector(c))
        .map_or(chars.len(), |offset| from + offset)
}

fn joins_token(chars: &[(usize, char)], from: usize, in_word: bool) -> Option<usize> {
    let end = connector_run_end(chars, from);
    let next_is_word = chars.get(end).is_some_and(|&(_, c)| c.is_alphanumeric());
    let run = end - from;
    let joins = next_is_word
        && if in_word {
            run <= MAX_CONNECTOR_RUN
        } else {
            run == 1 && is_prefix_mark(chars[from].1)
        };
    joins.then_some(end)
}

pub fn tokenize(text: &str) -> Vec<Token<'_>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut position = 0;

    while position < chars.len() {
        let (index, c) = chars[position];
        if c.is_alphanumeric() {
            start.get_or_insert(index);
            position += 1;
            continue;
        }
        if is_connector(c)
            && let Some(end) = joins_token(&chars, position, start.is_some())
        {
            start.get_or_insert(index);
            position = end;
            continue;
        }
        if let Some(word_start) = start.take() {
            tokens.push(Token::Word(&text[word_start..index]));
        }
        if is_sentence_end(c) && tokens.last() != Some(&Token::Boundary) {
            tokens.push(Token::Boundary);
        }
        position += 1;
    }
    if let Some(word_start) = start {
        tokens.push(Token::Word(&text[word_start..]));
    }
    tokens
}

pub fn trailing_partial(before_caret: &str) -> &str {
    let run_start = before_caret
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_token_char(c))
        .last()
        .map_or(before_caret.len(), |(index, _)| index);
    let run = &before_caret[run_start..];
    let word_start = run.find(char::is_alphanumeric).unwrap_or(run.len());
    let leading = &run[..word_start];
    let keeps_mark = leading.chars().last().is_some_and(is_prefix_mark) && word_start < run.len();
    if keeps_mark {
        &run[word_start - 1..]
    } else {
        &run[word_start..]
    }
}

pub fn has_connector(word: &str) -> bool {
    word.chars().any(|c| is_connector(c) && !is_joiner(c))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Context<'a> {
    pub previous: Vec<&'a str>,
    pub partial: &'a str,
    pub after_sentence_end: bool,
}

pub fn split_context(before_caret: &str) -> Context<'_> {
    let partial = trailing_partial(before_caret);
    let head = &before_caret[..before_caret.len() - partial.len()];

    let mut previous = Vec::new();
    for token in tokenize(head).into_iter().rev() {
        match token {
            Token::Word(word) if previous.len() < 2 => previous.push(word),
            Token::Word(_) => break,
            Token::Boundary => break,
        }
    }
    let ends_sentence = head
        .chars()
        .rev()
        .find(|c| !c.is_whitespace() || *c == '\n')
        .is_some_and(is_sentence_end);
    if ends_sentence {
        previous.clear();
    }
    previous.reverse();
    Context {
        previous,
        partial,
        after_sentence_end: ends_sentence,
    }
}

pub fn sentence_words(text: &str) -> Vec<&str> {
    let mut words: Vec<&str> = tokenize(text)
        .into_iter()
        .rev()
        .map_while(|token| match token {
            Token::Word(word) => Some(word),
            Token::Boundary => None,
        })
        .collect();
    words.reverse();
    words
}

pub fn recent_words(text: &str, limit: usize) -> Vec<&str> {
    let mut words: Vec<&str> = tokenize(text)
        .into_iter()
        .rev()
        .filter_map(|token| match token {
            Token::Word(word) => Some(word),
            Token::Boundary => None,
        })
        .take(limit)
        .collect();
    words.reverse();
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_visible_text_on_the_same_line_counts_as_ahead_of_the_caret() {
        for after in [
            "times",
            " other words",
            ", ok",
            ".",
            ")",
            "  x\nnext",
            "\u{200b}a",
        ] {
            assert!(has_text_ahead_on_line(after), "{after:?}");
        }
        for after in [
            "",
            " ",
            "  \t",
            "\n",
            "\r\nnext",
            " \nnext",
            "\u{b}next",
            "\u{200b}",
        ] {
            assert!(!has_text_ahead_on_line(after), "{after:?}");
        }
    }

    #[test]
    fn marks_sentence_ends_and_collects_recent_words_across_them() {
        assert!(split_context("Done. ").after_sentence_end);
        assert!(split_context("Done. Ne").after_sentence_end);
        assert!(!split_context("Done now ").after_sentence_end);
        assert!(!split_context("").after_sentence_end);
        assert_eq!(
            recent_words("one two. three four fi", 4),
            vec!["two", "three", "four", "fi"]
        );
    }

    #[test]
    fn folds_dotted_capital_i_to_plain_i() {
        assert_eq!(fold_case("İmtahan"), "imtahan");
        assert_eq!(fold_case("İMTAHAN").chars().count(), 7);
        assert_eq!(fold_case("Hello"), "hello");
    }

    #[test]
    fn tokenizes_words_and_boundaries() {
        let tokens = tokenize("Hello, world. It's well-known!");
        assert_eq!(
            tokens,
            vec![
                Token::Word("Hello"),
                Token::Word("world"),
                Token::Boundary,
                Token::Word("It's"),
                Token::Word("well-known"),
                Token::Boundary,
            ]
        );
    }

    #[test]
    fn handles_unicode_letters() {
        let tokens = tokenize("Salam, necəsən? Çox gözəl");
        assert_eq!(
            tokens,
            vec![
                Token::Word("Salam"),
                Token::Word("necəsən"),
                Token::Boundary,
                Token::Word("Çox"),
                Token::Word("gözəl"),
            ]
        );
    }

    #[test]
    fn splits_context_with_partial_word() {
        let context = split_context("I want to go ho");
        assert_eq!(context.previous, vec!["to", "go"]);
        assert_eq!(context.partial, "ho");
    }

    #[test]
    fn splits_context_after_space() {
        let context = split_context("thank you ");
        assert_eq!(context.previous, vec!["thank", "you"]);
        assert_eq!(context.partial, "");
    }

    #[test]
    fn sentence_end_clears_context() {
        let context = split_context("Done. Th");
        assert!(context.previous.is_empty());
        assert_eq!(context.partial, "Th");
        assert!(split_context("Done. ").previous.is_empty());
    }

    #[test]
    fn keeps_emails_links_handles_and_versions_whole() {
        let tokens = tokenize(
            "Mail me at mursal.h@gmail.com. See https://github.com/mursel05, @mursel05 and v0.2.0!",
        );
        assert_eq!(
            tokens,
            vec![
                Token::Word("Mail"),
                Token::Word("me"),
                Token::Word("at"),
                Token::Word("mursal.h@gmail.com"),
                Token::Boundary,
                Token::Word("See"),
                Token::Word("https://github.com/mursel05"),
                Token::Word("@mursel05"),
                Token::Word("and"),
                Token::Word("v0.2.0"),
                Token::Boundary,
            ]
        );
    }

    #[test]
    fn trims_symbols_that_do_not_join_words() {
        assert_eq!(
            tokenize("end... next -- (quoted) a@ /tmp"),
            vec![
                Token::Word("end"),
                Token::Boundary,
                Token::Word("next"),
                Token::Word("quoted"),
                Token::Word("a"),
                Token::Word("tmp"),
            ]
        );
        assert_eq!(
            tokenize("a::::b"),
            vec![Token::Word("a"), Token::Boundary, Token::Word("b")]
        );
    }

    #[test]
    fn partial_spans_symbols_inside_the_word_being_typed() {
        assert_eq!(split_context("write to mursal.h@gm").partial, "mursal.h@gm");
        assert_eq!(split_context("write to mursal.").partial, "mursal.");
        assert_eq!(split_context("ping @mur").partial, "@mur");
        assert_eq!(split_context("see (/home").partial, "home");
        assert_eq!(
            split_context("write to mursal.h").previous,
            vec!["write", "to"]
        );
        let after = split_context("Done. Th");
        assert!(after.after_sentence_end);
        assert_eq!(after.partial, "Th");
    }

    #[test]
    fn keeps_apostrophe_in_partial() {
        assert_eq!(split_context("I don'").partial, "don'");
    }
}
