//! OS credential storage, keyed by the connection UUID. Never fall back to
//! SQLite or include credential data or platform error payloads in messages.
const SERVICE: &str = "dev.pgguard.desktop";
const UNAVAILABLE: &str = "Unable to access the operating system credential store.";

pub(crate) use platform::{get, remove, set};

#[cfg(windows)]
mod platform {
    use super::{SERVICE, UNAVAILABLE};
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_NOT_FOUND},
        Security::Credentials::{
            CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW,
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
        },
    };

    fn target(id: &str) -> Vec<u16> {
        format!("{SERVICE}/{id}\0").encode_utf16().collect()
    }

    pub(crate) fn get(id: &str) -> Result<Option<String>, String> {
        let target = target(id);
        let mut ptr = std::ptr::null_mut();
        // SAFETY: target is NUL-terminated and ptr is an out parameter. On
        // success CredReadW owns one allocation, valid until CredFree below.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                return if GetLastError() == ERROR_NOT_FOUND {
                    Ok(None)
                } else {
                    Err(UNAVAILABLE.into())
                };
            }
            let entry = &*ptr;
            let size = entry.CredentialBlobSize;
            let value = if entry.Persist != CRED_PERSIST_LOCAL_MACHINE {
                Err("Expected a machine-local credential.".into())
            } else if size == 0 {
                Ok(Some(String::new()))
            } else if entry.CredentialBlob.is_null() || size > CRED_MAX_CREDENTIAL_BLOB_SIZE {
                Err("Invalid stored credential.".into())
            } else {
                let bytes = std::slice::from_raw_parts(entry.CredentialBlob, size as usize);
                std::str::from_utf8(bytes)
                    .map(|s| Some(s.to_owned()))
                    .map_err(|_| "Invalid stored credential.".into())
            };
            CredFree(ptr.cast());
            value
        }
    }

    pub(crate) fn set(id: &str, password: &str) -> Result<(), String> {
        if password.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err("Password exceeds the Windows credential size limit.".into());
        }
        let mut target = target(id);
        let mut user: Vec<u16> = id.encode_utf16().chain([0]).collect();
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            UserName: user.as_mut_ptr(),
            // Generic credentials have an application-defined binary format.
            // Borrow UTF-8 directly so the write needs no extra secret copy.
            CredentialBlob: password.as_ptr().cast_mut(),
            CredentialBlobSize: password.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: CredWriteW takes an input-only structure. Both wide strings
        // and the byte slice remain valid throughout this synchronous call.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(UNAVAILABLE.into());
        }
        Ok(())
    }

    pub(crate) fn remove(id: &str) -> Result<(), String> {
        let target = target(id);
        // SAFETY: target is NUL-terminated and lives through the call.
        unsafe {
            if CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) == 0
                && GetLastError() != ERROR_NOT_FOUND
            {
                return Err(UNAVAILABLE.into());
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod platform {
    use super::{SERVICE, UNAVAILABLE};
    use keyring::{Entry, Error};

    fn entry(id: &str) -> Result<Entry, String> {
        Entry::new(SERVICE, id).map_err(|_| UNAVAILABLE.into())
    }

    pub(crate) fn get(id: &str) -> Result<Option<String>, String> {
        match entry(id)?.get_password() {
            Ok(password) => Ok(Some(password)),
            Err(Error::NoEntry) => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }

    pub(crate) fn set(id: &str, password: &str) -> Result<(), String> {
        entry(id)?
            .set_password(password)
            .map_err(|_| UNAVAILABLE.into())
    }

    pub(crate) fn remove(id: &str) -> Result<(), String> {
        match entry(id)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "creates and removes a unique disposable OS credential"]
    fn vault_round_trip() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = remove(&self.0);
            }
        }

        let id = uuid::Uuid::new_v4().to_string();
        assert!(get(&id).unwrap().is_none());
        let _cleanup = Cleanup(id.clone());
        let dummy = format!("测试-{}", uuid::Uuid::new_v4());
        set(&id, &dummy).unwrap();
        assert!(get(&id).unwrap().as_ref() == Some(&dummy));
        remove(&id).unwrap();
        assert!(get(&id).unwrap().is_none());
        remove(&id).unwrap();
    }
}
