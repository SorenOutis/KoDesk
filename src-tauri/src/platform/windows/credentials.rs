use std::ffi::c_void;

use windows::core::PWSTR;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

use crate::platform::traits::SecretStore;

pub struct WindowsCredentialStore;

fn target_name(key: &str) -> Vec<u16> {
    format!("KoDesk/{}", key)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

impl SecretStore for WindowsCredentialStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), String> {
        let mut target = target_name(key);
        let mut blob = value.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&cred, 0).map_err(|e| e.to_string()) }
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, String> {
        let target = target_name(key);
        let mut pcred: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            match CredReadW(
                windows::core::PCWSTR(target.as_ptr()),
                CRED_TYPE_GENERIC,
                0,
                &mut pcred,
            ) {
                Ok(()) => {
                    let cred = &*pcred;
                    let bytes = std::slice::from_raw_parts(
                        cred.CredentialBlob,
                        cred.CredentialBlobSize as usize,
                    );
                    let result = String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string());
                    CredFree(pcred as *const c_void);
                    result.map(Some)
                }
                Err(_) => Ok(None),
            }
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), String> {
        let target = target_name(key);
        unsafe {
            let _ = CredDeleteW(windows::core::PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, 0);
            Ok(())
        }
    }
}
