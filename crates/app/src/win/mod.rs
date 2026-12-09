mod autostart;
mod caret;
mod caret_worker;
mod controller;
mod diagnostics;
mod dpapi;
mod focus;
mod inject;
mod keyboard;
mod overlay;
mod settings;
mod shared;
mod tray;

use std::fs::{self, OpenOptions};
use std::mem::size_of;
use std::path::PathBuf;

use anyhow::Context;
use engine::predictor::Predictor;
use engine::{AppPaths, Config};
use simplelog::{LevelFilter, WriteLogger};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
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
use windows::core::w;

pub fn main() -> anyhow::Result<()> {
    let paths = AppPaths::resolve()?;
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => run(paths),
        Some("train") => {
            attach_console();
            train(&paths, args.map(PathBuf::from).collect())
        }
        Some("stats") => {
            attach_console();
            stats(&paths)
        }
        Some("forget") => {
            attach_console();
            forget(&paths, args.collect())
        }
        Some(other) => {
            attach_console();
            anyhow::bail!(
                "unknown command `{other}`; expected `train <files...>`, `forget <words...>` or `stats`"
            )
        }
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

fn load_predictor(paths: &AppPaths, config: &Config) -> anyhow::Result<Predictor> {
    let sealer = sealer(config);
    let predictor = Predictor::load_or_default(&paths.model, config.predictor_config(), &sealer)
        .with_context(|| format!("failed to load model from {}", paths.model.display()))?;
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

fn run(paths: AppPaths) -> anyhow::Result<()> {
    init_logging(&paths)?;
    let _instance =
        unsafe { CreateMutexW(None, true, w!("Local\\TypingSuggestions.SingleInstance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        log::info!("another instance is already running");
        return Ok(());
    }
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

    controller::create(paths, config, predictor)?;
    let hooks = keyboard::HookThread::spawn()?;

    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    hooks.stop();
    controller::shutdown();
    unsafe { CoUninitialize() };
    log::info!("stopped");
    Ok(())
}

fn train(paths: &AppPaths, files: Vec<PathBuf>) -> anyhow::Result<()> {
    anyhow::ensure!(
        !files.is_empty(),
        "usage: typing-suggestions train <file> [file...]"
    );
    let config = Config::load_or_create(&paths.config)?;
    let mut predictor = load_predictor(paths, &config)?;
    for file in &files {
        let bytes = fs::read(file).with_context(|| format!("failed to read {}", file.display()))?;
        predictor.learn(&String::from_utf8_lossy(&bytes));
        println!("learned {}", file.display());
    }
    predictor.save(&paths.model, &sealer(&config))?;
    println!(
        "model saved to {} ({} words)",
        paths.model.display(),
        predictor.model().vocabulary_size()
    );
    Ok(())
}

fn forget(paths: &AppPaths, words: Vec<String>) -> anyhow::Result<()> {
    anyhow::ensure!(
        !words.is_empty(),
        "usage: typing-suggestions forget <word> [word...]"
    );
    let _instance =
        unsafe { CreateMutexW(None, true, w!("Local\\TypingSuggestions.SingleInstance"))? };
    anyhow::ensure!(
        unsafe { GetLastError() } != ERROR_ALREADY_EXISTS,
        "typing-suggestions is running; exit it from the tray first so it does not overwrite the model"
    );
    let config = Config::load_or_create(&paths.config)?;
    let mut predictor = load_predictor(paths, &config)?;
    for word in &words {
        if predictor.forget(word) {
            println!("forgot {word}");
        } else {
            println!("not learned: {word}");
        }
    }
    predictor.save(&paths.model, &sealer(&config))?;
    println!(
        "model saved to {} ({} words)",
        paths.model.display(),
        predictor.model().vocabulary_size()
    );
    Ok(())
}

fn stats(paths: &AppPaths) -> anyhow::Result<()> {
    let config = Config::load_or_create(&paths.config)?;
    let predictor = load_predictor(paths, &config)?;
    println!("model: {}", paths.model.display());
    println!("config: {}", paths.config.display());
    println!("words: {}", predictor.model().vocabulary_size());
    println!("n-gram entries: {}", predictor.model().ngram_entries());
    Ok(())
}
