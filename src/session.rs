//! Only persist the server-issued session, scoped to the OS user and endpoint.
use crate::client::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io;
pub use store::forget;
use store::{load, write};

pub fn save(client: &Client, user: &Value) -> io::Result<()> {
    let data = serde_json::to_vec(&json!({
        "id":user["id"], "name":user["name"], "token":client.token
    }))?;
    write(&client.addr, data)
}

#[cfg(target_os = "macos")]
mod store {
    use super::*;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    const SERVICE: &str = "4dm/session";
    fn account(addr: &str) -> String {
        format!("{:x}", Sha256::digest(addr.as_bytes()))
    }
    pub(super) fn write(addr: &str, data: Vec<u8>) -> io::Result<()> {
        set_generic_password(SERVICE, &account(addr), &data).map_err(io::Error::other)
    }
    pub(super) fn load(addr: &str) -> Option<Value> {
        serde_json::from_slice(&get_generic_password(SERVICE, &account(addr)).ok()?).ok()
    }
    pub fn forget(addr: &str) -> io::Result<()> {
        match delete_generic_password(SERVICE, &account(addr)) {
            Err(e) if e.code() == -25300 => Ok(()), // errSecItemNotFound
            result => result.map_err(io::Error::other),
        }
    }
}

#[cfg(windows)]
mod store {
    use super::*;
    use windows_sys::Win32::Security::Credentials::*;

    fn target(addr: &str) -> Vec<u16> {
        format!("4dm/session/{:x}", Sha256::digest(addr.as_bytes()))
            .encode_utf16()
            .chain([0])
            .collect()
    }

    pub(super) fn write(addr: &str, mut data: Vec<u8>) -> io::Result<()> {
        let mut name = target(addr);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlob: data.as_mut_ptr(),
            CredentialBlobSize: data
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidData)?,
            ..Default::default()
        };
        // Both buffers remain owned and live for the synchronous call.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn load(addr: &str) -> Option<Value> {
        let name = target(addr);
        let mut ptr = std::ptr::null_mut();
        // The returned blob belongs to the credential and is valid up to CredFree.
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
                return None;
            }
            let record = &*ptr;
            let user = if !record.CredentialBlob.is_null() && record.CredentialBlobSize > 0 {
                let data = std::slice::from_raw_parts(
                    record.CredentialBlob,
                    record.CredentialBlobSize as usize,
                );
                serde_json::from_slice(data).ok()
            } else {
                None
            };
            CredFree(ptr.cast());
            user
        }
    }

    pub fn forget(addr: &str) -> io::Result<()> {
        let name = target(addr);
        // name is NUL terminated and lives through the call.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(windows_sys::Win32::Foundation::ERROR_NOT_FOUND as i32)
            {
                return Err(error);
            }
        }
        Ok(())
    }
}
/// Called on the background executor after a successful hello. A network error
/// must never destroy a valid session or sign the user into a cached profile.
pub fn resume(client: &Client) -> Option<Value> {
    let user = load(&client.addr)?;
    let mut check = client.clone();
    check.token = user["token"].as_str()?.to_owned();
    if check.token.is_empty() || user["id"].as_i64()? <= 0 {
        return None;
    }
    match check.rpc(json!({"op":"friends"})) {
        Ok(reply) if reply["me"]["id"] == user["id"] => Some(user),
        Err(e) if e.contains("登录已过期") => {
            let _ = forget(&client.addr);
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_validates_the_session_and_discards_a_revoked_token() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Client {
            addr: listener.local_addr().unwrap().to_string(),
            ..Default::default()
        };
        assert!(load(&base.addr).is_none());
        let server = fourdm_server::Server::open(std::path::Path::new(":memory:")).unwrap();
        let worker = std::thread::spawn(move || {
            for socket in listener.incoming().take(4) {
                server.accept(socket.unwrap());
            }
        });
        let account = base
            .rpc(json!({"op":"register", "name":"SessionTest", "password":"test-password"}))
            .unwrap();
        let mut signed_in = base.clone();
        signed_in.token = account["token"].as_str().unwrap().to_owned();
        save(&signed_in, &account).unwrap();
        let restored = resume(&base);
        let logout = signed_in.rpc(json!({"op":"logout"}));
        let revoked = resume(&base);
        let retained = load(&base.addr);
        forget(&base.addr).unwrap();
        assert_eq!(restored.unwrap()["id"], account["id"]);
        logout.unwrap();
        assert!(revoked.is_none() && retained.is_none());
        worker.join().unwrap();
    }

    #[test]
    fn session_is_scoped_and_does_not_store_the_password() {
        let client = Client {
            addr: format!("tls://{}.invalid:47830", uuid::Uuid::new_v4()),
            token: "test-session".into(),
            ..Default::default()
        };
        let user = json!({"id":47,"name":"测试","password":"not-saved"});
        save(&client, &user).unwrap();
        let found = load(&client.addr);
        let other = load(client.addr.trim_start_matches("tls://"));
        forget(&client.addr).unwrap();
        assert!(load(&client.addr).is_none() && other.is_none());
        assert_eq!(
            found,
            Some(json!({"id":47,"name":"测试","token":"test-session"}))
        );
    }
}
