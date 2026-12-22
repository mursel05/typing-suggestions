use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail, ensure};
use engine::Language;
use engine::packs::{self, PACK_FILES};
use engine::update::{
    self, CHECKSUMS_FILE, MAX_CHECKSUMS_BYTES, MAX_INSTALLER_BYTES, MAX_LANGUAGE_FILE_BYTES,
    TrustedUrl, Version,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_DISABLE_COOKIES, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts,
};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

const USER_AGENT: &str = concat!("typing-suggestions/", env!("CARGO_PKG_VERSION"));
const UNINSTALL_KEY: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{5ADB47AF-0576-4E55-84C7-F7253470169A}_is1"
);
const INSTALLER_ARGUMENTS: PCWSTR = w!("/SILENT /SUPPRESSMSGBOXES /NORESTART");
const MAX_REDIRECTS: usize = 4;
const CONNECT_TIMEOUT_MS: i32 = 15_000;
const TRANSFER_TIMEOUT_MS: i32 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Check { manual: bool },
    Install { version: Version },
    Language { language: Language },
}

#[derive(Debug)]
pub enum Outcome {
    Checked {
        latest: Version,
        manual: bool,
    },
    Downloaded {
        version: Version,
        installer: PathBuf,
    },
    LanguageReady {
        language: Language,
    },
    Failed {
        job: Job,
        error: String,
    },
}

#[derive(Debug, Clone)]
pub struct Folders {
    pub downloads: PathBuf,
    pub languages: PathBuf,
}

static BUSY: AtomicBool = AtomicBool::new(false);
static OUTCOME: Mutex<Option<Outcome>> = Mutex::new(None);

pub fn spawn(notify: HWND, message: u32, job: Job, folders: Folders) -> bool {
    if BUSY.swap(true, Ordering::AcqRel) {
        return false;
    }
    let notify = notify.0 as isize;
    let started = std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            let outcome = run(job, &folders).unwrap_or_else(|error| Outcome::Failed {
                job,
                error: format!("{error:#}"),
            });
            *OUTCOME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(outcome);
            BUSY.store(false, Ordering::Release);
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(notify as *mut c_void)),
                    message,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        });
    if started.is_err() {
        BUSY.store(false, Ordering::Release);
    }
    started.is_ok()
}

