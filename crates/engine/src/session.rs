use predictor::{Predictor, PredictorConfig, is_joiner};

const MAX_BUFFER_BYTES: usize = 4096;
const KEEP_BUFFER_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Char(char),
    Backspace,
    DeleteWord,
    Enter,
    Reset,
    Dismiss,
    Accept,
}

#[derive(Debug)]
pub struct Session {
    predictor: Predictor,
    buffer: String,
    suggestion: Option<String>,
    dismissed: bool,
    suspended: bool,
    learning: bool,
    dirty: bool,
}

impl Session {
    pub fn new(predictor: Predictor, learning: bool) -> Self {
        Self {
            predictor,
            buffer: String::new(),
            suggestion: None,
            dismissed: false,
            suspended: false,
            learning,
            dirty: false,
        }
    }

    pub fn handle(&mut self, input: Input) -> Option<String> {
        if self.suspended {
            return None;
        }
        let mut injected = None;
        match input {
            Input::Char(c) => {
                self.buffer.push(c);
                self.dismissed = false;
                self.trim_buffer();
            }
            Input::Backspace => {
                self.buffer.pop();
                self.dismissed = false;
            }
            Input::DeleteWord => {
                delete_word(&mut self.buffer);
                self.dismissed = false;
            }
            Input::Enter => {
                self.buffer.push('\n');
                self.commit(true);
            }
            Input::Reset => self.commit(false),
            Input::Dismiss => self.dismissed = true,
            Input::Accept => {
                if let Some(text) = self.suggestion.take() {
                    self.buffer.push_str(&text);
                    self.dismissed = true;
                    self.trim_buffer();
                    injected = Some(text);
                }
            }
        }
        self.refresh();
        injected
    }

    pub fn suggestion(&self) -> Option<&str> {
        self.suggestion.as_deref()
    }

    pub fn buffer(&self) -> &str {
        &self.buffer
    }

    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    pub fn set_suspended(&mut self, suspended: bool) {
        if suspended && !self.suspended {
            self.buffer.clear();
            self.suggestion = None;
        }
        self.suspended = suspended;
    }

    pub fn set_predictor_config(&mut self, config: PredictorConfig) {
        self.predictor.set_config(config);
    }

    pub fn set_learning(&mut self, learning: bool) {
        self.learning = learning;
    }

    pub fn learn_text(&mut self, text: &str) {
        self.predictor.learn(text);
        self.dirty = true;
    }

