//! Protect remembered administration keys with user-scoped Windows DPAPI.
//! Bind each encrypted blob to both the normalized address and pinned certificate.
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

pub(super) fn transform(
    bytes: &[u8],
    address: &str,
    pin: &str,
    encrypt: bool,
) -> std::io::Result<Vec<u8>> {
    let entropy = format!("Sonora/{address}/{pin}");
    let blob = |s: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: s.len() as u32,
        pbData: s.as_ptr().cast_mut(),
    };
    let input = blob(bytes);
    let context = blob(entropy.as_bytes());
    let mut out = CRYPT_INTEGER_BLOB::default();
    // Inputs stay alive across the synchronous call. Windows owns the returned
    // buffer until we copy its contents and release it with LocalFree.
    unsafe {
        let result = if encrypt {
            CryptProtectData(
                &input,
                null(),
                &context,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &context,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if result == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let value = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(value)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_is_bound_to_host_and_identity() {
        let secret = b"sample-key";
        let data = transform(secret, "host", "pin", true).unwrap();
        assert_ne!(data, secret);
        assert_eq!(transform(&data, "host", "pin", false).unwrap(), secret);
        assert!(transform(&data, "other", "pin", false).is_err());
        assert!(transform(&data, "host", "changed", false).is_err());
    }
}
