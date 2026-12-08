use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::Ordering;

use engine::predictor::Predictor;
use engine::{AppPaths, Config, Input, Session, app_name};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND,
    GetForegroundWindow, IDYES, KillTimer, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND,
    MB_YESNO, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SW_SHOWNORMAL, SetTimer, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DESTROY,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::autostart;
use super::caret;
use super::caret_worker::CaretWorker;
use super::diagnostics;
use super::focus::{self, Automation};
use super::inject;
use super::overlay::Overlay;
use super::shared::{WM_APP_CARET, WM_APP_INPUT, WM_APP_TRAY, shared};
use super::tray::{self, MenuCommand, Tray};

const CLASS_NAME: PCWSTR = w!("TypingSuggestionsController");
const WM_APP_FOCUS: u32 = WM_APP + 3;
const WM_APP_MENU: u32 = WM_APP + 5;
const TIMER_REFRESH: usize = 1;
const TIMER_SAVE: usize = 2;
const TIMER_STATS: usize = 3;
const STATS_INTERVAL_MS: u32 = 30 * 1000;
const REFRESH_DELAY_MS: u32 = 30;
const CONTEXT_CHARS: i32 = 400;
const SAVE_INTERVAL_MS: u32 = 5 * 60 * 1000;
const CORRECTION_MARK: &str = "\u{2009}\u{2192} ";

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static DEFERRED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

struct App {
    hwnd: HWND,
    paths: AppPaths,
    config: Config,
    session: Session,
    overlay: Overlay,
    tray: Tray,
    automation: Option<Automation>,
    focus_hooks: Vec<HWINEVENTHOOK>,
    pending_seq: u64,
    displayed: Option<String>,
    caret_worker: CaretWorker,
    no_caret_apps: HashSet<String>,
    last_app: Option<String>,
}

pub fn create(paths: AppPaths, config: Config, predictor: Predictor) -> anyhow::Result<HWND> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(controller_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            w!("Typing Suggestions"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    TASKBAR_CREATED.with(|id| id.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }));

    let automation = match Automation::new() {
        Ok(automation) => Some(automation),
        Err(error) => {
            log::warn!(
                "UI Automation unavailable, password detection limited to Win32 edits: {error}"
            );
            None
        }
    };
    let focus_hooks = [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_FOCUS]
        .into_iter()
        .map(|event| unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        })
        .filter(|hook| !hook.is_invalid())
        .collect();

    let mut session = Session::new(predictor, config.learn);
    session.set_predictor_config(config.predictor_config());
    let app = App {
        hwnd,
        overlay: Overlay::create(&config.overlay)?,
        tray: Tray::new(hwnd)?,
        paths,
        config,
        session,
        automation,
        focus_hooks,
        pending_seq: 0,
        displayed: None,
        caret_worker: CaretWorker::spawn(hwnd)?,
        no_caret_apps: HashSet::new(),
        last_app: None,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    shared().set_controller(hwnd);
    unsafe {
        SetTimer(Some(hwnd), TIMER_SAVE, SAVE_INTERVAL_MS, None);
        SetTimer(Some(hwnd), TIMER_STATS, STATS_INTERVAL_MS, None);
        let _ = PostMessageW(Some(hwnd), WM_APP_FOCUS, WPARAM(0), LPARAM(0));
    }
    Ok(hwnd)
}

pub fn shutdown() {
    APP.with(|cell| {
        if let Some(mut app) = cell.borrow_mut().take() {
            app.persist();
            app.tray.remove();
            for hook in app.focus_hooks.drain(..) {
                let _ = unsafe { UnhookWinEvent(hook) };
            }
        }
    });
}

fn confirm_reset(hwnd: HWND) -> bool {
    let answer = unsafe {
        MessageBoxW(
            Some(hwnd),
            w!(
                "Forget everything Typing Suggestions has learned from your typing? A backup of the current model is kept next to it."
            ),
            w!("Typing Suggestions"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    };
    answer == IDYES
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let result = APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    });
    if result.is_some() {
        flush_deferred();
    }
    result
}