    pub fn predictor(&self) -> &Predictor {
        &self.predictor
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn prune_if_larger_than(&mut self, max_ngram_entries: usize) -> bool {
        let pruned = self.predictor.prune_if_larger_than(max_ngram_entries);
        self.dirty |= pruned;
        pruned
    }

    fn refresh(&mut self) {
        self.suggestion = if self.dismissed {
            None
        } else {
            self.predictor
                .suggest(&self.buffer)
                .map(|suggestion| suggestion.text)
        };
    }

    fn commit(&mut self, complete: bool) {
        let text = std::mem::take(&mut self.buffer);
        let learnable = if complete {
            text.as_str()
        } else {
            without_trailing_partial(&text)
        };
        self.learn(learnable);
        self.dismissed = false;
    }

    fn learn(&mut self, text: &str) {
        if self.learning && text.chars().any(char::is_alphanumeric) {
            self.predictor.learn(text);
            self.dirty = true;
        }
    }

    fn trim_buffer(&mut self) {
        if self.buffer.len() <= MAX_BUFFER_BYTES {
            return;
        }
        let target = self.buffer.len() - KEEP_BUFFER_BYTES;
        let cut = self.buffer[..target]
            .char_indices()
            .rev()
            .find(|&(_, c)| c.is_whitespace())
            .map_or(target, |(index, c)| index + c.len_utf8());
        let cut = (0..=cut)
            .rev()
            .find(|&i| self.buffer.is_char_boundary(i))
            .unwrap_or(0);
        let head: String = self.buffer.drain(..cut).collect();
        self.learn(&head);
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_joiner(c)
}

fn without_trailing_partial(text: &str) -> &str {
    text.trim_end_matches(is_word_char)
}

fn delete_word(buffer: &mut String) {
    let trimmed = buffer.trim_end_matches(char::is_whitespace).len();
    buffer.truncate(trimmed);
    let without_word = buffer.trim_end_matches(is_word_char).len();
    if without_word < buffer.len() {
        buffer.truncate(without_word);
    } else {
        buffer.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with(corpus: &[&str]) -> Session {
        let mut predictor = Predictor::default();
        for text in corpus {
            predictor.learn(text);
        }
        Session::new(predictor, true)
    }

    fn type_text(session: &mut Session, text: &str) {
        for c in text.chars() {
            session.handle(Input::Char(c));
        }
    }

    #[test]
    fn suggests_while_typing_and_accepts() {
        let mut session = session_with(&["typing suggestions rock"; 3]);
        type_text(&mut session, "typing sugg");
        assert_eq!(session.suggestion(), Some("estions rock"));
        let injected = session.handle(Input::Accept);
        assert_eq!(injected.as_deref(), Some("estions rock"));
        assert_eq!(session.buffer(), "typing suggestions rock");
        assert_eq!(session.suggestion(), None);
    }

    #[test]
    fn accept_without_suggestion_injects_nothing() {
        let mut session = session_with(&[]);
        type_text(&mut session, "abc");
        assert_eq!(session.handle(Input::Accept), None);
    }

    #[test]
    fn dismiss_hides_until_next_char() {
        let mut session = session_with(&["wonderful wonderful wonderful"]);
        type_text(&mut session, "wond");
        assert!(session.suggestion().is_some());
        session.handle(Input::Dismiss);
        assert_eq!(session.suggestion(), None);
        session.handle(Input::Backspace);
        assert!(session.suggestion().is_some());
    }

    #[test]
    fn backspace_and_delete_word_edit_buffer() {
        let mut session = session_with(&[]);
        type_text(&mut session, "hello brave  world");
        session.handle(Input::Backspace);
        assert_eq!(session.buffer(), "hello brave  worl");
        session.handle(Input::DeleteWord);
        assert_eq!(session.buffer(), "hello brave  ");
        session.handle(Input::DeleteWord);
        assert_eq!(session.buffer(), "hello ");
        type_text(&mut session, "!!");
        session.handle(Input::DeleteWord);
        assert_eq!(session.buffer(), "hello !");
    }

    #[test]
    fn enter_learns_full_line() {
        let mut session = session_with(&[]);
        for _ in 0..3 {
            type_text(&mut session, "learned phrase here");
            session.handle(Input::Enter);
        }
        assert!(session.take_dirty());
        type_text(&mut session, "learn");
        assert_eq!(session.suggestion(), Some("ed phrase here"));
    }

    #[test]
    fn reset_skips_trailing_partial_word() {
        let mut session = session_with(&[]);
        type_text(&mut session, "complete partia");
        session.handle(Input::Reset);
        assert!(session.predictor().model().id("complete").is_some());
        assert!(session.predictor().model().id("partia").is_none());
        assert_eq!(session.buffer(), "");
    }

    #[test]
    fn suspended_session_ignores_input_and_never_learns() {
        let mut session = session_with(&[]);
        type_text(&mut session, "secret ");
        session.set_suspended(true);
        assert_eq!(session.buffer(), "");
        type_text(&mut session, "hunter2 password");
        session.handle(Input::Enter);
        assert!(session.predictor().model().id("password").is_none());
        assert!(session.predictor().model().id("secret").is_none());
        assert!(!session.take_dirty());
    }

    #[test]
    fn learning_disabled_keeps_model_unchanged() {
        let mut session = session_with(&[]);
        session.set_learning(false);
        type_text(&mut session, "private words");
        session.handle(Input::Enter);
        assert!(session.predictor().model().id("private").is_none());
    }

    #[test]
    fn long_buffer_is_trimmed_and_learned() {
        let mut session = session_with(&[]);
        let word = "abcdefgh ";
        for _ in 0..600 {
            type_text(&mut session, word);
        }
        assert!(session.buffer().len() <= MAX_BUFFER_BYTES);
        assert!(session.predictor().model().id("abcdefgh").is_some());
    }
}
