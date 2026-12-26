use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

use engine::CaretRect;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::caret;
use super::diagnostics;
use super::focus::Automation;
use super::shared::WM_APP_CARET;

#[derive(Debug, Clone, Copy)]
pub enum Lookup {
    Place,
    Follow { settled_at: Option<CaretRect> },
}

#[derive(Debug, Clone, Copy)]
struct Request {
    seq: u64,
    lookup: Lookup,
    foreground: isize,
}

#[derive(Debug, Clone, Copy)]
pub struct CaretResult {
    pub seq: u64,
    pub lookup: Lookup,
    pub caret: Option<CaretRect>,
    pub text_ahead: bool,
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

    pub fn request(&self, seq: u64, foreground: HWND, lookup: Lookup) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Request {
                seq,
                lookup,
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
        let mut caret = diagnostics::timed("caret lookup", || {
            caret::locate(foreground).or_else(|| automation.as_ref().and_then(Automation::caret))
        });
        let mut text_ahead = false;
        match request.lookup {
            Lookup::Place => {
                text_ahead = caret.is_some()
                    && diagnostics::timed("text-ahead check", || {
                        automation
                            .as_ref()
                            .is_some_and(Automation::caret_has_text_ahead)
                    });
            }
            Lookup::Follow { settled_at } if caret != settled_at => {
                caret = caret.filter(|caret| {
                    automation
                        .as_ref()
                        .is_none_or(|automation| automation.shows_caret(*caret))
                });
            }
            Lookup::Follow { .. } => {}
        }
        *result_slot() = Some(CaretResult {
            seq: request.seq,
            lookup: request.lookup,
            caret,
            text_ahead,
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
