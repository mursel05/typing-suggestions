use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::w;

static OPEN: AtomicBool = AtomicBool::new(false);
static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn ask_for_text_file(owner: HWND, notify: HWND, message: u32) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = owner.0 as isize;
    let notify = notify.0 as isize;
    let started = std::thread::Builder::new()
        .name("save-dialog".into())
        .spawn(move || {
            let chosen = run(HWND(owner as *mut c_void));
            OPEN.store(false, Ordering::Release);
            match chosen {
                Ok(path) => {
                    *CHOSEN
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(path);
                    let _ = unsafe {
                        PostMessageW(
                            Some(HWND(notify as *mut c_void)),
                            message,
                            WPARAM(0),
                            LPARAM(0),
                        )
                    };
                }
                Err(error) => log::info!("no export file chosen: {error}"),
            }
        });
    if let Err(error) = started {
        OPEN.store(false, Ordering::Release);
        log::error!("failed to open the save dialog: {error}");
    }
}

pub fn take_chosen() -> Option<PathBuf> {
    CHOSEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

fn run(owner: HWND) -> windows::core::Result<PathBuf> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let chosen = unsafe { show(owner) };
    unsafe { CoUninitialize() };
    chosen
}

unsafe fn show(owner: HWND) -> windows::core::Result<PathBuf> {
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(
            options | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(w!("Export learned words"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("Text file"),
            pszSpec: w!("*.txt"),
        }])?;
        dialog.SetDefaultExtension(w!("txt"))?;
        dialog.SetFileName(w!("learned-words.txt"))?;
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
        CoTaskMemFree(Some(name.0 as *const c_void));
        Ok(path)
    }
}
