use predictor::{
    Predictor, PredictorConfig, Suggestion, is_joiner, is_token_char, trailing_partial,
};

const MAX_BUFFER_BYTES: usize = 4096;
const KEEP_BUFFER_BYTES: usize = 1024;
const MAX_SEED_BYTES: usize = 1024;
const MAX_ALTERNATIVES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Char(char),
    Backspace,
    DeleteWord,
    Enter,
    Reset,
    Dismiss,
    Accept,
    AcceptWord,
    Cycle,
    Forget,
}

impl Input {
    pub fn can_move_focus(self) -> bool {
        matches!(self, Self::Enter | Self::Reset)
    }
}

#[derive(Debug)]
pub struct Session {
    predictor: Predictor,
    buffer: String,
    suggestion: Option<String>,
    erase: usize,
    alternatives: Vec<String>,
    alternative_index: usize,
    forgotten: Vec<String>,
    dismissed: bool,
    suspended: bool,
    learning: bool,
    dirty: bool,
    seed_len: usize,
    needs_context: bool,
    field_confirmed: bool,
}

impl Session {
    pub fn new(predictor: Predictor, learning: bool) -> Self {
        Self {
            predictor,
            buffer: String::new(),
            suggestion: None,
            erase: 0,
            alternatives: Vec::new(),
            alternative_index: 0,
            forgotten: Vec::new(),
            dismissed: false,
            suspended: false,
            learning,
            dirty: false,
            seed_len: 0,
            needs_context: true,
            field_confirmed: false,
        }
    }

    pub fn handle(&mut self, input: Input) -> Option<Suggestion> {
        if self.suspended {
            return None;
        }
        match input {
            Input::Cycle => {
                self.cycle();
                return None;
            }
            Input::Forget => {
                self.forget_suggestion();
                return None;
            }
            Input::AcceptWord => {
                if let Some(accepted) = self.accept_word() {
                    return Some(accepted);
                }
            }
            _ => {}
        }
        let mut injected = None;
        match input {
            Input::Char(c) => {
                let completes_word = !is_token_char(c) && self.buffer.ends_with(is_token_char);
                if completes_word {
                    self.learn_pending();
                }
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
                self.needs_context = false;
            }
            Input::Reset => {
                self.commit(false);
                self.needs_context = true;
            }
            Input::Dismiss => self.dismissed = true,
            Input::Cycle | Input::Forget => {}
            Input::Accept | Input::AcceptWord => {
                if let Some(text) = self.suggestion.take() {
                    let erase = std::mem::take(&mut self.erase);
                    for _ in 0..erase {
                        self.buffer.pop();
                    }
                    self.buffer.push_str(&text);
                    self.dismissed = true;
                    self.trim_buffer();
                    injected = Some(Suggestion { text, erase });
                }
            }
        }
        self.seed_len = self.seed_len.min(self.buffer.len());
        self.refresh();
        injected
    }

    pub fn needs_context(&self) -> bool {
        self.needs_context && !self.suspended
    }

    pub fn needs_field_check(&self) -> bool {
        !self.field_confirmed && !self.suspended && self.buffer.len() > self.seed_len
    }

    pub fn confirm_field(&mut self) {
        if self.suspended {
            return;
        }
        self.field_confirmed = true;
        let finished = without_trailing_partial(&self.buffer).len();
        if finished > self.seed_len {
            let text = std::mem::take(&mut self.buffer);
            self.learn_segment(&text[..finished], self.seed_len);
            self.seed_len = finished;
            self.buffer = text;
            self.refresh();
        }
    }

    pub fn doubt_field(&mut self) {
        self.field_confirmed = false;
    }

    pub fn skip_context(&mut self) {
        self.needs_context = false;
    }

