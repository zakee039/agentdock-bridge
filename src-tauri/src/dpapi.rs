use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::fs;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

pub const AUTH_ENTROPY: &str = "agentdock.startup.v1";
pub const OAUTH_PASSWORD_ENTROPY: &str = "agentdock.oauth.password.v1";
pub const TUNNEL_TOKEN_ENTROPY: &str = "agentdock.cloudflare.tunnel.v1";

pub fn read_protected_text(path: &Path, entropy: &str) -> String {
    let encoded = match fs::read_to_string(path) {
        Ok(s) => s.trim().to_string(),
        Err(_) => return String::new(),
    };
    if encoded.is_empty() {
        return String::new();
    }
    let mut protected_bytes = match STANDARD.decode(&encoded) {
        Ok(b) => b,
        Err(_) => return String::new(),
    };
    let mut entropy_bytes = entropy.as_bytes().to_vec();

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: protected_bytes.len() as u32,
        pbData: protected_bytes.as_mut_ptr(),
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_bytes.len() as u32,
        pbData: entropy_bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    unsafe {
        let ok = CryptUnprotectData(
            &mut in_blob,
            ptr::null_mut(),
            &mut entropy_blob,
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pbData.is_null() {
            return String::new();
        }
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let text = String::from_utf8_lossy(slice).to_string();
        LocalFree(out_blob.pbData as _);
        text
    }
}
