mod autostart;
mod caret;
mod caret_worker;
mod cli;
mod controller;
mod dark_menu;
mod diagnostics;
mod dpapi;
mod focus;
mod icon;
mod inject;
mod ipc;
mod keyboard;
mod overlay;
mod save_dialog;
mod settings;
mod shared;
mod tray;
mod updater;

use std::fs::{self, OpenOptions};
use std::mem::size_of;
use std::time::{Duration, Instant};

use anyhow::Context;
use engine::predictor::Predictor;
use engine::{AppPaths, Config, packs};
use simplelog::{LevelFilter, WriteLogger};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};
use windows::core::{PCWSTR, w};

const INSTANCE_MUTEX: PCWSTR = w!("Local\\TypingSuggestions.SingleInstance");
const FIND_RUNNING_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Launch {
    Interactive,
    Background,
}

pub fn main() -> anyhow::Result<()> {
    let paths = AppPaths::resolve()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run(paths, Launch::Interactive),
        Some("--background") => run(paths, Launch::Background),
        Some(_) => {
            attach_console();
            cli::run(&paths, &args)
        }
    }
}

pub(crate) struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn claim_instance() -> anyhow::Result<Option<Instance>> {
    let handle = unsafe { CreateMutexW(None, true, INSTANCE_MUTEX)? };
    let instance = Instance(handle);
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(None);
    }
    Ok(Some(instance))
}

fn show_running_settings() {
    let deadline = Instant::now() + FIND_RUNNING_TIMEOUT;
    loop {
        if let Some(window) = ipc::running_app() {
            if ipc::send(window, ipc::Command::ShowSettings, &[]).is_none() {
                log::warn!("the running instance did not answer");
            }
            return;
        }
        if Instant::now() >= deadline {
            log::warn!("another instance holds the lock but has no window");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn attach_console() {
    let inherited = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
        .is_ok_and(|handle| !handle.is_invalid() && !handle.0.is_null());
    if !inherited {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

fn init_logging(paths: &AppPaths) -> anyhow::Result<()> {
    if let Some(parent) = paths.log.parent() {
        fs::create_dir_all(parent)?;
    }
    let level = if cfg!(debug_assertions) {
        LevelFilter::Debug
    } else {
        LevelFilter::Info
    };
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&paths.log)?;
    WriteLogger::init(level, simplelog::Config::default(), file)?;
    Ok(())
}

fn disable_power_throttling() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    let result = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            std::ptr::from_ref(&state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if let Err(error) = result {
        log::warn!("could not opt out of power throttling: {error}");
    }
}

pub(crate) fn load_predictor(paths: &AppPaths, config: &Config) -> anyhow::Result<Predictor> {
    for (language, error) in packs::load_configured(&paths.languages, &config.languages) {
        log::warn!("could not load the {language:?} language files: {error}");
    }
    let sealer = sealer(config);
    let (predictor, unreadable) =
        Predictor::load_or_recover(&paths.model, config.predictor_config(), &sealer)
            .with_context(|| format!("failed to load model from {}", paths.model.display()))?;
    if let Some(aside) = unreadable {
        log::warn!(
            "the learned model could not be read and was moved to {}; starting with an empty model",
            aside.display()
        );
    }
    let stored_plain = fs::read(&paths.model).is_ok_and(|stored| !dpapi::is_sealed(&stored));
    if config.encrypt_model && stored_plain {
        predictor
            .save(&paths.model, &sealer)
            .with_context(|| format!("failed to encrypt model at {}", paths.model.display()))?;
        log::info!("encrypted existing model with DPAPI");
    }
    Ok(predictor)
}

pub(crate) fn sealer(config: &Config) -> dpapi::Dpapi {
    dpapi::Dpapi {
        encrypt: config.encrypt_model,
    }
}

fn run(paths: AppPaths, launch: Launch) -> anyhow::Result<()> {
    init_logging(&paths)?;
    let Some(_instance) = claim_instance()? else {
        log::info!("another instance is already running");
        if launch == Launch::Interactive {
            show_running_settings();
        }
        return Ok(());
    };
    autostart::upgrade_legacy();
    disable_power_throttling();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }

    let config = Config::load_or_create(&paths.config)?;
    let predictor = load_predictor(&paths, &config)?;
    log::info!(
        "starting with {} learned words (base dictionary {}), config at {}",
        predictor.model().vocabulary_size(),
        if config.base_dictionary {
            format!("{:?}", config.languages)
        } else {
            "off".to_owned()
        },
        paths.config.display()
    );

    let controller = controller::create(paths, config, predictor)?;
    if launch == Launch::Interactive {
        controller::open_settings_later(controller);
    }
    let hooks = keyboard::HookThread::spawn()?;

    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if !settings::handle_dialog_message(&message) {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    hooks.stop();
    controller::shutdown();
    unsafe { CoUninitialize() };
    log::info!("stopped");
    Ok(())
}