pub fn take_outcome() -> Option<Outcome> {
    OUTCOME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

pub fn run(job: Job, folders: &Folders) -> anyhow::Result<Outcome> {
    Ok(match job {
        Job::Check { manual } => Outcome::Checked {
            latest: latest_release()?,
            manual,
        },
        Job::Install { version } => Outcome::Downloaded {
            version,
            installer: download(version, &folders.downloads)?,
        },
        Job::Language { language } => {
            download_language(language, Version::current(), &folders.languages)?;
            Outcome::LanguageReady { language }
        }
    })
}

pub fn latest_release() -> anyhow::Result<Version> {
    let client = HttpClient::open()?;
    let response = client.get(&TrustedUrl::on_releases_host(update::latest_release_path()))?;
    match response.status {
        301 | 302 | 303 | 307 | 308 => {
            let location = response
                .location()
                .context("GitHub sent a redirect without a location")?;
            update::release_from_location(&location)
                .with_context(|| format!("unexpected latest release address {location}"))
        }
        404 => bail!("no release has been published yet"),
        status => bail!("GitHub answered HTTP {status}"),
    }
}

pub fn download(version: Version, folder: &Path) -> anyhow::Result<PathBuf> {
    let client = HttpClient::open()?;
    let checksums = client.fetch(version.asset_path(CHECKSUMS_FILE), MAX_CHECKSUMS_BYTES)?;
    let checksums = String::from_utf8(checksums).context("the checksum file is not text")?;
    let name = version.installer_name();
    let expected = update::expected_sha256(&checksums, &name)
        .with_context(|| format!("{CHECKSUMS_FILE} has no checksum for {name}"))?;
    let installer = client.fetch(version.asset_path(&name), MAX_INSTALLER_BYTES)?;
    ensure!(
        sha256(&installer)? == expected,
        "the downloaded installer does not match its published SHA-256 checksum"
    );
    clear_folder(folder);
    fs::create_dir_all(folder).with_context(|| format!("could not create {}", folder.display()))?;
    let path = folder.join(&name);
    let partial = path.with_extension("part");
    fs::write(&partial, &installer)
        .with_context(|| format!("could not write {}", partial.display()))?;
    fs::rename(&partial, &path).with_context(|| format!("could not write {}", path.display()))?;
    Ok(path)
}

pub fn download_language(
    language: Language,
    version: Version,
    folder: &Path,
) -> anyhow::Result<()> {
    let client = HttpClient::open()?;
    let checksums = client.fetch(version.asset_path(CHECKSUMS_FILE), MAX_CHECKSUMS_BYTES)?;
    let checksums = String::from_utf8(checksums).context("the checksum file is not text")?;
    let mut files = Vec::new();
    for file in PACK_FILES {
        let name = update::language_asset_name(language.code(), file.name);
        let Some(expected) = update::expected_sha256(&checksums, &name) else {
            ensure!(
                !file.required,
                "release {version} has no {} files",
                language.name()
            );
            continue;
        };
        let bytes = client.fetch(version.asset_path(&name), MAX_LANGUAGE_FILE_BYTES)?;
        ensure!(
            sha256(&bytes)? == expected,
            "the downloaded {name} does not match its published SHA-256 checksum"
        );
        files.push((file.name, bytes));
    }
    packs::install(folder, language, &version.to_string(), &files)?;
    Ok(())
}

pub fn launch_installer(installer: &Path) -> anyhow::Result<()> {
    let file = HSTRING::from(installer.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            INSTALLER_ARGUMENTS,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result.0 as isize > 32,
        "Windows could not start {} (code {})",
        installer.display(),
        result.0 as isize
    );
    Ok(())
}

pub fn installed_by_setup() -> bool {
    let Some(location) = install_location() else {
        return false;
    };
    let Some(running) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    else {
        return false;
    };
    let normalize = |path: &str| path.trim_end_matches(['\\', '/']).to_lowercase();
    normalize(&location) == normalize(&running.to_string_lossy())
}

fn install_location() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            UNINSTALL_KEY,
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let units = (size as usize / 2).min(buffer.len());
    Some(
        String::from_utf16_lossy(&buffer[..units])
            .trim_end_matches('\0')
            .to_owned(),
    )
}

fn clear_folder(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let stale = path
            .extension()
            .is_some_and(|extension| extension == "exe" || extension == "part");
        if stale && let Err(error) = fs::remove_file(&path) {
            log::debug!("could not remove {}: {error}", path.display());
        }
    }
}

