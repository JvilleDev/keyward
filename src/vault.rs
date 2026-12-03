//! Secrets encrypted at rest. On Unix the vault is private by its permissions; on
//! Windows it inherits those of the user's own `AppData`.
use std::{
    fs::{self, DirBuilder, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use zeroize::Zeroizing;

const FORMAT: &[u8] = b"KWV1";
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

#[derive(Clone)]
pub(crate) struct Vault(PathBuf);

impl Vault {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self(data_dir.join("identity-vault"))
    }

    pub(crate) fn save(&self, account: &str, password: &str) -> Result<(), String> {
        let path = self.password_path(account)?;
        self.ensure_private_directory().map_err(vault_io)?;
        let key = self.key(true).map_err(vault_io)?;
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| crypto_error())?;
        let mut ciphertext = Zeroizing::new(password.as_bytes().to_vec());
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(account),
            &mut *ciphertext,
        )
        .map_err(|_| crypto_error())?;
        self.write_new_file(&path, &[FORMAT, &nonce, &ciphertext])
            .map_err(vault_io)
    }

    pub(crate) fn load(&self, account: &str) -> Result<Zeroizing<String>, String> {
        let path = self.password_path(account)?;
        self.check_private_directory().map_err(vault_io)?;
        let mut data = Zeroizing::new(Vec::new());
        open_private_file(&path)
            .and_then(|mut file| file.read_to_end(&mut data))
            .map_err(vault_io)?;
        let nonce_end = FORMAT.len() + NONCE_LEN;
        if !data.starts_with(FORMAT) || data.len() < nonce_end + AES_256_GCM.tag_len() {
            return Err("La credencial guardada tiene un formato inválido.".into());
        }
        let nonce = Nonce::try_assume_unique_for_key(&data[FORMAT.len()..nonce_end])
            .map_err(|_| crypto_error())?;
        let key = self.key(false).map_err(vault_io)?;
        let plaintext = key
            .open_in_place(nonce, Aad::from(account), &mut data[nonce_end..])
            .map_err(|_| crypto_error())?;
        let string = std::str::from_utf8(plaintext).map_err(|_| crypto_error())?;
        Ok(Zeroizing::new(string.to_owned()))
    }

    pub(crate) fn discard(&self, account: &str) {
        if let Ok(path) = self.password_path(account)
            && let Err(error) = fs::remove_file(path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("Keyward: no se pudo retirar una credencial anterior de la bóveda. {error}");
        }
    }

    fn password_path(&self, account: &str) -> Result<PathBuf, String> {
        if account.len() != 32 || !account.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("La referencia de la credencial es inválida.".into());
        }
        Ok(self.0.join(format!("{account}.enc")))
    }

    fn ensure_private_directory(&self) -> io::Result<()> {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&self.0) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.check_private_directory()
            }
            Err(error) => Err(error),
        }
    }

    fn check_private_directory(&self) -> io::Result<()> {
        let metadata = fs::symlink_metadata(&self.0)?;
        if !metadata.is_dir() || !private(&metadata) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "El directorio de la bóveda debe ser privado.",
            ));
        }
        Ok(())
    }

    fn key(&self, create: bool) -> io::Result<LessSafeKey> {
        let path = self.0.join("key");
        let mut bytes = Zeroizing::new([0; KEY_LEN]);
        let mut file = match open_private_file(&path) {
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                for entry in fs::read_dir(&self.0)? {
                    if entry?
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "enc")
                    {
                        // Another instance may have initialized the vault in the meantime.
                        return self.key(false);
                    }
                }
                SystemRandom::new()
                    .fill(&mut *bytes)
                    .map_err(|_| io::Error::other("No se pudo generar la clave local."))?;
                match self.write_new_file(&path, &[&*bytes]) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                open_private_file(&path)?
            }
            result => result?,
        };
        if file.metadata()?.len() != KEY_LEN as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "La clave local tiene un tamaño inválido.",
            ));
        }
        file.read_exact(&mut *bytes)?;
        UnboundKey::new(&AES_256_GCM, &*bytes)
            .map(LessSafeKey::new)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "La clave local no es válida."))
    }

    fn write_new_file(&self, path: &Path, contents: &[&[u8]]) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.0)?;
        for bytes in contents {
            file.write_all(bytes)?;
        }
        file.as_file().sync_all()?;
        file.persist_noclobber(path).map_err(|error| error.error)?;
        // Only Unix lets a directory be opened and flushed.
        #[cfg(unix)]
        File::open(&self.0)?.sync_all()?;
        Ok(())
    }
}

#[cfg(unix)]
fn private(metadata: &Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o077 == 0
}

#[cfg(not(unix))]
fn private(_: &Metadata) -> bool {
    true
}

fn open_private_file(path: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || !private(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "El archivo de la bóveda debe ser privado.",
        ));
    }
    File::open(path)
}

fn vault_io(error: io::Error) -> String {
    format!("No se pudo acceder a la bóveda local de Keyward. {error}")
}

fn crypto_error() -> String {
    "No se pudo cifrar o verificar la credencial de la bóveda local.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_ciphertext_in_private_files_and_rejects_swapped_records() {
        let directory = tempfile::tempdir().unwrap();
        let account = "0123456789abcdef0123456789abcdef";
        let other = "9876543210abcdef9876543210abcdef";
        let secret = "contraseña SSH de prueba";
        let vault = Vault::new(directory.path());
        vault.save(account, secret).unwrap();

        let reopened = Vault::new(directory.path());
        assert_eq!(reopened.load(account).unwrap().as_str(), secret);
        let key = vault.0.join("key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&vault.0), 0o700);
            assert_eq!(mode(&key), 0o600);
        }
        let ciphertext = fs::read(vault.password_path(account).unwrap()).unwrap();
        assert!(
            !ciphertext
                .windows(secret.len())
                .any(|part| part == secret.as_bytes())
        );
        fs::rename(
            vault.password_path(account).unwrap(),
            vault.password_path(other).unwrap(),
        )
        .unwrap();
        assert!(reopened.load(other).is_err());
        fs::remove_file(key).unwrap();
        assert!(reopened.save(account, secret).is_err());
    }
}
