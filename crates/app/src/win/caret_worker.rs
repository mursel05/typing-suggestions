use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::caret::{self, CaretRect};
use super::diagnostics;
use super::focus::Automation;
use super::shared::WM_APP_CARET;

#[derive(Debug, Clone, Copy)]
struct Request {
    seq: u64,
    foreground: isize,
}

#[derive(Debug, Clone, Copy)]
pub struct CaretResult {
    pub seq: u64,
    pub caret: Option<CaretRect>,
    pub inside_word: bool,
}

static RESULT: Mutex<Option<CaretResult>> = Mutex::new(None);

fn result_slot() -> MutexGuard<'static, Option<CaretResult>> {
    RESULT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct CaretWorker {
    sender: Option<Sender<Request>>,
    handle: Option<JoinHandle<()>>,
}

impl CaretWorker {
    pub fn spawn(controller: HWND) -> anyhow::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let controller = controller.0 as isize;
        let handle = thread::Builder::new()
            .name("caret-lookup".into())
            .spawn(move || run(receiver, controller))?;
        Ok(Self {
            sender: Some(sender),
            handle: Some(handle),
        })
    }

    pub fn request(&self, seq: u64, foreground: HWND) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Request {
                seq,
                foreground: foreground.0 as isize,
            });
        }
    }

    pub fn take_result() -> Option<CaretResult> {
        result_slot().take()
    }
}

impl Drop for CaretWorker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run(receiver: Receiver<Request>, controller: isize) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let automation = Automation::new().ok();
    while let Ok(mut request) = receiver.recv() {
        while let Ok(newer) = receiver.try_recv() {
            request = newer;
        }
        let foreground = HWND(request.foreground as *mut _);
        let caret = diagnostics::timed("caret lookup", || {
            caret::locate(foreground).or_else(|| automation.as_ref().and_then(Automation::caret))
        });
        let inside_word = caret.is_some()
            && diagnostics::timed("mid-word check", || {
                automation
                    .as_ref()
                    .is_some_and(Automation::caret_is_inside_word)
            });
        *result_slot() = Some(CaretResult {
            seq: request.seq,
            caret,
            inside_word,
        });
        let _ = unsafe {
            PostMessageW(
                Some(HWND(controller as *mut _)),
                WM_APP_CARET,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
    drop(automation);
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}
