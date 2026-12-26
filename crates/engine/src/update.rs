use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const REPOSITORY: &str = "mursel05/typing-suggestions";
pub const RELEASES_HOST: &str = "github.com";
pub const CHECKSUMS_FILE: &str = "SHA256SUMS.txt";
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const MAX_CHECKSUMS_BYTES: usize = 16 * 1024;
pub const MAX_INSTALLER_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_LANGUAGE_FILE_BYTES: usize = 32 * 1024 * 1024;

const TRUSTED_HOSTS: &[&str] = &[
    RELEASES_HOST,
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty() && part.len() <= 9 && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<u32>().ok())
                .flatten()
        });
        let version = Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the package version is MAJOR.MINOR.PATCH")
    }

    pub fn tag(self) -> String {
        format!("v{self}")
    }

    pub fn installer_name(self) -> String {
        format!("typing-suggestions-{}-setup.exe", self.tag())
    }

    pub fn asset_path(self, file_name: &str) -> String {
        format!("/{REPOSITORY}/releases/download/{}/{file_name}", self.tag())
    }

    pub fn page_url(self) -> String {
        format!(
            "https://{RELEASES_HOST}/{REPOSITORY}/releases/tag/{}",
            self.tag()
        )
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

pub fn language_asset_name(code: &str, file_name: &str) -> String {
    format!("lang-{code}-{file_name}")
}

pub fn latest_release_path() -> String {
    format!("/{REPOSITORY}/releases/latest")
}

pub fn release_from_location(location: &str) -> Option<Version> {
    let prefix = format!("https://{RELEASES_HOST}/{REPOSITORY}/releases/tag/v");
    let version = location.strip_prefix(&prefix)?;
    Version::parse(version)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedUrl {
    pub host: String,
    pub path: String,
}

impl TrustedUrl {
    pub fn on_releases_host(path: String) -> Self {
        Self {
            host: RELEASES_HOST.to_owned(),
            path,
        }
    }
}

pub fn parse_trusted_url(url: &str) -> Option<TrustedUrl> {
    let rest = url.strip_prefix("https://")?;
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    if !TRUSTED_HOSTS.contains(&host) {
        return None;
    }
    if path
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    Some(TrustedUrl {
        host: host.to_owned(),
        path: path.to_owned(),
    })
}

pub fn expected_sha256(checksums: &str, file_name: &str) -> Option<[u8; 32]> {
    checksums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        (name == file_name).then(|| parse_sha256(hash)).flatten()
    })
}

fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(digest)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    pub last_check: u64,
    pub latest: Option<String>,
}

impl UpdateState {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::write(path, text)
    }

    pub fn is_due(&self, now: u64) -> bool {
        self.last_check == 0
            || self.last_check > now
            || now - self.last_check >= CHECK_INTERVAL_SECS
    }

    pub fn record_check(&mut self, now: u64, latest: Version) {
        self.last_check = now;
        self.latest = Some(latest.to_string());
    }

    pub fn newer_than_current(&self) -> Option<Version> {
        self.latest
            .as_deref()
            .and_then(Version::parse)
            .filter(|latest| *latest > Version::current())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    #[default]
    Unknown,
    Checking,
    UpToDate,
    Available(Version),
    Downloading(Version),
    CheckFailed,
    InstallFailed(Version),
}

impl UpdateStatus {
    pub fn from_available(available: Option<Version>) -> Self {
        available.map_or(Self::Unknown, Self::Available)
    }

