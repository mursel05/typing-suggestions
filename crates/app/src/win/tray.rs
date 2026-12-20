use std::mem::size_of;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, IDI_APPLICATION, LoadIconW,
    MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{HSTRING, PCWSTR};

use super::shared::WM_APP_TRAY;

const ICON_ID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    TogglePause,
    ToggleApp,
    ToggleAutostart,
    ExportWords,
    ResetModel,
    OpenConfig,
    EditConfigFile,
    ReloadConfig,
    InstallUpdate,
    CheckForUpdates,
    Exit,
}

impl MenuCommand {
    const ALL: [Self; 11] = [
        Self::TogglePause,
        Self::ToggleApp,
        Self::ToggleAutostart,
        Self::ExportWords,
        Self::ResetModel,
        Self::OpenConfig,
        Self::EditConfigFile,
        Self::ReloadConfig,
        Self::InstallUpdate,
        Self::CheckForUpdates,
        Self::Exit,
    ];

    fn id(self) -> usize {
        self as usize + 1
    }

    fn from_id(id: i32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.id() as i32 == id)
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
}

impl Tray {
    pub fn new(hwnd: HWND) -> anyhow::Result<Self> {
        let icon = unsafe { LoadIconW(None, IDI_APPLICATION)? };
        let tray = Self { hwnd, icon };
        tray.add();
        Ok(tray)
    }

    fn data(&self, paused: bool) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip = if paused {
            "Typing Suggestions (paused)"
        } else {
            "Typing Suggestions"
        };
        copy_truncated(&mut data.szTip, tip);
        data
    }

    pub fn add(&self) {
        let data = self.data(false);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let data = self.data(paused);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn notify(&self, paused: bool, title: &str, text: &str) {
        let mut data = self.data(paused);
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        copy_truncated(&mut data.szInfoTitle, title);
        copy_truncated(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn remove(&self) {
        let data = self.data(false);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }
}

fn copy_truncated(slots: &mut [u16], text: &str) {
    let room = slots.len() - 1;
    for (slot, unit) in slots.iter_mut().zip(text.encode_utf16().take(room)) {
        *slot = unit;
    }
}

pub struct AppToggle<'a> {
    pub name: &'a str,
    pub blocked: bool,
}

pub struct MenuState<'a> {
    pub paused: bool,
    pub app: Option<AppToggle<'a>>,
    pub autostart: bool,
    pub update: Option<&'a str>,
}

pub fn show_menu(hwnd: HWND, state: MenuState) -> Option<MenuCommand> {
    let MenuState {
        paused,
        app,
        autostart,
        update,
    } = state;
    let pause_label = HSTRING::from(if paused { "Resume" } else { "Pause" });
    let app_label = HSTRING::from(match &app {
        Some(AppToggle {
            name,
            blocked: true,
        }) => format!("Enable in {name}"),
        Some(AppToggle {
            name,
            blocked: false,
        }) => format!("Disable in {name}"),
        None => "Disable in current app".to_owned(),
    });
    let mut items = Vec::new();
    if let Some(label) = update {
        items.push((MenuCommand::InstallUpdate, HSTRING::from(label), MF_STRING));
    }
    items.extend([
        (MenuCommand::TogglePause, pause_label, MF_STRING),
        (
            MenuCommand::ToggleApp,
            app_label,
            if app.is_some() {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            },
        ),
        (
            MenuCommand::ToggleAutostart,
            HSTRING::from("Start with Windows"),
            if autostart {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            },
        ),
        (
            MenuCommand::ExportWords,
            HSTRING::from("Export learned words"),
            MF_STRING,
        ),
        (
            MenuCommand::ResetModel,
            HSTRING::from("Reset learned words..."),
            MF_STRING,
        ),
        (
            MenuCommand::OpenConfig,
            HSTRING::from("Settings..."),
            MF_STRING,
        ),
        (
            MenuCommand::ReloadConfig,
            HSTRING::from("Reload settings"),
            MF_STRING,
        ),
        (
            MenuCommand::CheckForUpdates,
            HSTRING::from("Check for updates"),
            MF_STRING,
        ),
        (MenuCommand::Exit, HSTRING::from("Exit"), MF_STRING),
    ]);
    let last = items.len() - 1;
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (index, (command, label, flags)) in items.iter().enumerate() {
            if index == last {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(menu, *flags, command.id(), label);
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            cursor.x,
            cursor.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        MenuCommand::from_id(chosen.0)
    }
}
