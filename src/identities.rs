use zeroize::{Zeroize, Zeroizing};

#[derive(Clone)]
pub(crate) struct Identity {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) username: String,
    pub(crate) password_ref: String,
    pub(crate) password_local: bool,
}

pub(crate) enum PasswordUpdate<'a> {
    Keep,
    Entered(&'a str),
    ImportKeychain,
}

#[cfg(target_os = "macos")]
pub(crate) fn import_keychain_password(account: &str) -> Result<Zeroizing<String>, String> {
    use security_framework::passwords::{PasswordOptions, generic_password};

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