    pub fn offered(self) -> Option<Version> {
        match self {
            Self::Available(version) | Self::InstallFailed(version) => Some(version),
            _ => None,
        }
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Self::Checking | Self::Downloading(_))
    }

    pub fn detail(self) -> String {
        match self {
            Self::Unknown => "Looks for a newer release on GitHub".into(),
            Self::Checking => "Checking GitHub...".into(),
            Self::UpToDate => "You have the latest version".into(),
            Self::Available(version) => format!("Version {version} is available"),
            Self::Downloading(version) => format!("Downloading {version}, then restarting"),
            Self::CheckFailed => "Could not check. Try again".into(),
            Self::InstallFailed(version) => format!("Could not install {version}. Try again"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_versions() {
        assert_eq!(
            Version::parse("v0.10.2"),
            Some(Version {
                major: 0,
                minor: 10,
                patch: 2
            })
        );
        assert!(Version::parse("0.10.0").unwrap() > Version::parse("0.9.9").unwrap());
        assert!(Version::parse("1.0.0").unwrap() > Version::parse("0.99.0").unwrap());
        for bad in [
            "",
            "v",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.-2.3",
            "1.2.3-beta",
            " 1.2.3",
            "1..3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn current_version_matches_the_package() {
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn builds_release_names_matching_the_release_workflow() {
        let version = Version::parse("0.4.0").unwrap();
        assert_eq!(
            version.installer_name(),
            "typing-suggestions-v0.4.0-setup.exe"
        );
        assert_eq!(
            version.asset_path(CHECKSUMS_FILE),
            "/mursel05/typing-suggestions/releases/download/v0.4.0/SHA256SUMS.txt"
        );
        assert_eq!(language_asset_name("az", "words.txt"), "lang-az-words.txt");
        assert_eq!(
            latest_release_path(),
            "/mursel05/typing-suggestions/releases/latest"
        );
    }

    #[test]
    fn reads_the_version_from_the_latest_release_redirect() {
        assert_eq!(
            release_from_location(
                "https://github.com/mursel05/typing-suggestions/releases/tag/v0.4.1"
            ),
            Version::parse("0.4.1")
        );
        for bad in [
            "https://github.com/someone/else/releases/tag/v9.0.0",
            "http://github.com/mursel05/typing-suggestions/releases/tag/v9.0.0",
            "https://github.com/mursel05/typing-suggestions/releases/tag/nightly",
            "https://github.com/mursel05/typing-suggestions/releases",
        ] {
            assert_eq!(release_from_location(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_https_github_hosts_are_trusted() {
        assert_eq!(
            parse_trusted_url("https://release-assets.githubusercontent.com/a/b?sig=1&x=2"),
            Some(TrustedUrl {
                host: "release-assets.githubusercontent.com".into(),
                path: "/a/b?sig=1&x=2".into()
            })
        );
        for bad in [
            "http://github.com/x",
            "https://github.com",
            "https://github.com.evil.example/x",
            "https://evil.example/github.com/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://github.com/x y",
            "https://GITHUB.COM/x",
        ] {
            assert_eq!(parse_trusted_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn finds_the_checksum_for_one_file() {
        let sums = "\
0000000000000000000000000000000000000000000000000000000000000000  typing-suggestions-v0.4.0-windows-x64.zip
ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789 *typing-suggestions-v0.4.0-setup.exe
";
        let digest = expected_sha256(sums, "typing-suggestions-v0.4.0-setup.exe").unwrap();
        assert_eq!(digest[0], 0xab);
        assert_eq!(digest[31], 0x89);
        assert_eq!(expected_sha256(sums, "setup.exe"), None);
        assert_eq!(expected_sha256("zz  setup.exe", "setup.exe"), None);
    }

    #[test]
    fn checks_once_a_day_and_survives_clock_changes() {
        let mut state = UpdateState::default();
        assert!(state.is_due(1_000));
        state.record_check(1_000, Version::current());
        assert!(!state.is_due(1_000 + CHECK_INTERVAL_SECS - 1));
        assert!(state.is_due(1_000 + CHECK_INTERVAL_SECS));
        assert!(state.is_due(10));
        assert_eq!(state.newer_than_current(), None);
        let current = Version::current();
        state.latest = Some(format!(
            "{}.{}.{}",
            current.major,
            current.minor,
            current.patch + 1
        ));
        assert!(state.newer_than_current().is_some());
    }

    #[test]
    fn update_status_offers_only_versions_that_can_be_installed() {
        let version = Version::parse("9.0.0").unwrap();
        assert_eq!(UpdateStatus::from_available(None), UpdateStatus::Unknown);
        assert_eq!(
            UpdateStatus::from_available(Some(version)).offered(),
            Some(version)
        );
        assert_eq!(
            UpdateStatus::InstallFailed(version).offered(),
            Some(version)
        );
        assert_eq!(UpdateStatus::Downloading(version).offered(), None);
        assert!(UpdateStatus::Downloading(version).is_busy());
        assert!(UpdateStatus::Checking.is_busy());
        assert!(!UpdateStatus::UpToDate.is_busy());
        assert_eq!(
            UpdateStatus::Available(version).detail(),
            "Version 9.0.0 is available"
        );
    }

    #[test]
    fn state_roundtrips_and_tolerates_garbage() {
        let folder = std::env::temp_dir().join(format!("engine-update-{}", std::process::id()));
        let path = folder.join("update.toml");
        let mut state = UpdateState::default();
        state.record_check(42, Version::parse("1.2.3").unwrap());
        state.save(&path).unwrap();
        assert_eq!(UpdateState::load(&path), state);
        fs::write(&path, "last_check = \"no").unwrap();
        assert_eq!(UpdateState::load(&path), UpdateState::default());
        fs::remove_dir_all(&folder).unwrap();
    }
}
