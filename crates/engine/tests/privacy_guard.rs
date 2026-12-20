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
        let text = fs::read_to_string(&source).unwrap();
        for marker in NETWORK_SOURCE_MARKERS {
            assert!(
                !text.contains(marker),
                "{} uses {marker}; keystroke data must stay on this PC",
                source.display()
            );
        }
    }
}