fn with_app_or_defer<R>(message: u32, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let busy = APP.with(|cell| cell.try_borrow_mut().is_err());
    if busy {
        DEFERRED.with(|deferred| {
            let mut deferred = deferred.borrow_mut();
            if !deferred.contains(&message) {
                deferred.push(message);
            }
        });
        return None;
    }
    with_app(f)
}

fn flush_deferred() {
    let messages = DEFERRED.with(|deferred| std::mem::take(&mut *deferred.borrow_mut()));
    if messages.is_empty() {
        return;
    }
    if let Some(hwnd) = shared().controller() {
        for message in messages {
            repost(hwnd, message);
        }
    }
}

fn repost(hwnd: HWND, message: u32) {
    let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if let Some(hwnd) = shared().controller() {
        repost(hwnd, WM_APP_FOCUS);
    }
}

unsafe extern "system" fn controller_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_APP_INPUT | WM_APP_FOCUS => {
            with_app_or_defer(message, |app| match message {
                WM_APP_INPUT => diagnostics::timed("input handling", || app.drain_input()),
                _ => diagnostics::timed("focus check", || app.on_focus_changed()),
            });
            LRESULT(0)
        }
        WM_APP_CARET => {
            with_app_or_defer(message, App::on_caret);
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_REFRESH => {
                    with_app(|app| diagnostics::timed("suggestion refresh", || app.refresh()));
                }
                TIMER_SAVE => {
                    with_app(|app| diagnostics::timed("model save", || app.persist()));
                }
                TIMER_STATS => diagnostics::log_hook_report(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let event = lparam.0 as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONDBLCLK {
                repost(hwnd, WM_APP_MENU);
            }
            LRESULT(0)
        }
        WM_APP_MENU => {
            let menu_app = with_app_or_defer(message, |app| {
                app.last_app
                    .as_deref()
                    .map(|path| (app_name(path).to_owned(), app.config.is_blocked(path)))
            });
            if let Some(app) = menu_app {
                let paused = shared().paused.load(Ordering::Relaxed);
                let toggle = app.as_ref().map(|(name, blocked)| tray::AppToggle {
                    name,
                    blocked: *blocked,
                });
                let state = tray::MenuState {
                    paused,
                    app: toggle,
                    autostart: autostart::is_enabled(),
                };
                if let Some(command) = tray::show_menu(hwnd, state)
                    && (command != MenuCommand::ResetModel || confirm_reset(hwnd))
                {
                    with_app(|app| app.run_command(command));
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ if message != 0 && message == TASKBAR_CREATED.with(|id| id.get()) => {
            with_app_or_defer(message, |app| app.tray.add());
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

impl App {
    fn drain_input(&mut self) {
        let (events, seq) = shared().take();
        let state = shared();
        if state.paused.load(Ordering::Relaxed) || state.suspended.load(Ordering::Relaxed) {
            return;
        }
        state.mark_hidden();
        let mut injection = None;
        for event in events {
            if let Some(accepted) = self.session.handle(event) {
                injection = Some(accepted);
            }
        }
        self.remember_forgotten();
        match self.continued_display() {
            Some((consumed, next)) if injection.is_none() => {
                if self.overlay.advance(&consumed, &next) {
                    self.displayed = Some(next);
                } else {
                    self.hide();
                }
            }
            _ => self.hide(),
        }
        if let Some(accepted) = injection
            && !inject::send_replacement(accepted.erase, &accepted.text)
        {
            log::warn!("SendInput rejected the accepted suggestion");
        }
        self.pending_seq = seq;
        unsafe { SetTimer(Some(self.hwnd), TIMER_REFRESH, REFRESH_DELAY_MS, None) };
    }

    fn continued_display(&self) -> Option<(String, String)> {
        let displayed = self.displayed.as_deref()?;
        if self.session.is_correction() || displayed.starts_with(CORRECTION_MARK) {
            return None;
        }
        let next = self.session.suggestion()?;
        let consumed = displayed.strip_suffix(next)?;
        (!consumed.is_empty()).then(|| (consumed.to_owned(), next.to_owned()))
    }

    fn refresh(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_REFRESH) };
        let state = shared();
        if state.paused.load(Ordering::Relaxed) || self.session.is_suspended() {
            return;
        }
        let mut context_caret = None;
        if self.session.needs_context() {
            context_caret = diagnostics::timed("text context read", || self.seed_context());
        }
        let Some(text) = self.display_text() else {
            diagnostics::record_outcome(diagnostics::Outcome::NoPrediction);
            self.hide();
            return;
        };
        match context_caret {
            Some(caret) => self.show_at(&text, Some(caret)),
            None => self
                .caret_worker
                .request(self.pending_seq, unsafe { GetForegroundWindow() }),
        }
    }

    fn on_caret(&mut self) {
        let Some(result) = CaretWorker::take_result() else {
            return;
        };
        let state = shared();
        if result.seq != self.pending_seq || state.current_seq() != self.pending_seq {
            return;
        }
        if state.paused.load(Ordering::Relaxed) || self.session.is_suspended() {
            return;
        }
        match self.display_text() {
            Some(text) => self.show_at(&text, result.caret),
            None => self.hide(),
        }
    }

    fn display_text(&self) -> Option<String> {
        let text = self.session.suggestion()?;
        Some(if self.session.is_correction() {
            format!("{CORRECTION_MARK}{text}")
        } else {
            text.to_owned()
        })
    }

    fn show_at(&mut self, text: &str, caret: Option<caret::CaretRect>) {
        let Some(caret) = caret else {
            diagnostics::record_outcome(diagnostics::Outcome::NoCaret);
            if let Some(path) = focus::process_path(unsafe { GetForegroundWindow() })
                && self.no_caret_apps.insert(path.clone())
            {
                log::info!("no caret position available in {path}");
            }
            self.hide();
            return;
        };
        let state = shared();
        if state.current_seq() != self.pending_seq {
            return;
        }
        if self.overlay.show(text, caret) {
            diagnostics::record_outcome(diagnostics::Outcome::Shown);
            self.displayed = Some(text.to_owned());
            state.mark_visible(self.pending_seq);
        } else {
            self.hide();
        }
    }

    fn seed_context(&mut self) -> Option<caret::CaretRect> {
        let context = self.automation.as_ref().and_then(|automation| {
            match automation.text_context(CONTEXT_CHARS) {
                Ok(context) => context,
                Err(error) => {
                    log::debug!("UI Automation text read failed: {error}");
                    None
                }
            }
        });
        match context {
            Some(context) => {
                self.session.seed(&context.before_caret);
                context.caret
            }
            None => {
                self.session.skip_context();
                None
            }
        }
    }

    fn hide(&mut self) {
        shared().mark_hidden();
        self.overlay.hide();
        self.displayed = None;
    }

    fn on_focus_changed(&mut self) {
        let foreground = unsafe { GetForegroundWindow() };
        let process = focus::process_path(foreground);
        if let Some(path) = &process
            && !focus::is_shell_surface(foreground)
            && !app_name(path).eq_ignore_ascii_case("explorer.exe")
        {
            self.last_app = Some(path.clone());
        }
        let blocked = !self.config.enabled
            || process
                .as_deref()
                .is_some_and(|path| self.config.is_blocked(path));
        let sensitive = blocked || self.focus_is_password(foreground);
        if sensitive {
            self.session.set_suspended(true);
        } else {
            self.session.set_suspended(false);
            self.session.handle(Input::Reset);
        }
        shared().suspended.store(sensitive, Ordering::Relaxed);
        self.hide();
        log::debug!(
            "focus changed: process={} suspended={sensitive}",
            process.as_deref().unwrap_or("?")
        );
    }

    fn focus_is_password(&self, foreground: HWND) -> bool {
        let win32 = caret::focus_info(foreground)
            .is_some_and(|info| focus::is_win32_password_edit(info.focus));
        if win32 {
            return true;
        }
        let Some(automation) = &self.automation else {
            return false;
        };
        match automation.focused_is_password() {
            Ok(is_password) => is_password,
            Err(error) => {
                log::debug!("UI Automation focus query failed: {error}");
                false
            }
        }
    }

    fn remember_forgotten(&mut self) {
        let forgotten = self.session.take_forgotten();
        if forgotten.is_empty() {
            return;
        }
        let mut changed = false;
        for word in &forgotten {
            changed |= self.config.add_never_suggest(word);
        }
        log::info!("forgot {} word(s) on request", forgotten.len());
        if changed && let Err(error) = self.config.save(&self.paths.config) {
            log::error!("failed to save settings: {error}");
        }
        self.persist();
    }

    fn export_words(&self) {
        let stamp = unix_seconds();
        let Some(folder) = self.paths.model.parent() else {
            return;
        };
        let path = folder.join(format!("learned-words-{stamp}.txt"));
        let text: String = self
            .session
            .predictor()
            .model()
            .words_by_count()
            .into_iter()
            .map(|(word, count)| format!("{word}\t{count}\n"))
            .collect();
        match std::fs::write(&path, text) {
            Ok(()) => {
                log::info!("exported learned words to {}", path.display());
                let arguments = HSTRING::from(format!("/select,\"{}\"", path.display()));
                unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        w!("explorer.exe"),
                        &arguments,
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            Err(error) => log::error!("failed to export learned words: {error}"),
        }
    }

    fn reset_model(&mut self) {
        if self.paths.model.exists() {
            let backup = self
                .paths
                .model
                .with_file_name(format!("model.before-reset-{}.bin", unix_seconds()));
            if let Err(error) = std::fs::copy(&self.paths.model, &backup) {
                log::error!("reset cancelled, backup failed: {error}");
                return;
            }
            log::info!("model backed up to {}", backup.display());
        }
        self.session.reset_model();
        self.hide();
        self.persist();
        log::info!("learned words reset");
    }

    fn persist(&mut self) {
        self.session
            .prune_if_larger_than(self.config.max_model_ngrams);
        if !self.session.take_dirty() {
            return;
        }
        if let Err(error) = self
            .session
            .predictor()
            .save(&self.paths.model, &super::sealer(&self.config))
        {
            log::error!(
                "failed to save model to {}: {error}",
                self.paths.model.display()
            );
        }
    }

    fn run_command(&mut self, command: MenuCommand) {
        match command {
            MenuCommand::TogglePause => {
                let paused = !shared().paused.load(Ordering::Relaxed);
                shared().paused.store(paused, Ordering::Relaxed);
                self.session.handle(Input::Reset);
                self.hide();
                self.tray.set_paused(paused);
            }
            MenuCommand::ToggleApp => {
                let Some(path) = self.last_app.clone() else {
                    return;
                };
                let blocked = !self.config.is_blocked(&path);
                self.config.set_blocked(&path, blocked);
                match self.config.save(&self.paths.config) {
                    Ok(()) => log::info!(
                        "suggestions {} in {}",
                        if blocked { "disabled" } else { "enabled" },
                        app_name(&path)
                    ),
                    Err(error) => log::error!("failed to save settings: {error}"),
                }
                self.on_focus_changed();
            }
            MenuCommand::ToggleAutostart => {
                let enabled = !autostart::is_enabled();
                match autostart::set_enabled(enabled) {
                    Ok(()) => {
                        log::info!("start with Windows {}", if enabled { "on" } else { "off" })
                    }
                    Err(error) => log::error!("failed to change start with Windows: {error}"),
                }
            }
            MenuCommand::ExportWords => self.export_words(),
            MenuCommand::ResetModel => self.reset_model(),
            MenuCommand::OpenConfig => {
                let path = HSTRING::from(self.paths.config.as_os_str());
                unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        w!("notepad.exe"),
                        &path,
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            MenuCommand::ReloadConfig => match Config::load_or_create(&self.paths.config) {
                Ok(config) => {
                    self.overlay.apply(&config.overlay);
                    self.session.set_learning(config.learn);
                    self.session.set_predictor_config(config.predictor_config());
                    self.config = config;
                    self.on_focus_changed();
                    log::info!("settings reloaded");
                }
                Err(error) => log::error!("failed to reload settings: {error}"),
            },
            MenuCommand::Exit => {
                self.hide();
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
        }
    }
}
