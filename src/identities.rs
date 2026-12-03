use std::{fs, io::Read, path::Path};

use russh::keys;
use zeroize::Zeroizing;

/// A user and the one credential it logs in with. Hosts only connect through these.
#[derive(Clone)]
pub(crate) struct Identity {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) username: String,
    /// Where the vault keeps the password or the private key.
    pub(crate) secret_ref: String,
    /// `false` while an old password still lives only in the macOS Keychain.
    pub(crate) saved: bool,
    /// File name of the imported private key; `None` for a password.
    pub(crate) key: Option<String>,
}

pub(crate) enum SecretUpdate<'a> {
    Keep,
    Password(&'a str),
    /// A copy of a private key file, as read by `read_private_key`.
    Key {
        name: &'a str,
        content: &'a str,
    },
    ImportKeychain,
}

/// Far more than any private key takes; stops a wrong file from filling the vault.
const KEY_LIMIT: u64 = 64 * 1024;

/// The text of a private key file, once it is known to be one. An encrypted key
/// is kept encrypted: its passphrase is asked for on each connection.
pub(crate) fn read_private_key(path: &Path) -> Result<Zeroizing<String>, String> {
    let unreadable = |error| format!("No se pudo leer la clave privada: {error}");
    let invalid = || "Ese archivo no es una clave privada que Keyward pueda usar.".to_string();
    let mut content = Zeroizing::new(String::new());
    fs::File::open(path)
        .map_err(unreadable)?
        .take(KEY_LIMIT + 1)
        .read_to_string(&mut content)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                invalid()
            } else {
                unreadable(error)
            }
        })?;
    if content.len() as u64 > KEY_LIMIT {
        return Err(invalid());
    }
    match keys::decode_secret_key(&content, None) {
        Ok(_) | Err(keys::Error::KeyIsEncrypted) => Ok(content),
        Err(_) => Err(invalid()),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn import_keychain_password(account: &str) -> Result<Zeroizing<String>, String> {
    use security_framework::passwords::{PasswordOptions, generic_password};
    use zeroize::Zeroize;

    let password = generic_password(PasswordOptions::new_generic_password(
        "com.keyward.ssh.identity",
        account,
    ))
    .map_err(|error| {
        format!("No se pudo leer la contraseña de la identidad en el Llavero de macOS. {error}")
    })?;
    String::from_utf8(password)
        .map(Zeroizing::new)
        .map_err(|error| {
            error.into_bytes().zeroize();
            "La contraseña guardada en el Llavero no tiene un formato válido.".into()
        })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn import_keychain_password(_: &str) -> Result<Zeroizing<String>, String> {
    Err("Introduce la contraseña de la identidad para guardarla en la bóveda local.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_keys_are_accepted_for_import() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("key");
        fs::write(&path, "esto no es una clave").unwrap();
        assert!(read_private_key(&path).is_err());
        fs::write(&path, vec![b'a'; KEY_LIMIT as usize + 1]).unwrap();
        assert!(read_private_key(&path).is_err());
        assert!(read_private_key(&directory.path().join("missing")).is_err());

        let key =
            keys::PrivateKey::from(keys::ssh_key::private::Ed25519Keypair::from_seed(&[7; 32]));
        let text = key.to_openssh(keys::ssh_key::LineEnding::LF).unwrap();
        fs::write(&path, text.as_bytes()).unwrap();
        assert_eq!(read_private_key(&path).unwrap().as_str(), text.as_str());
    }
}