pub fn sha256(data: &[u8]) -> anyhow::Result<[u8; 32]> {
    let mut digest = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) }
        .ok()
        .context("SHA-256 hashing failed")?;
    Ok(digest)
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void, what: &str) -> anyhow::Result<Self> {
        if raw.is_null() {
            return Err(windows::core::Error::from_thread()).context(format!("{what} failed"));
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

struct HttpClient(Handle);

struct Response {
    request: Handle,
    _connection: Handle,
    status: u32,
}

impl HttpClient {
    fn open() -> anyhow::Result<Self> {
        let agent = HSTRING::from(USER_AGENT);
        let open =
            |access| unsafe { WinHttpOpen(&agent, access, PCWSTR::null(), PCWSTR::null(), 0) };
        let mut raw = open(WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY);
        if raw.is_null() {
            raw = open(WINHTTP_ACCESS_TYPE_DEFAULT_PROXY);
        }
        let handle = Handle::new(raw, "opening an HTTPS session")?;
        let modern = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        if set_option(&handle, WINHTTP_OPTION_SECURE_PROTOCOLS, modern).is_err() {
            set_option(
                &handle,
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
            )?;
        }
        unsafe {
            WinHttpSetTimeouts(
                handle.0,
                CONNECT_TIMEOUT_MS,
                CONNECT_TIMEOUT_MS,
                TRANSFER_TIMEOUT_MS,
                TRANSFER_TIMEOUT_MS,
            )?
        };
        Ok(Self(handle))
    }

    fn get(&self, url: &TrustedUrl) -> anyhow::Result<Response> {
        let host = HSTRING::from(url.host.as_str());
        let connection = Handle::new(
            unsafe { WinHttpConnect(self.0.0, &host, INTERNET_DEFAULT_HTTPS_PORT, 0) },
            "connecting",
        )?;
        let path = HSTRING::from(url.path.as_str());
        let request = Handle::new(
            unsafe {
                WinHttpOpenRequest(
                    connection.0,
                    w!("GET"),
                    &path,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    std::ptr::null(),
                    WINHTTP_FLAG_SECURE,
                )
            },
            "opening a request",
        )?;
        set_option(
            &request,
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES,
        )?;
        unsafe {
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)
                .with_context(|| format!("could not reach {}", url.host))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .with_context(|| format!("no answer from {}", url.host))?;
        }
        let mut status = 0u32;
        let mut size = size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(std::ptr::from_mut(&mut status).cast()),
                &mut size,
                std::ptr::null_mut(),
            )?
        };
        Ok(Response {
            request,
            _connection: connection,
            status,
        })
    }

    fn fetch(&self, path: String, limit: usize) -> anyhow::Result<Vec<u8>> {
        let mut url = TrustedUrl::on_releases_host(path);
        for _ in 0..=MAX_REDIRECTS {
            let response = self.get(&url)?;
            match response.status {
                200 => return response.body(limit),
                301 | 302 | 303 | 307 | 308 => {
                    let location = response
                        .location()
                        .context("a redirect without a location")?;
                    url = update::parse_trusted_url(&location).with_context(|| {
                        format!("refused to follow a redirect to an untrusted address: {location}")
                    })?;
                }
                status => bail!("{} answered HTTP {status} for {}", url.host, url.path),
            }
        }
        bail!("too many redirects")
    }
}

impl Response {
    fn location(&self) -> Option<String> {
        let mut buffer = vec![0u16; 4096];
        let mut size = (buffer.len() * 2) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                std::ptr::null_mut(),
            )
        }
        .ok()?;
        let units = (size as usize / 2).min(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..units]))
    }

    fn body(&self, limit: usize) -> anyhow::Result<Vec<u8>> {
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            unsafe { WinHttpQueryDataAvailable(self.request.0, &mut available)? };
            if available == 0 {
                return Ok(body);
            }
            let start = body.len();
            ensure!(
                start + available as usize <= limit,
                "the download is larger than the {limit} byte limit"
            );
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            unsafe {
                WinHttpReadData(
                    self.request.0,
                    body[start..].as_mut_ptr().cast(),
                    available,
                    &mut read,
                )?
            };
            body.truncate(start + read as usize);
            if read == 0 {
                return Ok(body);
            }
        }
    }
}

fn set_option(handle: &Handle, option: u32, value: u32) -> windows::core::Result<()> {
    let bytes = value.to_ne_bytes();
    unsafe { WinHttpSetOption(Some(handle.0.cast_const()), option, Some(&bytes)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_standard_test_vector() {
        let digest = sha256(b"abc").unwrap();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    #[ignore = "downloads from GitHub"]
    fn finds_the_latest_release_and_verifies_a_published_installer() {
        assert!(latest_release().unwrap() >= Version::parse("0.3.0").unwrap());
        let folder = std::env::temp_dir().join(format!("ts-update-{}", std::process::id()));
        let installer = download(Version::parse("0.3.0").unwrap(), &folder).unwrap();
        assert!(fs::metadata(&installer).unwrap().len() > 1_000_000);
        fs::remove_dir_all(&folder).unwrap();
    }
}
