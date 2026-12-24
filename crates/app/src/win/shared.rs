use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use engine::Input;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_APP_INPUT: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_CARET: u32 = WM_APP + 4;

#[derive(Default)]
struct Queue {
    events: Vec<Input>,
    seq: u64,
}

pub struct Shared {
    queue: Mutex<Queue>,
    visible_seq: AtomicU64,
    offer_seq: AtomicU64,
    controller: AtomicIsize,
    pub paused: AtomicBool,
    pub suspended: AtomicBool,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

pub fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        queue: Mutex::new(Queue {
            events: Vec::new(),
            seq: 1,
        }),
        visible_seq: AtomicU64::new(0),
        offer_seq: AtomicU64::new(0),
        controller: AtomicIsize::new(0),
        paused: AtomicBool::new(false),
        suspended: AtomicBool::new(false),
    })
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_controller(&self, hwnd: HWND) {
        self.controller.store(hwnd.0 as isize, Ordering::Release);
    }

    pub fn controller(&self) -> Option<HWND> {
        let raw = self.controller.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut _))
    }

    pub fn push(&self, input: Input) {
        {
            let mut queue = self.queue();
            queue.events.push(input);
            queue.seq += 1;
        }
        if let Some(hwnd) = self.controller() {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_INPUT, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn take(&self) -> (Vec<Input>, u64) {
        let mut queue = self.queue();
        (std::mem::take(&mut queue.events), queue.seq)
    }

    pub fn focus_may_move(&self) -> bool {
        self.queue()
            .events
            .iter()
            .any(|input| input.can_move_focus())
    }

    pub fn current_seq(&self) -> u64 {
        self.queue().seq
    }

    pub fn suggestion_is_live(&self) -> bool {
        let visible = self.visible_seq.load(Ordering::Acquire);
        visible != 0 && visible == self.current_seq()
    }

    pub fn mark_offer(&self, seq: u64) {
        self.offer_seq.store(seq, Ordering::Release);
    }

    pub fn offer_is_live(&self) -> bool {
        let offer = self.offer_seq.load(Ordering::Acquire);
        offer != 0 && offer == self.current_seq()
    }

    pub fn mark_visible(&self, seq: u64) {
        self.visible_seq.store(seq, Ordering::Release);
    }

    pub fn mark_hidden(&self) {
        self.visible_seq.store(0, Ordering::Release);
    }
}
