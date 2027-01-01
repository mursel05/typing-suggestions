use std::cell::RefCell;

use engine::predictor::Predictor;
use engine::{Config, Input, Session};

const BACKSPACE: u32 = 1;
const ENTER: u32 = 2;
const RESET: u32 = 3;
const DISMISS: u32 = 4;
const ACCEPT: u32 = 5;
const ACCEPT_WORD: u32 = 6;
const CYCLE: u32 = 7;
const DELETE_WORD: u32 = 8;

struct Demo {
    session: Session,
    seed: String,
    state: String,
}

thread_local! {
    static DEMO: RefCell<Option<Demo>> = const { RefCell::new(None) };
}

impl Demo {
    fn new() -> Self {
        let config = Config::default();
        Self {
            session: Session::new(Predictor::new(config.predictor_config()), false),
            seed: String::new(),
            state: String::new(),
        }
    }

    fn apply(&mut self, input: Input) {
        self.session.handle(input);
        if self.session.needs_field_check() {
            self.session.confirm_field();
        }
    }

    fn snapshot(&mut self) {
        let kind = match self.session.suggestion() {
            None => '0',
            Some(_) if self.session.is_correction() => '2',
            Some(_) => '1',
        };
        self.state.clear();
        self.state.push(kind);
        self.state.push_str(self.session.suggestion().unwrap_or_default());
        self.state.push('\u{1}');
        self.state.push_str(self.session.buffer());
    }
}

fn with_demo(action: impl FnOnce(&mut Demo)) {
    DEMO.with_borrow_mut(|slot| {
        let demo = slot.get_or_insert_with(Demo::new);
        action(demo);
        demo.snapshot();
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn init() {
    with_demo(|_| {});
}

#[unsafe(no_mangle)]
pub extern "C" fn clear() {
    DEMO.with_borrow_mut(|slot| *slot = None);
    with_demo(|_| {});
}

#[unsafe(no_mangle)]
pub extern "C" fn type_char(code: u32) {
    if let Some(character) = char::from_u32(code) {
        with_demo(|demo| demo.apply(Input::Char(character)));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn seed_char(code: u32) {
    if let Some(character) = char::from_u32(code) {
        with_demo(|demo| demo.seed.push(character));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn seed_commit() {
    with_demo(|demo| {
        let text = std::mem::take(&mut demo.seed);
        demo.session.seed(&text);
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn press(key: u32) {
    let input = match key {
        BACKSPACE => Input::Backspace,
        ENTER => Input::Enter,
        RESET => Input::Reset,
        DISMISS => Input::Dismiss,
        ACCEPT => Input::Accept,
        ACCEPT_WORD => Input::AcceptWord,
        CYCLE => Input::Cycle,
        DELETE_WORD => Input::DeleteWord,
        _ => return,
    };
    with_demo(|demo| demo.apply(input));
}

#[unsafe(no_mangle)]
pub extern "C" fn state_ptr() -> *const u8 {
    DEMO.with_borrow(|slot| slot.as_ref().map_or(std::ptr::null(), |demo| demo.state.as_ptr()))
}

#[unsafe(no_mangle)]
pub extern "C" fn state_len() -> usize {
    DEMO.with_borrow(|slot| slot.as_ref().map_or(0, |demo| demo.state.len()))
}
