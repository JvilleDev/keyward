//! Read-only OpenSSH trust plus explicit, immutable local endpoint pins.
//! Host certificates/CA entries are deliberately unsupported and fail closed.
use std::{fs, io::ErrorKind, path::PathBuf};

use data_encoding::BASE64;
use hmac::{Hmac, Mac};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use russh::keys::{self, PublicKeyOrCertificate};
use sha1::Sha1;

#[derive(Clone)]
pub(crate) struct TrustStore {
    app_db_path: PathBuf,
    known_hosts_path: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Trust {
    Known,
    Unknown,
    Changed,
}

/// Where the key of an address is already recorded, without having the key at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pin {
    Keyward,
    KnownHosts,
    Missing,
}

/// Why a presented key was refused: the SHA-256 fingerprints on both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conflict {
    pub(crate) presented: String,
    /// The pin saved by Keyward, when it is one that disagrees.
    pub(crate) keyward: Option<String>,
    /// The disagreeing line of `known_hosts` and its fingerprint.
    pub(crate) known_hosts: Option<(usize, String)>,
}

fn fingerprint(key: &keys::PublicKey) -> String {
    key.fingerprint(keys::HashAlg::Sha256).to_string()
}

impl TrustStore {
    pub(crate) fn new(app_db_path: PathBuf) -> Self {
        Self {
            app_db_path,
            known_hosts_path: dirs::home_dir().map(|p| p.join(".ssh/known_hosts")),
        }
    }

    pub(crate) fn check(
        &self,
        host: &str,
        port: u16,
        key: &PublicKeyOrCertificate,
    ) -> Result<Trust, String> {
        let endpoint = endpoint(host, port)?;
        let encoded = public_key(key)?;
        let openssh = self.check_openssh(&endpoint, key)?;
        let db = self.open()?;
        let local = local_key(&db, &endpoint)?;
        Ok(combine(openssh, local.as_deref(), &encoded))
    }

    pub(crate) fn remember(
        &self,
        host: &str,
        port: u16,
        key: &PublicKeyOrCertificate,
    ) -> Result<(), String> {
        let endpoint = endpoint(host, port)?;
        let encoded = public_key(key)?;
        let openssh = self.check_openssh(&endpoint, key)?;
        let mut db = self.open()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let local = local_key(&tx, &endpoint)?;
        if combine(openssh, local.as_deref(), &encoded) == Trust::Changed {
            return Err(
                "La clave del servidor no coincide con la guardada; no se cambió nada.".into(),
            );
        }
        tx.execute(
            "INSERT OR IGNORE INTO ssh_host_trust(endpoint, public_key) VALUES (?1, ?2)",
            params![endpoint, encoded],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)
    }

    /// Whether an address already has a recorded key.
    pub(crate) fn status(&self, host: &str, port: u16) -> Result<Pin, String> {
        let endpoint = endpoint(host, port)?;
        let db = self.open()?;
        if local_key(&db, &endpoint)?.is_some() {
            return Ok(Pin::Keyward);
        }
        let known = self.read_known_hosts()?;
        for line in known.lines() {
            let mut fields = line.split_whitespace();
            if let Some(first) = fields.next()
                && !first.starts_with(['#', '@'])
                && matches_hosts(&endpoint, first)?
            {
                return Ok(Pin::KnownHosts);
            }
        }
        Ok(Pin::Missing)
    }

    /// Both sides of a refused key, to show what changed.
    pub(crate) fn conflict(
        &self,
        host: &str,
        port: u16,
        key: &PublicKeyOrCertificate,
    ) -> Result<Conflict, String> {
        let endpoint = endpoint(host, port)?;
        let encoded = public_key(key)?;
        let presented = key.public_key();
        let db = self.open()?;
        let keyward = local_key(&db, &endpoint)?
            .filter(|saved| *saved != encoded)
            .and_then(|saved| keys::PublicKey::from_openssh(&saved).ok())
            .map(|saved| fingerprint(&saved));
        let text = self.read_known_hosts()?;
        // A line of the same algorithm explains the refusal best.
        let mut other = None;
        let mut same = None;
        for (index, line) in text.lines().enumerate() {
            let mut fields = line.split_whitespace();
            let Some(first) = fields.next() else { continue };
            if first.starts_with(['#', '@']) || !matches_hosts(&endpoint, first)? {
                continue;
            }
            let Some(recorded) = fields
                .nth(1)
                .and_then(|encoded| keys::parse_public_key_base64(encoded).ok())
            else {
                continue;
            };
            if recorded.key_data() == presented.key_data() {
                continue;
            }
            let found = (index + 1, fingerprint(&recorded));
            if recorded.algorithm() == presented.algorithm() {
                same.get_or_insert(found);
            } else {
                other.get_or_insert(found);
            }
        }
        let known_hosts = match self.check_openssh(&endpoint, key)? {
            Trust::Changed => same.or(other),
            _ => None,
        };
        Ok(Conflict {
            presented: fingerprint(&presented),
            keyward,
            known_hosts,
        })
    }

