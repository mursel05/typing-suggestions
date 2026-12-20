use std::fs;
use std::path::Path;
use std::process::Command as Process;

use anyhow::Context;
use engine::predictor::{Model, Predictor};
use engine::update::Version;
use engine::{AppPaths, Config};

use super::ipc::{self, Command};
use super::updater;
use super::{claim_instance, load_predictor, sealer};

const USAGE: &str = "\
Usage: tsg <command> [arguments]

Commands:
  add <word or phrase>...   Teach words so they are suggested right away.
                            Quote a phrase to keep it together:
                            tsg add you@example.com \"best regards\"
  train <file>...           Learn from text files
  forget <word>...          Forget words and never suggest them again
  stats                     Show the model size and file locations
  settings                  Open the settings window (starts the app if needed)
  start                     Start the app in the tray
  update [--check]          Install the newest release from GitHub
                            (--check only shows whether one exists)
  help                      Show this help";

pub fn run(paths: &AppPaths, args: &[String]) -> anyhow::Result<()> {
    let (command, rest) = args.split_first().context(USAGE)?;
    match command.as_str() {
        "add" => add(paths, rest),
        "train" => train(paths, rest),
        "forget" => forget(paths, rest),
        "stats" => stats(paths),
        "settings" => settings(),
        "start" => start(),
        "update" => update(paths, rest),
        "help" | "--help" | "-h" | "/?" => {
            println!(
                "Typing Suggestions {}\n\n{USAGE}",
                env!("CARGO_PKG_VERSION")
            );
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("typing-suggestions {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => anyhow::bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

fn add(paths: &AppPaths, entries: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !entries.is_empty(),
        "usage: tsg add <word or phrase>...  (quote a phrase to keep it together)"
    );
    let mut accepted = Vec::new();
    for entry in entries {
        let words = Model::new().add_phrase(entry, 1);
        if words == 0 {
            println!("skipped {entry}: numbers-only and very long entries are never learned");
        } else {
            accepted.push(entry.clone());
        }
    }
    if accepted.is_empty() {
        return Ok(());
    }
    if let Some(window) = ipc::running_app() {
        send(window, Command::Add, &accepted)?;
    } else {
        edit_offline(paths, |config, predictor| {
            let mut config_changed = false;
            for entry in &accepted {
                predictor.add(entry);
                config_changed |= config.allow_suggesting(entry);
            }
            config_changed
        })?;
    }
    for entry in &accepted {
        println!("added {entry}");
    }
    Ok(())
}

fn train(paths: &AppPaths, files: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(!files.is_empty(), "usage: tsg train <file>...");
    let mut texts = Vec::with_capacity(files.len());
    for file in files {
        let bytes = fs::read(file).with_context(|| format!("failed to read {file}"))?;
        texts.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    if let Some(window) = ipc::running_app() {
        send(window, Command::Learn, &texts)?;
    } else {
        edit_offline(paths, |_, predictor| {
            for text in &texts {
                predictor.learn(text);
            }
            false
        })?;
    }
    for file in files {
        println!("learned {file}");
    }
    Ok(())
}

fn forget(paths: &AppPaths, words: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(!words.is_empty(), "usage: tsg forget <word>...");
    if let Some(window) = ipc::running_app() {
        let forgotten = send(window, Command::Forget, words)?;
        println!(
            "forgot {forgotten} of {} word(s); none of them will be suggested again",
            words.len()
        );
        return Ok(());
    }
    edit_offline(paths, |config, predictor| {
        let mut config_changed = false;
        for word in words {
            if predictor.forget(word) {
                println!("forgot {word}");
            } else {
                println!("not learned: {word} (it will not be suggested either way)");
            }
            config_changed |= config.add_never_suggest(word);
        }
        config_changed
    })
}

fn stats(paths: &AppPaths) -> anyhow::Result<()> {
    let config = Config::load_or_create(&paths.config)?;
    let predictor = load_predictor(paths, &config)?;
    let running = if ipc::running_app().is_some() {
        "running (counts may lag up to 5 minutes behind)"
    } else {
        "not running"
    };
    println!("app: {running}");
    println!("model: {}", paths.model.display());
    println!("config: {}", paths.config.display());
    println!("words: {}", predictor.model().vocabulary_size());
    println!("n-gram entries: {}", predictor.model().ngram_entries());
    Ok(())
}

fn settings() -> anyhow::Result<()> {
    if let Some(window) = ipc::running_app() {
        ipc::send(window, Command::ShowSettings, &[])
            .context("Typing Suggestions did not answer; try again")?;
        return Ok(());
    }
    launch(&[])
}

fn start() -> anyhow::Result<()> {
    if ipc::running_app().is_some() {
        println!("Typing Suggestions is already running");
        return Ok(());
    }
    launch(&["--background"])?;
    println!("Typing Suggestions started in the tray");
    Ok(())
}

fn update(paths: &AppPaths, options: &[String]) -> anyhow::Result<()> {
    let check_only = match options {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => anyhow::bail!("usage: tsg update [--check]"),
    };
    let current = Version::current();
    let latest = updater::latest_release()?;
    if latest <= current {
        println!("Typing Suggestions {current} is up to date (latest release: {latest})");
        return Ok(());
    }
    println!("Typing Suggestions {latest} is available (installed: {current})");
    if check_only {
        return Ok(());
    }
    if !updater::installed_by_setup() {
        println!(
            "This copy was not installed with the installer; download it from {}",
            latest.page_url()
        );
        return Ok(());
    }
    let installer = updater::download(latest, &paths.downloads)?;
    println!("checksum verified: {}", installer.display());
    updater::launch_installer(&installer)?;
    println!("the installer is running; Typing Suggestions restarts when it finishes");
    Ok(())
}

fn launch(args: &[&str]) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    Process::new(&exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("failed to start {}", exe.display()))?;
    Ok(())
}

fn send(
    window: windows::Win32::Foundation::HWND,
    command: Command,
    entries: &[String],
) -> anyhow::Result<usize> {
    ipc::send(window, command, entries)
        .context("Typing Suggestions is busy or did not answer; try again in a moment")
}

fn edit_offline(
    paths: &AppPaths,
    edit: impl FnOnce(&mut Config, &mut Predictor) -> bool,
) -> anyhow::Result<()> {
    let Some(_instance) = claim_instance()? else {
        anyhow::bail!("Typing Suggestions is starting or stopping; try again in a moment");
    };
    let mut config = Config::load_or_create(&paths.config)?;
    let mut predictor = load_predictor(paths, &config)?;
    if edit(&mut config, &mut predictor) {
        config.save(&paths.config)?;
    }
    predictor.save(&paths.model, &sealer(&config))?;
    print_saved(&paths.model, &predictor);
    Ok(())
}

fn print_saved(model: &Path, predictor: &Predictor) {
    println!(
        "model saved to {} ({} words)",
        model.display(),
        predictor.model().vocabulary_size()
    );
}
