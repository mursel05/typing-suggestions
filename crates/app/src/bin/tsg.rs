use std::ffi::OsString;
use std::process::{Command, ExitCode, Stdio};

const APP_EXE: &str = if cfg!(windows) {
    "typing-suggestions.exe"
} else {
    "typing-suggestions"
};

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        args.push("help".into());
    }
    let app = match std::env::current_exe() {
        Ok(exe) => exe.with_file_name(APP_EXE),
        Err(error) => {
            eprintln!("tsg: cannot locate {APP_EXE}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut command = Command::new(&app);
    command.args(&args);
    let status = command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();
    match status {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(error) => {
            eprintln!("tsg: failed to run {}: {error}", app.display());
            ExitCode::FAILURE
        }
    }
}
