use std::fs;
use std::path::{Path, PathBuf};

const NETWORK_CRATES: &[&str] = &[
    "reqwest",
    "hyper",
    "ureq",
    "curl",
    "isahc",
    "attohttpc",
    "surf",
    "tokio",
    "async-std",
    "mio",
    "socket2",
    "native-tls",
    "rustls",
    "openssl",
    "h2",
    "tungstenite",
    "sentry",
    "opentelemetry",
];

const NETWORK_SOURCE_MARKERS: &[&str] = &[
    "std::net",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "Win32_Networking",
    "Win32::Networking",
    "WinHttp",
    "WinInet",
    "InternetOpen",
    "URLDownloadToFile",
];

const UPDATER: &str = "crates/app/src/win/updater.rs";
const UPDATER_MARKERS: &[&str] = &["Win32::Networking", "WinHttp"];
const WINHTTP_FEATURE: &str = "\"Win32_Networking_WinHttp\",";
const UPDATER_USERS: &[&str] = &[
    "crates/app/src/win/controller.rs",
    "crates/app/src/win/cli.rs",
];
const TYPING_DATA_NAMES: &[&str] = &[
    "Session",
    "Predictor",
    "predictor",
    "Input",
    "shared",
    "keyboard",
    "caret",
    "focus",
    "Stats",
    "Config",
    "model",
    "learn",
    "clipboard",
    "Clipboard",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn collect_sources(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, found);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "rs" || extension == "toml")
        {
            found.push(path);
        }
    }
}

#[test]
fn no_networking_crate_is_in_the_dependency_tree() {
    let lock = fs::read_to_string(workspace().join("Cargo.lock")).unwrap();
    let packages: Vec<&str> = lock
        .lines()
        .filter_map(|line| line.strip_prefix("name = \""))
        .filter_map(|rest| rest.strip_suffix('"'))
        .collect();
    assert!(!packages.is_empty());
    for package in packages {
        assert!(
            !NETWORK_CRATES.contains(&package),
            "{package} can open network connections; keystroke data must stay on this PC"
        );
    }
}

#[test]
fn no_source_file_uses_network_apis() {
    let mut sources = Vec::new();
    for crate_folder in ["crates/predictor", "crates/engine/src", "crates/app"] {
        collect_sources(&workspace().join(crate_folder), &mut sources);
    }
    sources.push(workspace().join("Cargo.toml"));
    assert!(sources.len() > 10);
    let this_file = Path::new(file!()).file_name().unwrap();
    for source in sources {
        if source.file_name() == Some(this_file) {
            continue;
        }
        let mut text = fs::read_to_string(&source).unwrap();
        let updater = source.ends_with(UPDATER);
        if source.ends_with("crates/app/Cargo.toml") {
            assert_eq!(text.matches(WINHTTP_FEATURE).count(), 1);
            text = text.replace(WINHTTP_FEATURE, "");
        }
        for marker in NETWORK_SOURCE_MARKERS {
            if updater && UPDATER_MARKERS.contains(marker) {
                continue;
            }
            assert!(
                !text.contains(marker),
                "{} uses {marker}; keystroke data must stay on this PC",
                source.display()
            );
        }
    }
}

fn updater_source() -> String {
    fs::read_to_string(workspace().join(UPDATER)).unwrap()
}

#[test]
fn the_updater_never_touches_typing_data() {
    let source = updater_source();
    for name in TYPING_DATA_NAMES {
        assert!(
            !source.contains(name),
            "{UPDATER} mentions {name}; the update check must stay separate from typing data"
        );
    }
}

#[test]
fn the_updater_sends_nothing_but_a_plain_get_to_trusted_hosts() {
    let source = updater_source();
    assert_eq!(source.matches("WinHttpConnect(").count(), 1);
    assert_eq!(source.matches("WinHttpSendRequest(").count(), 1);
    assert!(source.contains("WinHttpSendRequest(request.0, None, None, 0, 0, 0)"));
    assert!(source.contains("w!(\"GET\")"));
    assert!(!source.contains("w!(\"POST\")") && !source.contains("w!(\"PUT\")"));
    assert!(source.contains("WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES"));
    assert!(source.contains("update::parse_trusted_url(&location)"));
    assert!(source.contains("unsafe { WinHttpConnect(self.0.0, &host,"));
    assert!(source.contains("let host = HSTRING::from(url.host.as_str());"));
}

#[test]
fn only_the_tray_controller_and_cli_use_the_updater() {
    let mut sources = Vec::new();
    collect_sources(&workspace().join("crates"), &mut sources);
    for source in sources {
        let text = fs::read_to_string(&source).unwrap();
        let exempt =
            source.ends_with(UPDATER) || source.file_name() == Path::new(file!()).file_name();
        if exempt || !text.contains("updater::") {
            continue;
        }
        assert!(
            UPDATER_USERS.iter().any(|user| source.ends_with(user)),
            "{} uses the updater; only {UPDATER_USERS:?} may",
            source.display()
        );
    }
}
