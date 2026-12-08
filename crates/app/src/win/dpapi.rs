use std::io;

use engine::predictor::Sealer;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;

const MAGIC: &[u8] = b"TSDPAPI1";

#[derive(Debug, Clone, Copy)]
pub struct Dpapi {
    pub encrypt: bool,
}

pub fn is_sealed(stored: &[u8]) -> bool {
    stored.starts_with(MAGIC)
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    }
}

fn take_output(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe { LocalFree(Some(HLOCAL(output.pbData.cast()))) };
    bytes
}

impl Sealer for Dpapi {
    fn seal(&self, plain: Vec<u8>) -> io::Result<Vec<u8>> {
        if !self.encrypt {
            return Ok(plain);
        }
        let input = blob(&plain);
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &input,
                w!("typing-suggestions model"),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(io::Error::other)?;
        let mut sealed = MAGIC.to_vec();
        sealed.extend(take_output(output));
        Ok(sealed)
    }

    fn open(&self, stored: Vec<u8>) -> io::Result<Vec<u8>> {
        let Some(encrypted) = stored.strip_prefix(MAGIC) else {
            return Ok(stored);
        };
        let input = blob(encrypted);
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(io::Error::other)?;
        Ok(take_output(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_and_hides_the_plaintext() {
        let sealer = Dpapi { encrypt: true };
        let plain = b"private words typed here".to_vec();
        let sealed = sealer.seal(plain.clone()).unwrap();
        assert!(is_sealed(&sealed));
        assert!(!sealed.windows(7).any(|window| window == b"private"));
        assert_eq!(sealer.open(sealed).unwrap(), plain);
    }

    #[test]
    fn reads_legacy_plain_models_and_can_write_plain() {
        let plain = b"legacy model bytes".to_vec();
        assert_eq!(Dpapi { encrypt: true }.open(plain.clone()).unwrap(), plain);
        let unsealed = Dpapi { encrypt: false }.seal(plain.clone()).unwrap();
        assert_eq!(unsealed, plain);
    }

    #[test]
    fn rejects_tampered_data() {
        let sealer = Dpapi { encrypt: true };
        let mut sealed = sealer.seal(b"secret".to_vec()).unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 0xff;
        assert!(sealer.open(sealed).is_err());
    }
}
