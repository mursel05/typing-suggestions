use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;

use engine::predictor::Predictor;
use engine::update::{UpdateState, UpdateStatus, Version};
use engine::{
    AppPaths, CaretFollower, CaretRect, Config, Follow, Input, Language, Session, Stats, Toggle,
    app_name, packs,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND,
    GetForegroundWindow, GetWindowThreadProcessId, KillTimer, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SW_SHOWNORMAL, SetTimer, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_COPYDATA, WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::autostart;
use super::caret;
use super::caret_worker::{CaretWorker, Lookup};
use super::diagnostics;
use super::focus::{self, Automation};
use super::inject;
use super::ipc::{self, Command, Request};
use super::overlay::Overlay;
use super::save_dialog;
use super::settings::{self, SettingsAction, SettingsStats, SettingsValues, Switch, UpdateView};
use super::shared::{WM_APP_CARET, WM_APP_INPUT, WM_APP_TRAY, shared};
use super::tray::{self, MenuCommand, Tray};
use super::updater::{self, Folders, Job, Outcome};

const CLASS_NAME: PCWSTR = ipc::CONTROLLER_CLASS;
const WM_APP_FOCUS: u32 = WM_APP + 3;
const WM_APP_MENU: u32 = WM_APP + 5;
const WM_APP_SETTINGS: u32 = WM_APP + 6;
const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 7;
const WM_APP_UPDATE: u32 = WM_APP + 8;
const WM_APP_EXPORT: u32 = WM_APP + 9;
const TIMER_REFRESH: usize = 1;
const TIMER_SAVE: usize = 2;
const TIMER_STATS: usize = 3;
const TIMER_UPDATE: usize = 4;
const UPDATE_FIRST_CHECK_MS: u32 = 60 * 1000;
const UPDATE_TIMER_MS: u32 = 6 * 60 * 60 * 1000;
const TIMER_FOCUS_RETRY: usize = 5;
const TIMER_FOLLOW: usize = 6;
const FOLLOW_INTERVAL_MS: u32 = 50;
const SLOW_FOCUS_RETRY_DELAY_MS: u32 = 2 * 1000;
const FOCUS_RETRY_DELAY_MS: u32 = 500;
const STATS_INTERVAL_MS: u32 = 30 * 1000;
const REFRESH_DELAY_MS: u32 = 30;
const CONTEXT_CHARS: i32 = 400;
const SAVE_INTERVAL_MS: u32 = 5 * 60 * 1000;
const CORRECTION_MARK: &str = "\u{2009}\u{2192} ";

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static FOCUS_MOVED: Cell<bool> = const { Cell::new(false) };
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
    follower: Option<CaretFollower>,
    caret_worker: CaretWorker,
    no_caret_apps: HashSet<String>,
    unchecked_apps: HashSet<String>,
    last_app: Option<String>,
    stats: Stats,
    update_state: UpdateState,
    available_update: Option<Version>,
    update_status: UpdateStatus,
    language_queue: Vec<Language>,
    reported_languages: HashSet<Language>,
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
    let stats = Stats::load(&paths.stats);
    let update_state = UpdateState::load(&paths.update_state);
    let available_update = config
        .check_for_updates
        .then(|| update_state.newer_than_current())
        .flatten();
    let app = App {
        hwnd,
        overlay: Overlay::create(&config.overlay)?,
        tray: Tray::new(hwnd)?,
        paths,
        config,
        session,
        automation: None,
        focus_hooks,
        pending_seq: 0,
        displayed: None,
        follower: None,
        caret_worker: CaretWorker::spawn(hwnd)?,
        no_caret_apps: HashSet::new(),
        unchecked_apps: HashSet::new(),
        last_app: None,
        stats,
        update_state,
        available_update,
        update_status: UpdateStatus::from_available(available_update),
        language_queue: Vec::new(),
        reported_languages: HashSet::new(),
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    shared().set_controller(hwnd);
    unsafe {
        SetTimer(Some(hwnd), TIMER_SAVE, SAVE_INTERVAL_MS, None);
        SetTimer(Some(hwnd), TIMER_STATS, STATS_INTERVAL_MS, None);
        SetTimer(Some(hwnd), TIMER_UPDATE, UPDATE_FIRST_CHECK_MS, None);
        let _ = PostMessageW(Some(hwnd), WM_APP_FOCUS, WPARAM(0), LPARAM(0));
    }
    Ok(hwnd)
}

pub fn open_settings_later(hwnd: HWND) {
    repost(hwnd, WM_APP_OPEN_SETTINGS);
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

fn is_own_window(window: HWND) -> bool {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    process_id == unsafe { GetCurrentProcessId() }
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
    FOCUS_MOVED.with(|moved| moved.set(true));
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
        WM_APP_SETTINGS => {
            with_app_or_defer(message, App::on_settings);
            LRESULT(0)
        }
        WM_APP_OPEN_SETTINGS => {
            with_app_or_defer(message, App::open_settings);
            LRESULT(0)
        }
        WM_APP_UPDATE => {
            with_app_or_defer(message, App::on_update);
            LRESULT(0)
        }
        WM_APP_EXPORT => {
            with_app_or_defer(message, App::on_export_file_chosen);
            LRESULT(0)
        }
        WM_COPYDATA => match unsafe { ipc::decode(lparam) } {
            Some(request) => with_app(|app| app.serve(request)).map_or(LRESULT(0), ipc::reply),
            None => LRESULT(0),
        },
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
                TIMER_FOLLOW => {
                    with_app(App::look_for_caret);
                }
                TIMER_FOCUS_RETRY => repost(hwnd, WM_APP_FOCUS),
                TIMER_STATS => {
                    diagnostics::log_hook_report();
                    with_app(|app| settings::update_stats(&app.settings_stats()));
                }
                TIMER_UPDATE => {
                    with_app(App::on_update_timer);
                }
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
            let menu_state = with_app_or_defer(message, |app| {
                let toggle = app
                    .last_app
                    .as_deref()
                    .map(|path| (app_name(path).to_owned(), app.config.is_blocked(path)));
                (toggle, app.update_label())
            });
            if let Some((app, update)) = menu_state {
                let paused = shared().paused.load(Ordering::Relaxed);
                let toggle = app.as_ref().map(|(name, blocked)| tray::AppToggle {
                    name,
                    blocked: *blocked,
                });
                let state = tray::MenuState {
                    paused,
                    app: toggle,
                    update: update.as_deref(),
                };
                if let Some(command) = tray::show_menu(hwnd, state) {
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
        self.stop_following();
        if FOCUS_MOVED.with(Cell::get) {
            self.session.doubt_field();
        }
        let mut injection = None;
        for event in events {
            if let Some(accepted) = self.session.handle(event) {
                injection = Some(accepted);
            }
            if event == Input::Cycle {
                log::info!(
                    "cycled to {:?}",
                    self.session.suggestion().unwrap_or_default()
                );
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
        if let Some(accepted) = &injection {
            self.stats.record_accepted(&accepted.text, accepted.erase);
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
        if FOCUS_MOVED.with(Cell::get) {
            return;
        }
        let field_check_due = self.session.needs_field_check();
        if field_check_due
            && diagnostics::timed("field check", || {
                self.focus_is_off_limits(unsafe { GetForegroundWindow() })
            })
        {
            self.set_suspended(true);
            unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_FOCUS_RETRY,
                    FOCUS_RETRY_DELAY_MS,
                    None,
                )
            };
            return;
        }
        if field_check_due && state.focus_may_move() {
            return;
        }
        let mut context_caret = None;
        if self.session.needs_context() {
            context_caret = diagnostics::timed("text context read", || self.seed_context());
        }
        if field_check_due {
            self.session.confirm_field();
        }
        let Some(text) = self.display_text() else {
            diagnostics::record_outcome(diagnostics::Outcome::NoPrediction);
            self.hide();
            if self.session.can_offer_on_request() {
                state.mark_offer(self.pending_seq);
            }
            return;
        };
        match context_caret {
            Some((caret, text_ahead)) => {
                if self.show_at(&text, Some(caret), text_ahead) {
                    self.follow(CaretFollower::shown_from_other_source(caret));
                }
            }
            None => self.caret_worker.request(
                self.pending_seq,
                unsafe { GetForegroundWindow() },
                Lookup::Place,
            ),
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
        if matches!(result.lookup, Lookup::Follow { .. }) {
            self.follow_caret(result.caret);
            return;
        }
        match self.display_text() {
            Some(text) => {
                if self.show_at(&text, result.caret, result.text_ahead)
                    && let Some(caret) = result.caret
                {
                    self.follow(CaretFollower::shown_at(caret));
                }
            }
            None => self.hide(),
        }
    }

    fn follow(&mut self, follower: CaretFollower) {
        self.follower = Some(follower);
        unsafe { SetTimer(Some(self.hwnd), TIMER_FOLLOW, FOLLOW_INTERVAL_MS, None) };
    }

    fn stop_following(&mut self) {
        if self.follower.take().is_some() {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOLLOW) };
        }
    }

    fn look_for_caret(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOLLOW) };
        if let Some(follower) = &self.follower {
            self.caret_worker.request(
                self.pending_seq,
                unsafe { GetForegroundWindow() },
                Lookup::Follow {
                    settled_at: follower.settled_at(),
                },
            );
        }
    }

    fn follow_caret(&mut self, seen: Option<CaretRect>) {
        let Some(mut follower) = self.follower else {
            return;
        };
        match follower.observe(seen) {
            Follow::Keep => {}
            Follow::Hide => {
                shared().mark_hidden();
                self.overlay.hide();
            }
            Follow::MoveTo(caret) => {
                let shown = self
                    .displayed
                    .as_deref()
                    .is_some_and(|text| self.overlay.show(text, caret));
                if !shown {
                    self.hide();
                    return;
                }
                shared().mark_visible(self.pending_seq);
            }
        }
        self.follow(follower);
    }

    fn display_text(&self) -> Option<String> {
        let text = self.session.suggestion()?;
        Some(if self.session.is_correction() {
            format!("{CORRECTION_MARK}{text}")
        } else {
            text.to_owned()
        })
    }

    fn show_at(&mut self, text: &str, caret: Option<CaretRect>, text_ahead: bool) -> bool {
        if text_ahead {
            self.hide();
            return false;
        }
        let Some(caret) = caret else {
            diagnostics::record_outcome(diagnostics::Outcome::NoCaret);
            if let Some(path) = focus::process_path(unsafe { GetForegroundWindow() })
                && self.no_caret_apps.insert(path.clone())
            {
                log::info!("no caret position available in {path}");
            }
            self.hide();
            return false;
        };
        let state = shared();
        if state.current_seq() != self.pending_seq {
            return false;
        }
        let is_new = self.displayed.as_deref() != Some(text);
        let shown = self.overlay.show(text, caret);
        if shown {
            diagnostics::record_outcome(diagnostics::Outcome::Shown);
            if is_new {
                self.stats.record_shown();
            }
            self.displayed = Some(text.to_owned());
            state.mark_visible(self.pending_seq);
        } else {
            self.hide();
        }
        shown
    }

    fn seed_context(&mut self) -> Option<(CaretRect, bool)> {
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
                context.caret.map(|caret| (caret, context.text_ahead))
            }
            None => {
                self.session.skip_context();
                None
            }
        }
    }

    fn hide(&mut self) {
        shared().mark_hidden();
        self.stop_following();
        self.overlay.hide();
        self.displayed = None;
    }

    fn set_suspended(&mut self, suspended: bool) {
        self.session.set_suspended(suspended);
        shared().suspended.store(suspended, Ordering::Relaxed);
        self.hide();
    }

    fn on_focus_changed(&mut self) {
        FOCUS_MOVED.with(|moved| moved.set(false));
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOCUS_RETRY) };
        let foreground = unsafe { GetForegroundWindow() };
        let process = focus::process_path(foreground);
        if let Some(path) = &process
            && !focus::is_shell_surface(foreground)
            && !app_name(path).eq_ignore_ascii_case("explorer.exe")
            && !is_own_window(foreground)
        {
            self.last_app = Some(path.clone());
        }
        let blocked = !self.config.enabled
            || process
                .as_deref()
                .is_some_and(|path| self.config.is_blocked(path));
        let sensitive = blocked || self.focus_is_off_limits(foreground);
        self.set_suspended(sensitive);
        self.session.handle(Input::Reset);
        log::debug!(
            "focus changed: process={} suspended={sensitive}",
            process.as_deref().unwrap_or("?")
        );
    }

    fn focus_is_off_limits(&mut self, foreground: HWND) -> bool {
        let win32 = caret::focus_info(foreground)
            .is_some_and(|info| focus::is_win32_password_edit(info.focus));
        if win32 {
            return true;
        }
        match self.query_focus() {
            Ok(off_limits) => off_limits,
            Err(error) => {
                self.report_unchecked(foreground, &error);
                let delay = if focus::timed_out(&error) {
                    SLOW_FOCUS_RETRY_DELAY_MS
                } else {
                    FOCUS_RETRY_DELAY_MS
                };
                unsafe { SetTimer(Some(self.hwnd), TIMER_FOCUS_RETRY, delay, None) };
                true
            }
        }
    }

    fn query_focus(&mut self) -> windows::core::Result<bool> {
        let automation = match self.automation.take() {
            Some(automation) => automation,
            None => Automation::new()?,
        };
        self.automation.insert(automation).focused_is_off_limits()
    }

    fn report_unchecked(&mut self, foreground: HWND, error: &windows::core::Error) {
        let app = focus::process_path(foreground).unwrap_or_else(|| "?".to_owned());
        if !self.unchecked_apps.contains(&app) {
            log::warn!("paused in {app} until its focused field can be checked: {error}");
            self.unchecked_apps.insert(app);
        }
    }

    fn settings_values(&self) -> SettingsValues {
        SettingsValues {
            enabled: self.config.enabled,
            learn: self.config.learn,
            base_dictionary: self.config.base_dictionary,
            languages: self.config.languages.clone(),
            typo_correction: self.config.typo_correction,
            autostart: autostart::is_enabled(),
            check_for_updates: self.config.check_for_updates,
        }
    }

    fn settings_stats(&self) -> SettingsStats {
        SettingsStats {
            shown: self.stats.shown,
            accepted: self.stats.accepted,
            acceptance_percent: self
                .stats
                .acceptance_rate()
                .map(|rate| (rate * 100.0).round() as u32),
            characters_saved: self.stats.characters_saved,
            words_learned: self.session.predictor().model().words_by_count().len(),
        }
    }

    fn update_view(&self) -> UpdateView {
        UpdateView {
            status: self.update_status,
            installed: updater::installed_by_setup(),
        }
    }

    fn set_update_status(&mut self, status: UpdateStatus) {
        self.update_status = status;
        settings::set_update(self.update_view());
    }

    fn open_settings(&mut self) {
        settings::set_update(self.update_view());
        if let Err(error) = settings::open(
            self.hwnd,
            WM_APP_SETTINGS,
            self.settings_values(),
            &self.settings_stats(),
        ) {
            log::error!("failed to open settings: {error}");
        }
    }

    fn on_settings(&mut self) {
        for action in settings::take_actions() {
            match action {
                SettingsAction::Set(switch, on) => self.change_setting(switch, on),
                SettingsAction::CheckForUpdates => {
                    if self.start_update_job(Job::Check { manual: true }) {
                        self.set_update_status(UpdateStatus::Checking);
                    }
                }
                SettingsAction::InstallUpdate => self.install_update(),
                SettingsAction::ExportWords(window) => {
                    save_dialog::ask_for_text_file(window, self.hwnd, WM_APP_EXPORT);
                }
                SettingsAction::ResetModel => {
                    self.reset_model();
                    settings::update_stats(&self.settings_stats());
                }
                SettingsAction::ReloadConfig => self.reload_config(),
                SettingsAction::EditConfigFile => self.edit_config_file(),
            }
        }
    }

    fn change_setting(&mut self, switch: Switch, on: bool) {
        match switch {
            Switch::Config(toggle) => self.config.set(toggle, on),
            Switch::Language(language) => self.config.set_language(language, on),
            Switch::Autostart => {
                if let Err(error) = autostart::set_enabled(on) {
                    log::error!("failed to change start with Windows: {error}");
                }
            }
        }
        if switch == Switch::Config(Toggle::CheckForUpdates) {
            self.available_update = self
                .config
                .check_for_updates
                .then(|| self.update_state.newer_than_current())
                .flatten();
            if !self.update_status.is_busy() {
                self.set_update_status(UpdateStatus::from_available(self.available_update));
            }
        }
        self.save_config();
        self.session.set_learning(self.config.learn);
        let languages_changed = matches!(
            switch,
            Switch::Language(_) | Switch::Config(Toggle::BaseDictionary | Toggle::CheckForUpdates)
        );
        if languages_changed {
            for (language, error) in
                packs::load_configured(&self.paths.languages, &self.config.languages)
            {
                log::warn!("could not load the {language:?} language files: {error}");
            }
        }
        self.session
            .set_predictor_config(self.config.predictor_config());
        if languages_changed {
            self.reported_languages.clear();
            self.queue_languages();
        }
        self.on_focus_changed();
        settings::refresh(&self.settings_values(), &self.settings_stats());
        log::info!("settings saved from the settings window");
    }

    fn serve(&mut self, request: Request) -> usize {
        let Request { command, entries } = request;
        let served = match command {
            Command::Add => {
                let mut added = 0;
                let mut config_changed = false;
                for entry in &entries {
                    added += self.session.add(entry);
                    config_changed |= self.config.allow_suggesting(entry);
                }
                if config_changed {
                    self.save_config();
                }
                log::info!("added {added} word(s) from the command line");
                added
            }
            Command::Learn => {
                for text in &entries {
                    self.session.learn_text(text);
                }
                log::info!("learned {} text(s) from the command line", entries.len());
                entries.len()
            }
            Command::Forget => {
                let mut forgotten = 0;
                let mut config_changed = false;
                for word in &entries {
                    forgotten += usize::from(self.session.forget_word(word));
                    config_changed |= self.config.add_never_suggest(word);
                }
                if config_changed {
                    self.save_config();
                }
                log::info!("forgot {forgotten} word(s) from the command line");
                forgotten
            }
            Command::ShowSettings => {
                open_settings_later(self.hwnd);
                return 0;
            }
        };
        self.hide();
        self.persist();
        served
    }

    fn save_config(&self) {
        if let Err(error) = self.config.save(&self.paths.config) {
            log::error!("failed to save settings: {error}");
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

    fn on_export_file_chosen(&mut self) {
        if let Some(path) = save_dialog::take_chosen() {
            self.export_words(&path);
        }
    }

    fn export_words(&self, path: &Path) {
        let text: String = self
            .session
            .predictor()
            .model()
            .words_by_count()
            .into_iter()
            .map(|(word, count)| format!("{word}\t{count}\n"))
            .collect();
        match std::fs::write(path, text) {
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
            Err(error) => {
                log::error!("failed to export learned words: {error}");
                self.notify("Words not exported", &error.to_string());
            }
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
        if let Err(error) = self.stats.save_if_changed(&self.paths.stats) {
            log::warn!("failed to save stats: {error}");
        }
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
            MenuCommand::OpenSettings => self.open_settings(),
            MenuCommand::InstallUpdate => self.install_update(),
            MenuCommand::Exit => {
                self.hide();
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
        }
    }
    fn edit_config_file(&self) {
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

    fn reload_config(&mut self) {
        match Config::load_or_create(&self.paths.config) {
            Ok(config) => {
                self.overlay.apply(&config.overlay);
                self.session.set_learning(config.learn);
                for (language, error) in
                    packs::load_configured(&self.paths.languages, &config.languages)
                {
                    log::warn!("could not load the {language:?} language files: {error}");
                }
                self.session.set_predictor_config(config.predictor_config());
                self.config = config;
                self.on_focus_changed();
                if self.config.check_for_updates {
                    self.queue_languages();
                }
                settings::refresh(&self.settings_values(), &self.settings_stats());
                log::info!("settings reloaded");
            }
            Err(error) => {
                log::error!("failed to reload settings: {error}");
                self.notify("Settings not reloaded", &error.to_string());
            }
        }
    }

    fn notify(&self, title: &str, text: &str) {
        self.tray
            .notify(shared().paused.load(Ordering::Relaxed), title, text);
    }

    fn update_label(&self) -> Option<String> {
        self.available_update.map(|version| {
            if updater::installed_by_setup() {
                format!("Install update {version}")
            } else {
                format!("Download update {version}...")
            }
        })
    }

    fn on_update_timer(&mut self) {
        unsafe { SetTimer(Some(self.hwnd), TIMER_UPDATE, UPDATE_TIMER_MS, None) };
        if !self.config.check_for_updates {
            self.report_missing_languages();
            return;
        }
        if self.update_state.is_due(unix_seconds()) {
            self.start_update_job(Job::Check { manual: false });
        }
        self.queue_languages();
    }

    fn needed_languages(&self) -> Vec<Language> {
        if !self.config.base_dictionary {
            return Vec::new();
        }
        packs::needed(
            &self.paths.languages,
            &self.config.languages,
            &Version::current().to_string(),
            self.config.check_for_updates,
        )
    }

    fn report_missing_languages(&mut self) {
        for language in self.needed_languages() {
            if self.reported_languages.insert(language) {
                self.notify(
                    "Language not downloaded",
                    &format!(
                        "{} is turned on but not downloaded. Open Settings, then turn it off and on to download it.",
                        language.name()
                    ),
                );
            }
        }
    }

    fn queue_languages(&mut self) {
        self.language_queue = self.needed_languages();
        self.start_next_language();
    }

    fn start_next_language(&mut self) {
        let Some(&language) = self.language_queue.first() else {
            return;
        };
        if !self.spawn_update_job(Job::Language { language }) {
            return;
        }
        self.language_queue.remove(0);
        if language.pack().is_none() && !self.reported_languages.contains(&language) {
            self.notify(
                "Downloading language",
                &format!("Downloading the {} files.", language.name()),
            );
        }
    }

    fn on_language_ready(&mut self, language: Language) {
        let newly_added = language.pack().is_none();
        if let Err(error) = packs::load(&self.paths.languages, language) {
            log::error!("could not load the downloaded {language:?} language files: {error}");
            return;
        }
        self.session
            .set_predictor_config(self.config.predictor_config());
        self.hide();
        settings::update_language_labels();
        log::info!("the {language:?} language files are installed");
        if newly_added {
            self.notify(
                "Language ready",
                &format!("{} suggestions are on.", language.name()),
            );
        }
    }

    fn spawn_update_job(&self, job: Job) -> bool {
        let folders = Folders {
            downloads: self.paths.downloads.clone(),
            languages: self.paths.languages.clone(),
        };
        updater::spawn(self.hwnd, WM_APP_UPDATE, job, folders)
    }

    fn start_update_job(&mut self, job: Job) -> bool {
        let started = self.spawn_update_job(job);
        if !started && job != (Job::Check { manual: false }) {
            self.notify(
                "Typing Suggestions",
                "A download or update check is already running.",
            );
        }
        started
    }

    fn install_update(&mut self) {
        let Some(version) = self.available_update else {
            return;
        };
        if !updater::installed_by_setup() {
            let page = HSTRING::from(version.page_url());
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    &page,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
            return;
        }
        if self.start_update_job(Job::Install { version }) {
            self.set_update_status(UpdateStatus::Downloading(version));
            self.notify(
                "Downloading update",
                &format!(
                    "Typing Suggestions {version} is downloading. It installs and restarts by itself."
                ),
            );
        }
    }

    fn on_update(&mut self) {
        let Some(outcome) = updater::take_outcome() else {
            return;
        };
        match outcome {
            Outcome::Checked { latest, manual } => {
                log::info!("latest release is {latest}");
                self.update_state.record_check(unix_seconds(), latest);
                if let Err(error) = self.update_state.save(&self.paths.update_state) {
                    log::warn!("failed to save update state: {error}");
                }
                let newer = self.update_state.newer_than_current();
                let newly_found = newer.is_some() && newer != self.available_update;
                self.available_update = newer;
                self.set_update_status(
                    newer.map_or(UpdateStatus::UpToDate, UpdateStatus::Available),
                );
                match newer {
                    Some(version) if newly_found || manual => self.notify(
                        "Update available",
                        &format!(
                            "Typing Suggestions {version} is available. Install it from Settings or the tray icon."
                        ),
                    ),
                    None if manual => self.notify(
                        "No update",
                        &format!("You have the latest version ({}).", Version::current()),
                    ),
                    _ => {}
                }
            }
            Outcome::Downloaded { version, installer } => {
                log::info!(
                    "verified the {version} installer at {}",
                    installer.display()
                );
                self.persist();
                if let Err(error) = updater::launch_installer(&installer) {
                    log::error!("failed to start the installer: {error:#}");
                    self.set_update_status(UpdateStatus::InstallFailed(version));
                    self.notify("Update failed", &format!("{error:#}"));
                }
            }
            Outcome::LanguageReady { language } => self.on_language_ready(language),
            Outcome::Failed { job, error } => {
                log::warn!("update job {job:?} failed: {error}");
                match job {
                    Job::Check { manual: false } => {}
                    Job::Language { language } => {
                        if language.pack().is_none() && self.reported_languages.insert(language) {
                            self.notify(
                                "Language download failed",
                                &format!("{}: {error}", language.name()),
                            );
                        }
                    }
                    Job::Check { manual: true } => {
                        self.set_update_status(
                            self.available_update
                                .map_or(UpdateStatus::CheckFailed, UpdateStatus::Available),
                        );
                        self.notify("Update failed", &error);
                    }
                    Job::Install { version } => {
                        self.set_update_status(UpdateStatus::InstallFailed(version));
                        self.notify("Update failed", &error);
                    }
                }
            }
        }
        self.start_next_language();
    }
}