    /// Removes the pin Keyward saved. `known_hosts` is never written.
    pub(crate) fn forget(&self, host: &str, port: u16) -> Result<(), String> {
        let endpoint = endpoint(host, port)?;
        self.open()?
            .execute("DELETE FROM ssh_host_trust WHERE endpoint = ?1", [endpoint])
            .map_err(db_error)?;
        Ok(())
    }

    fn open(&self) -> Result<Connection, String> {
        let db = Connection::open(&self.app_db_path).map_err(db_error)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS ssh_host_trust (
                endpoint TEXT PRIMARY KEY NOT NULL,
                public_key TEXT NOT NULL
            );",
        )
        .map_err(db_error)?;
        Ok(db)
    }

    /// The contents of `known_hosts`; a missing file is an empty one.
    fn read_known_hosts(&self) -> Result<String, String> {
        let path = self
            .known_hosts_path
            .as_ref()
            .ok_or("No se encontró tu carpeta personal para leer known_hosts.")?;
        match fs::read_to_string(path) {
            Ok(text) => Ok(text),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(format!("No se pudo leer ~/.ssh/known_hosts: {error}")),
        }
    }

    fn check_openssh(&self, endpoint: &str, key: &PublicKeyOrCertificate) -> Result<Trust, String> {
        check_known_hosts(&self.read_known_hosts()?, endpoint, key)
    }
}

fn db_error(error: rusqlite::Error) -> String {
    format!("No se pudo abrir el registro local de huellas: {error}")
}

fn local_key(db: &Connection, endpoint: &str) -> Result<Option<String>, String> {
    db.query_row(
        "SELECT public_key FROM ssh_host_trust WHERE endpoint = ?1",
        [endpoint],
        |row| row.get(0),
    )
    .optional()
    .map_err(db_error)
}

fn combine(openssh: Trust, local: Option<&str>, encoded: &str) -> Trust {
    if openssh == Trust::Changed || local.is_some_and(|known| known != encoded) {
        Trust::Changed
    } else if openssh == Trust::Known || local.is_some() {
        Trust::Known
    } else {
        Trust::Unknown
    }
}

fn endpoint(host: &str, port: u16) -> Result<String, String> {
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || ",|*!?[]".contains(c))
        || port == 0
    {
        return Err("La dirección o el puerto no son válidos para verificar la huella.".into());
    }
    let host = host.to_ascii_lowercase();
    Ok(if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    })
}

fn public_key(key: &PublicKeyOrCertificate) -> Result<String, String> {
    if key.certificate().is_some() {
        return Err(
            "El servidor usa un certificado de host y Keyward aún no los admite. Se bloqueó la conexión."
                .into(),
        );
    }
    let mut public = key.public_key();
    public.set_comment("");
    public
        .to_openssh()
        .map_err(|error| format!("No se pudo leer la clave del servidor: {error}"))
}

fn check_known_hosts(
    text: &str,
    endpoint: &str,
    key: &PublicKeyOrCertificate,
) -> Result<Trust, String> {
    public_key(key)?;
    let presented = key.public_key();
    let mut matched = false;
    let mut known_endpoint = false;
    let mut conflict = false;
    for (index, line) in text.lines().enumerate() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else { continue };
        if first.starts_with('#') {
            continue;
        }
        let (marker, hosts) = if first.starts_with('@') {
            (
                Some(first),
                fields.next().ok_or_else(|| {
                    format!("La línea {} de ~/.ssh/known_hosts no es válida.", index + 1)
                })?,
            )
        } else {
            (None, first)
        };
        if !matches_hosts(endpoint, hosts)? {
            continue;
        }
        if let Some(marker) = marker {
            return Err(format!(
                "La línea {} de known_hosts marca este servidor con {marker}; se bloqueó la conexión.",
                index + 1
            ));
        }
        let invalid = || {
            format!(
                "La entrada de known_hosts para este servidor no es válida (línea {}).",
                index + 1
            )
        };
        let algorithm = fields.next().ok_or_else(invalid)?;
        let encoded = fields.next().ok_or_else(invalid)?;
        let recorded = russh::keys::parse_public_key_base64(encoded).map_err(|_| invalid())?;
        if recorded.algorithm().as_str() != algorithm {
            return Err(invalid());
        }
        known_endpoint = true;
        // Other algorithms may coexist, but a conflict for this algorithm must
        // never be hidden by a matching entry elsewhere in the file.
        if recorded.algorithm() == presented.algorithm() {
            if recorded.key_data() == presented.key_data() {
                matched = true;
            } else {
                conflict = true;
            }
        }
    }
    Ok(if conflict || (known_endpoint && !matched) {
        Trust::Changed
    } else if matched {
        Trust::Known
    } else {
        Trust::Unknown
    })
}