    pub fn seed(&mut self, before_caret: &str) {
        if self.suspended {
            return;
        }
        let start = before_caret.len().saturating_sub(MAX_SEED_BYTES);
        let start = (start..=before_caret.len())
            .find(|&index| before_caret.is_char_boundary(index))
            .unwrap_or(before_caret.len());
        let text = &before_caret[start..];
        let typed = std::mem::take(&mut self.buffer);
        self.seed_len = match text.strip_suffix(typed.as_str()) {
            Some(document) => document.len(),
            None => text.len(),
        };
        self.buffer = if self.seed_len == text.len() {
            format!("{text}{typed}")
        } else {
            text.to_owned()
        };
        self.needs_context = false;
        self.refresh();
    }

    pub fn suggestion(&self) -> Option<&str> {
        self.suggestion.as_deref()
    }

    pub fn is_correction(&self) -> bool {
        self.suggestion.is_some() && self.erase > 0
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
            self.erase = 0;
            self.seed_len = 0;
            self.field_confirmed = false;
        }
        if !suspended && self.suspended {
            self.needs_context = true;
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

    pub fn add(&mut self, text: &str) -> usize {
        let added = self.predictor.add(text);
        self.dirty |= added > 0;
        self.refresh();
        added
    }

    pub fn forget_word(&mut self, word: &str) -> bool {
        let forgotten = self.predictor.forget(word);
        self.dirty = true;
        self.refresh();
        forgotten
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

    pub fn can_offer_on_request(&self) -> bool {
        self.suggestion.is_none()
            && !self.suspended
            && self.buffer.ends_with(char::is_alphanumeric)
            && !self.predictor.alternatives(&self.buffer, 1).is_empty()
    }

    pub fn take_forgotten(&mut self) -> Vec<String> {
        std::mem::take(&mut self.forgotten)
    }

    pub fn reset_model(&mut self) {
        self.predictor.reset();
        self.buffer.clear();
        self.seed_len = 0;
        self.needs_context = true;
        self.dirty = true;
        self.refresh();
    }

    fn accept_word(&mut self) -> Option<Suggestion> {
        if self.erase > 0 {
            return None;
        }
        let text = self.suggestion.as_deref()?;
        let words = text.trim_start_matches(' ');
        let leading = &text[..text.len() - words.len()];
        let (word, rest) = words.split_once(' ')?;
        let word = format!("{leading}{word} ");
        let rest = rest.to_owned();
        self.buffer.push_str(&word);
        self.trim_buffer();
        self.seed_len = self.seed_len.min(self.buffer.len());
        self.alternatives.clear();
        self.alternative_index = 0;
        self.suggestion = Some(rest);
        Some(Suggestion {
            text: word,
            erase: 0,
        })
    }

    fn forget_suggestion(&mut self) {
        let Some(text) = self.suggestion.as_deref() else {
            return;
        };
        let starts_new_word = text.starts_with(' ');
        let first = text
            .trim_start_matches(' ')
            .split(' ')
            .next()
            .unwrap_or_default();
        let word = if self.erase > 0 || starts_new_word {
            first.to_owned()
        } else {
            format!("{}{first}", trailing_partial(&self.buffer))
        };
        if word.trim().is_empty() {
            return;
        }
        self.predictor.forget(&word);
        self.forgotten.push(word);
        self.dirty = true;
        self.dismissed = true;
        self.refresh();
    }

    fn cycle(&mut self) {
        if self.alternatives.is_empty() {
            if self.erase > 0 {
                return;
            }
            let current = self.suggestion.clone();
            let mut alternatives: Vec<String> = current.iter().cloned().collect();
            let current_word = current
                .as_deref()
                .map(|text| text.split(' ').next().unwrap_or(text));
            alternatives.extend(
                self.predictor
                    .alternatives(&self.buffer, MAX_ALTERNATIVES)
                    .into_iter()
                    .filter(|alternative| Some(alternative.as_str()) != current_word),
            );
            alternatives.truncate(MAX_ALTERNATIVES);
            let needed = if current.is_some() { 2 } else { 1 };
            if alternatives.len() < needed {
                return;
            }
            self.alternative_index = if current.is_some() {
                0
            } else {
                alternatives.len() - 1
            };
            self.alternatives = alternatives;
        }
        self.alternative_index = (self.alternative_index + 1) % self.alternatives.len();
        self.suggestion = Some(self.alternatives[self.alternative_index].clone());
        self.dismissed = false;
    }

    fn refresh(&mut self) {
        self.alternatives.clear();
        self.alternative_index = 0;
        let suggestion = if self.dismissed {
            None
        } else {
            self.predictor.suggest(&self.buffer)
        };
        self.erase = suggestion.as_ref().map_or(0, |suggestion| suggestion.erase);
        self.suggestion = suggestion.map(|suggestion| suggestion.text);
    }

    fn commit(&mut self, complete: bool) {
        let text = std::mem::take(&mut self.buffer);
        let learnable = if complete {
            text.as_str()
        } else {
            without_trailing_partial(&text)
        };
        let seed_len = self.seed_len.min(learnable.len());
        self.learn_segment(learnable, seed_len);
        self.seed_len = 0;
        self.dismissed = false;
        self.field_confirmed = false;
    }

    fn learn_pending(&mut self) {
        if !self.field_confirmed {
            return;
        }
        let text = std::mem::take(&mut self.buffer);
        let settled = self.seed_len.min(text.len());
        self.learn_segment(&text, settled);
        self.seed_len = text.len();
        self.buffer = text;
    }

    fn learn_segment(&mut self, text: &str, seed_len: usize) {
        let (context, typed) = text.split_at(typed_start(text, seed_len));
        if !self.learning || !self.field_confirmed || !typed.chars().any(char::is_alphanumeric) {
            return;
        }
        if context.is_empty() {
            self.predictor.learn(typed);
        } else {
            self.predictor.learn_after(context, typed);
        }
        self.dirty = true;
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
        let seeded = self.seed_len.min(head.len());
        self.learn_segment(&head, seeded);
        self.seed_len -= seeded;
    }
}

fn typed_start(text: &str, seed_len: usize) -> usize {
    let (seed, typed) = text.split_at(seed_len);
    let continues_word = seed.ends_with(is_token_char) && typed.starts_with(is_token_char);
    if continues_word {
        without_trailing_partial(seed).len()
    } else {
        seed_len
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_joiner(c)
}

fn without_trailing_partial(text: &str) -> &str {
    &text[..text.len() - trailing_partial(text).len()]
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

    fn seen(session: &Session, word: &str) -> u32 {
        let model = session.predictor().model();
        model.id(word).map_or(0, |id| model.count(id))
    }

    fn type_text(session: &mut Session, text: &str) {
        for c in text.chars() {
            session.handle(Input::Char(c));
            if session.needs_field_check() {
                session.confirm_field();
            }
        }
    }

    fn type_before_the_field_check(session: &mut Session, text: &str) {
        for c in text.chars() {
            session.handle(Input::Char(c));
        }
    }

    #[test]
    fn cycle_walks_through_alternatives_and_accepts_the_shown_one() {
        let mut session = session_with(&[
            "report", "report", "report", "report", "report", "report", "repair", "repair",
            "repair", "replace", "replace",
        ]);
        type_text(&mut session, "the rep");
        assert_eq!(session.suggestion(), Some("ort"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("air"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("lace"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("ort"));
        session.handle(Input::Cycle);
        assert_eq!(
            session.handle(Input::Accept).map(|accepted| accepted.text),
            Some("air".to_owned())
        );
        assert!(session.buffer().ends_with("repair"));
    }

    #[test]
    fn typing_after_cycling_starts_from_the_best_suggestion_again() {
        let mut session = session_with(&[
            "report", "report", "report", "report", "report", "report", "repair", "repair",
            "repair",
        ]);
        type_text(&mut session, "the re");
        session.handle(Input::Cycle);
        session.handle(Input::Char('p'));
        assert_eq!(session.suggestion(), Some("ort"));
    }

    #[test]
    fn cycle_without_a_suggestion_shows_the_best_candidate() {
        let mut session =
            session_with(&["report", "report", "repair", "repair", "replace", "replace"]);
        type_text(&mut session, "the re");
        assert_eq!(session.suggestion(), None);
        assert!(session.can_offer_on_request());
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("pair"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("place"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("port"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("pair"));
    }

    #[test]
    fn cycle_without_alternatives_keeps_the_suggestion() {
        let mut session = session_with(&["report", "report", "report"]);
        type_text(&mut session, "the rep");
        assert_eq!(session.suggestion(), Some("ort"));
        session.handle(Input::Cycle);
        assert_eq!(session.suggestion(), Some("ort"));
    }

    #[test]
    fn accepting_a_correction_replaces_the_typed_word() {
        let mut session = session_with(&["meeting"; 3]);
        type_text(&mut session, "the meetign");
        assert!(session.is_correction());
        assert_eq!(session.suggestion(), Some("meeting"));
        let accepted = session.handle(Input::Accept);
        assert_eq!(
            accepted,
            Some(Suggestion {
                text: "meeting".to_owned(),
                erase: 7
            })
        );
        assert_eq!(session.buffer(), "the meeting");
        assert!(!session.is_correction());
    }

    #[test]
    fn forget_drops_the_suggested_word_and_reports_it() {
        let mut session = session_with(&["development"; 4]);
        type_text(&mut session, "my dev");
        assert_eq!(session.suggestion(), Some("elopment"));
        session.handle(Input::Forget);
        assert_eq!(session.suggestion(), None);
        assert_eq!(session.take_forgotten(), vec!["development".to_owned()]);
        assert!(session.take_forgotten().is_empty());
        assert_eq!(seen(&session, "development"), 0);
        session.handle(Input::Char('e'));
        assert_eq!(session.suggestion(), None);
        assert!(session.take_dirty());
    }

    #[test]
    fn reset_model_forgets_everything() {
        let mut session = session_with(&["development"; 4]);
        session.reset_model();
        assert_eq!(seen(&session, "development"), 0);
        type_text(&mut session, "dev");
        assert_eq!(session.suggestion(), None);
    }

    #[test]
    fn suggests_while_typing_and_accepts() {
        let mut session = session_with(&["typing suggestions rock"; 3]);
        type_text(&mut session, "typing sugg");
        assert_eq!(session.suggestion(), Some("estions rock"));
        let injected = session.handle(Input::Accept);
        assert_eq!(
            injected,
            Some(Suggestion {
                text: "estions rock".to_owned(),
                erase: 0
            })
        );
        assert_eq!(session.buffer(), "typing suggestions rock");
        assert_eq!(session.suggestion(), None);
    }

    #[test]
    fn accept_word_inserts_one_word_and_keeps_the_rest_of_the_phrase() {
        let mut session = session_with(&["typing suggestions rock hard"; 3]);
        type_text(&mut session, "typing sugg");
        assert_eq!(session.suggestion(), Some("estions rock hard"));
        let injected = session.handle(Input::AcceptWord);
        assert_eq!(
            injected,
            Some(Suggestion {
                text: "estions ".to_owned(),
                erase: 0
            })
        );
        assert_eq!(session.buffer(), "typing suggestions ");
        assert_eq!(session.suggestion(), Some("rock hard"));
        let injected = session.handle(Input::AcceptWord);
        assert_eq!(
            injected.map(|accepted| accepted.text).as_deref(),
            Some("rock ")
        );
        assert_eq!(session.suggestion(), Some("hard"));
        let injected = session.handle(Input::AcceptWord);
        assert_eq!(
            injected.map(|accepted| accepted.text).as_deref(),
            Some("hard")
        );
        assert_eq!(session.buffer(), "typing suggestions rock hard");
        assert_eq!(session.suggestion(), None);
    }

    #[test]
    fn accept_word_keeps_the_space_before_a_suggested_next_word() {
        let mut session = session_with(&["typing suggestions rock hard"; 3]);
        type_text(&mut session, "typing suggestions");
        assert_eq!(session.suggestion(), Some(" rock hard"));
        let injected = session.handle(Input::AcceptWord);
        assert_eq!(
            injected.map(|accepted| accepted.text).as_deref(),
            Some(" rock ")
        );
        assert_eq!(session.buffer(), "typing suggestions rock ");
        assert_eq!(session.suggestion(), Some("hard"));
    }

    #[test]
    fn forgetting_a_suggested_next_word_keeps_the_typed_word() {
        let mut session = session_with(&["thank you"; 4]);
        type_text(&mut session, "thank");
        assert_eq!(session.suggestion(), Some(" you"));
        session.handle(Input::Forget);
        assert_eq!(session.take_forgotten(), vec!["you".to_owned()]);
        assert_eq!(seen(&session, "you"), 0);
        assert_eq!(seen(&session, "thank"), 4);
    }

    #[test]
    fn accept_word_on_a_correction_replaces_the_whole_word() {
        let mut session = Session::new(
            Predictor::new(PredictorConfig {
                base_dictionary: true,
                ..PredictorConfig::default()
            }),
            true,
        );
        type_text(&mut session, "the meetign");
        let injected = session.handle(Input::AcceptWord).unwrap();
        assert_eq!(injected.erase, 7);
        assert_eq!(session.buffer(), "the meeting");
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
    fn words_are_learned_as_soon_as_they_are_typed() {
        let mut session = session_with(&[]);
        type_text(&mut session, "quantum quantum quantum qu");
        assert_eq!(seen(&session, "quantum"), 3);
        assert_eq!(session.suggestion(), Some("antum"));
        session.handle(Input::Enter);
        assert_eq!(seen(&session, "quantum"), 3);
        assert_eq!(seen(&session, "qu"), 1);
    }

    #[test]
    fn immediate_learning_keeps_bigram_context() {
        let mut session = session_with(&[]);
        type_text(&mut session, "good morning team. good ");
        session.handle(Input::Enter);
        let model = session.predictor().model();
        let good = model.id("good").unwrap();
        let morning = model.id("morning").unwrap();
        let team = model.id("team").unwrap();
        assert_eq!(model.count(good), 2);
        assert_eq!(model.bigram(good).unwrap().count(morning), 1);
        assert_eq!(model.bigram(team).map_or(0, |next| next.count(good)), 0);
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
        type_text(&mut session, "secret");
        session.set_suspended(true);
        assert_eq!(session.buffer(), "");
        type_text(&mut session, "hunter2 password");
        session.handle(Input::Enter);
        assert!(session.predictor().model().id("password").is_none());
        assert!(session.predictor().model().id("secret").is_none());
        assert!(!session.take_dirty());
    }

    #[test]
    fn a_password_typed_before_the_field_check_is_never_learned() {
        for end in [Input::Enter, Input::Reset, Input::Char(' ')] {
            let mut session = session_with(&[]);
            type_text(&mut session, "username");
            session.handle(Input::Reset);
            type_before_the_field_check(&mut session, "correct horse!battery");
            session.handle(end);
            session.set_suspended(true);
            for word in ["correct", "horse", "battery"] {
                assert_eq!(seen(&session, word), 0, "{word} learned after {end:?}");
            }
        }
    }

    #[test]
    fn text_typed_before_the_focus_moved_on_is_dropped() {
        let mut session = session_with(&[]);
        session.handle(Input::Reset);
        type_before_the_field_check(&mut session, "hunter secret ");
        session.handle(Input::Reset);
        type_text(&mut session, "public words ");
        assert_eq!(seen(&session, "hunter"), 0);
        assert_eq!(seen(&session, "secret"), 0);
        assert_eq!(seen(&session, "public"), 1);
    }

    #[test]
    fn enter_can_move_focus_so_the_next_text_waits_for_a_check() {
        let mut session = session_with(&[]);
        type_text(&mut session, "username");
        session.handle(Input::Enter);
        assert_eq!(seen(&session, "username"), 1);
        type_before_the_field_check(&mut session, "hunter secret");
        assert!(session.needs_field_check());
        session.handle(Input::Enter);
        assert_eq!(seen(&session, "hunter"), 0);
        assert_eq!(seen(&session, "secret"), 0);
    }

    #[test]
    fn confirming_the_field_learns_the_finished_words_once() {
        let mut session = session_with(&[]);
        type_before_the_field_check(&mut session, "good morning te");
        assert_eq!(seen(&session, "good"), 0);
        assert!(session.needs_field_check());
        session.confirm_field();
        assert!(!session.needs_field_check());
        assert_eq!(seen(&session, "good"), 1);
        assert_eq!(seen(&session, "morning"), 1);
        assert_eq!(seen(&session, "te"), 0);
        type_text(&mut session, "am");
        session.handle(Input::Enter);
        let model = session.predictor().model();
        assert_eq!(seen(&session, "good"), 1);
        assert_eq!(seen(&session, "morning"), 1);
        assert_eq!(seen(&session, "team"), 1);
        let morning = model.id("morning").unwrap();
        let team = model.id("team").unwrap();
        assert_eq!(model.bigram(morning).unwrap().count(team), 1);
    }

    #[test]
    fn confirming_after_the_context_was_read_never_learns_the_document() {
        let mut session = session_with(&[]);
        type_before_the_field_check(&mut session, "en tea ");
        session.seed("I like green tea ");
        session.confirm_field();
        assert_eq!(seen(&session, "like"), 0);
        assert_eq!(seen(&session, "green"), 1);
        assert_eq!(seen(&session, "tea"), 1);
    }

    #[test]
    fn every_input_that_can_move_focus_needs_a_new_field_check() {
        for input in [Input::Enter, Input::Reset] {
            assert!(input.can_move_focus());
            let mut session = session_with(&[]);
            type_text(&mut session, "words ");
            session.handle(input);
            session.handle(Input::Char('a'));
            assert!(session.needs_field_check(), "{input:?}");
        }
        for input in [Input::Char('a'), Input::Backspace, Input::Dismiss] {
            assert!(!input.can_move_focus());
        }
    }

    #[test]
    fn a_field_is_checked_only_once_something_is_typed_in_it() {
        let mut session = session_with(&[]);
        assert!(!session.needs_field_check());
        session.seed("document text ");
        assert!(!session.needs_field_check());
        session.handle(Input::Char('a'));
        assert!(session.needs_field_check());
        session.set_suspended(true);
        assert!(!session.needs_field_check());
    }

    #[test]
    fn words_finished_after_the_focus_moved_are_not_learned() {
        let mut session = session_with(&[]);
        type_text(&mut session, "public words ");
        session.doubt_field();
        type_before_the_field_check(&mut session, "hunter secret ");
        session.set_suspended(true);
        assert_eq!(seen(&session, "public"), 1);
        assert_eq!(seen(&session, "words"), 1);
        assert_eq!(seen(&session, "hunter"), 0);
        assert_eq!(seen(&session, "secret"), 0);
    }

    #[test]
    fn unchecked_text_is_dropped_when_the_buffer_overflows() {
        let mut session = session_with(&[]);
        type_before_the_field_check(&mut session, &"abcdefgh ".repeat(600));
        assert!(session.buffer().len() <= MAX_BUFFER_BYTES);
        assert_eq!(seen(&session, "abcdefgh"), 0);
    }

    #[test]
    fn typed_card_numbers_pins_and_codes_are_never_learned() {
        let mut session = session_with(&[]);
        type_text(
            &mut session,
            "card 4111 1111 1111 1111 exp 12/29 cvv 737, pin 4821. \
             call +994 50 123 45 67 or code 482913 iban AZ21NABZ00000000137010001944 ok",
        );
        session.handle(Input::Enter);
        let model = session.predictor().model();
        for word in ["card", "pin", "call", "code", "ok"] {
            assert!(model.id(word).is_some(), "{word} should be learned");
        }
        let learned: Vec<&str> = model.words_by_count().into_iter().map(|(w, _)| w).collect();
        for word in &learned {
            let digits = word.chars().filter(char::is_ascii_digit).count();
            assert!(digits <= 2, "{word} keeps too many digits");
        }
        assert!(!learned.iter().any(|word| word.contains("4111")));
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
    fn seed_provides_context_without_learning_it() {
        let mut session = session_with(&["send the report today"; 3]);
        session.handle(Input::Reset);
        assert!(session.needs_context());
        session.seed("Please send the rep");
        assert!(!session.needs_context());
        assert_eq!(session.suggestion(), Some("ort today"));
        assert_eq!(session.buffer(), "Please send the rep");
        session.handle(Input::Enter);
        assert_eq!(seen(&session, "please"), 0);
    }

    #[test]
    fn seed_keeps_keys_typed_before_it_arrived() {
        let mut session = session_with(&[]);
        type_text(&mut session, "ne");
        session.seed("Some old text ne");
        type_text(&mut session, "w words");
        session.handle(Input::Enter);
        let model = session.predictor().model();
        assert_eq!(model.id("old").map(|id| model.count(id)), Some(0));
        assert_eq!(model.id("new").map(|id| model.count(id)), Some(1));
        assert_eq!(model.id("words").map(|id| model.count(id)), Some(1));
        let text = model.id("text").unwrap();
        assert_eq!(
            model.bigram(text).unwrap().count(model.id("new").unwrap()),
            1
        );
    }

    #[test]
    fn seed_appends_keys_the_document_has_not_shown_yet() {
        let mut session = session_with(&[]);
        type_text(&mut session, "x");
        session.seed("lagging document ");
        assert_eq!(session.buffer(), "lagging document x");
        type_text(&mut session, "ray");
        session.handle(Input::Enter);
        assert_eq!(seen(&session, "lagging"), 0);
        assert_eq!(seen(&session, "xray"), 1);
    }

    #[test]
    fn completing_a_seeded_partial_word_learns_the_whole_word() {
        let mut session = session_with(&[]);
        session.seed("I like gre");
        type_text(&mut session, "en tea");
        session.handle(Input::Enter);
        let model = session.predictor().model();
        assert_eq!(model.id("green").map(|id| model.count(id)), Some(1));
        assert_eq!(model.id("like").map(|id| model.count(id)), Some(0));
    }

    #[test]
    fn backspace_into_seed_shrinks_it() {
        let mut session = session_with(&[]);
        session.seed("abc ");
        for _ in 0..3 {
            session.handle(Input::Backspace);
        }
        type_text(&mut session, "xyz");
        session.handle(Input::Enter);
        let model = session.predictor().model();
        assert!(model.id("axyz").is_some());
    }

    #[test]
    fn seed_is_ignored_while_suspended() {
        let mut session = session_with(&[]);
        session.set_suspended(true);
        session.seed("secret");
        assert_eq!(session.buffer(), "");
        assert!(!session.needs_context());
        session.set_suspended(false);
        assert!(session.needs_context());
    }

    #[test]
    fn emails_are_learned_whole_and_can_be_forgotten() {
        let mut session = session_with(&[]);
        for _ in 0..2 {
            type_text(&mut session, "mail mursal.h05@gmail.com. ");
        }
        assert_eq!(seen(&session, "mursal.h05@gmail.com"), 2);
        assert_eq!(seen(&session, "mursal"), 0);
        assert_eq!(seen(&session, "gmail"), 0);
        type_text(&mut session, "to mursal.h");
        assert_eq!(session.suggestion(), Some("05@gmail.com"));
        let accepted = session.handle(Input::Accept).map(|accepted| accepted.text);
        assert_eq!(accepted.as_deref(), Some("05@gmail.com"));
        assert!(session.buffer().ends_with("to mursal.h05@gmail.com"));
        type_text(&mut session, " to mur");
        assert_eq!(session.suggestion(), Some("sal.h05@gmail.com"));
        session.handle(Input::Forget);
        assert_eq!(
            session.take_forgotten(),
            vec!["mursal.h05@gmail.com".to_owned()]
        );
        assert_eq!(seen(&session, "mursal.h05@gmail.com"), 0);
    }

    #[test]
    fn reset_skips_a_trailing_partial_email() {
        let mut session = session_with(&[]);
        type_text(&mut session, "send mursal.h05@gm");
        session.handle(Input::Reset);
        assert!(session.predictor().model().id("send").is_some());
        assert!(session.predictor().model().id("mursal.h05@gm").is_none());
        assert!(session.predictor().model().id("mursal").is_none());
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