fn matches_hosts(host: &str, patterns: &str) -> Result<bool, String> {
    let mut positive = false;
    let mut negative = false;
    for pattern in patterns.split(',') {
        let (negated, pattern) = pattern
            .strip_prefix('!')
            .map_or((false, pattern), |p| (true, p));
        if pattern.is_empty() {
            return Err("known_hosts tiene un patrón vacío; se bloqueó la conexión.".into());
        }
        let matched = if pattern.starts_with('|') {
            let parts: Vec<_> = pattern.split('|').collect();
            const HASHED: &str = "known_hosts tiene una entrada cifrada que Keyward no puede leer; se bloqueó la conexión.";
            if parts.len() != 4 || parts[1] != "1" {
                return Err(HASHED.into());
            }
            let salt = BASE64.decode(parts[2].as_bytes()).map_err(|_| HASHED)?;
            let hash = BASE64.decode(parts[3].as_bytes()).map_err(|_| HASHED)?;
            if salt.len() != 20 || hash.len() != 20 {
                return Err(HASHED.into());
            }
            let mut mac = Hmac::<Sha1>::new_from_slice(&salt).map_err(|_| HASHED)?;
            mac.update(host.as_bytes());
            mac.verify_slice(&hash).is_ok()
        } else {
            // OpenSSH hostname patterns use only * and ? as metacharacters.
            wildcard(pattern.to_ascii_lowercase().as_bytes(), host.as_bytes())
        };
        if matched {
            if negated {
                negative = true;
            } else {
                positive = true;
            }
        }
    }
    Ok(positive && !negative)
}

fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t, mut star, mut retry) = (0, 0, None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            retry = t;
        } else if let Some(s) = star {
            retry += 1;
            t = retry;
            p = s + 1;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const KEY: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const OTHER: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X";
    fn key(encoded: &str) -> PublicKeyOrCertificate {
        russh::keys::parse_public_key_base64(encoded)
            .unwrap()
            .into()
    }
    fn entry(host: &str, key: &str) -> String {
        format!("{host}\tssh-ed25519\t{key}\n")
    }
    fn store() -> (TrustStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "keyward-trust-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        (
            TrustStore {
                app_db_path: dir.join("app.sqlite"),
                known_hosts_path: Some(dir.join("known_hosts")),
            },
            dir,
        )
    }
    #[test]
    fn explicit_pins_survive_reopen_and_cannot_be_replaced() {
        let (store, dir) = store();
        assert_eq!(
            store.check("EXAMPLE.com", 22, &key(KEY)).unwrap(),
            Trust::Unknown
        );
        store.remember("example.com", 22, &key(KEY)).unwrap();
        assert_eq!(
            store.clone().check("example.com", 22, &key(KEY)).unwrap(),
            Trust::Known
        );
        assert_eq!(
            store.check("example.com", 2222, &key(KEY)).unwrap(),
            Trust::Unknown
        );
        assert!(store.remember("example.com", 22, &key(OTHER)).is_err());
        assert_eq!(
            store.check("example.com", 22, &key(KEY)).unwrap(),
            Trust::Known
        );
        assert!(!dir.join("known_hosts").exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn conflicts_across_sources_and_duplicate_entries_block() {
        let (store, dir) = store();
        store.remember("example.com", 22, &key(KEY)).unwrap();
        let text = entry("example.com", OTHER);
        fs::write(dir.join("known_hosts"), &text).unwrap();
        assert_eq!(
            store.check("example.com", 22, &key(KEY)).unwrap(),
            Trust::Changed
        );
        assert_eq!(
            store.check("example.com", 22, &key(OTHER)).unwrap(),
            Trust::Changed
        );
        assert!(store.remember("example.com", 22, &key(KEY)).is_err());
        assert_eq!(fs::read_to_string(dir.join("known_hosts")).unwrap(), text);
        assert_eq!(
            check_known_hosts(
                &(entry("example.com", KEY) + &text),
                "example.com",
                &key(KEY)
            )
            .unwrap(),
            Trust::Changed
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn forgetting_removes_only_the_local_pin() {
        let (store, dir) = store();
        assert_eq!(store.status("example.com", 22).unwrap(), Pin::Missing);
        store.remember("example.com", 22, &key(KEY)).unwrap();
        assert_eq!(store.status("example.com", 22).unwrap(), Pin::Keyward);
        let conflict = store.conflict("example.com", 22, &key(OTHER)).unwrap();
        assert!(
            conflict
                .keyward
                .is_some_and(|saved| saved != conflict.presented)
        );
        assert_eq!(conflict.known_hosts, None);

        let text = entry("example.com", KEY);
        fs::write(dir.join("known_hosts"), &text).unwrap();
        let conflict = store.conflict("example.com", 22, &key(OTHER)).unwrap();
        assert_eq!(conflict.known_hosts.map(|(line, _)| line), Some(1));
        store.forget("example.com", 22).unwrap();
        assert_eq!(store.status("example.com", 22).unwrap(), Pin::KnownHosts);
        assert_eq!(
            store.check("example.com", 22, &key(OTHER)).unwrap(),
            Trust::Changed
        );
        assert_eq!(fs::read_to_string(dir.join("known_hosts")).unwrap(), text);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn patterns_negation_and_port_scope() {
        let text = entry("*.example.com,!private.example.com", KEY);
        assert_eq!(
            check_known_hosts(&text, "public.example.com", &key(KEY)).unwrap(),
            Trust::Known
        );
        assert_eq!(
            check_known_hosts(&text, "private.example.com", &key(KEY)).unwrap(),
            Trust::Unknown
        );
        assert_eq!(
            check_known_hosts(
                &entry("[example.com]:2222", KEY),
                "[example.com]:2222",
                &key(KEY)
            )
            .unwrap(),
            Trust::Known
        );
        assert_eq!(endpoint("[::1]", 2222).unwrap(), "[::1]:2222");
    }
    #[test]
    fn hashed_hosts_and_markers_fail_closed() {
        let hashed = "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak=";
        assert_eq!(
            check_known_hosts(&entry(hashed, KEY), "example.com", &key(KEY)).unwrap(),
            Trust::Known
        );
        assert_eq!(
            check_known_hosts(&entry(hashed, KEY), "elsewhere.com", &key(KEY)).unwrap(),
            Trust::Unknown
        );
        for marker in ["@revoked", "@cert-authority", "@future-marker"] {
            assert!(
                check_known_hosts(
                    &format!("{marker} {}", entry("*.com", KEY)),
                    "example.com",
                    &key(KEY)
                )
                .is_err()
            );
        }
        assert!(check_known_hosts(&entry("|2|bad|hash", KEY), "example.com", &key(KEY)).is_err());
    }
    #[test]
    fn concurrent_approvals_cannot_replace_each_other() {
        let (store, dir) = store();
        // Initialize the schema before testing simultaneous write transactions.
        assert_eq!(
            store.check("example.com", 22, &key(KEY)).unwrap(),
            Trust::Unknown
        );
        let other_store = store.clone();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let other_barrier = barrier.clone();
        let writer = std::thread::spawn(move || {
            other_barrier.wait();
            other_store.remember("example.com", 22, &key(OTHER))
        });
        barrier.wait();
        let first = store.remember("example.com", 22, &key(KEY));
        let second = writer.join().unwrap();
        assert_ne!(first.is_ok(), second.is_ok());
        assert_eq!(
            store.check("example.com", 22, &key(KEY)).unwrap(),
            if first.is_ok() {
                Trust::Known
            } else {
                Trust::Changed
            }
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn damaged_local_database_blocks_check_and_remember() {
        let (store, dir) = store();
        fs::write(&store.app_db_path, "not a SQLite database").unwrap();
        assert!(store.check("example.com", 22, &key(KEY)).is_err());
        assert!(store.remember("example.com", 22, &key(KEY)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn unreadable_sources_do_not_become_first_sightings() {
        let (store, dir) = store();
        fs::create_dir(dir.join("known_hosts")).unwrap();
        assert!(store.check("example.com", 22, &key(KEY)).is_err());
        assert!(store.remember("example.com", 22, &key(KEY)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
