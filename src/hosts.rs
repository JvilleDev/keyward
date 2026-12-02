//! Local metadata only. Secrets must never be stored here.
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::path::{Path, PathBuf};

use crate::{
    identities::{self, Identity, PasswordUpdate},
    vault::Vault,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HostAuth {
    Agent,
    Identity(i64),
    Key(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub id: i64,
    pub name: String,
    pub hostname: String,
    pub username: Option<String>,
    pub port: u16,
    pub group: Option<String>,
    pub(crate) auth: Option<HostAuth>,
    /// Detected after a login; see `system::lookup`.
    pub(crate) os: Option<String>,
}

pub struct HostStore(Connection, Vault);

impl HostStore {
    pub fn open(path: &Path) -> Result<Self> {
        Self::initialize(
            Connection::open(path)?,
            Vault::new(path.parent().unwrap_or(Path::new("."))),
        )
    }

    fn initialize(mut connection: Connection, vault: Vault) -> Result<Self> {
        connection.pragma_update(None, "foreign_keys", true)?;
        let transaction = connection.transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS hosts (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL CHECK(length(trim(name)) > 0),
                hostname TEXT NOT NULL CHECK(length(trim(hostname)) > 0),
                username TEXT,
                port INTEGER NOT NULL DEFAULT 22 CHECK(port BETWEEN 1 AND 65535),
                group_name TEXT
            );
            CREATE TABLE IF NOT EXISTS identities (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL CHECK(length(trim(name)) > 0),
                username TEXT NOT NULL CHECK(length(trim(username)) > 0),
                password_ref TEXT NOT NULL UNIQUE,
                password_local INTEGER NOT NULL DEFAULT 0 CHECK(password_local IN (0, 1))
            );
            CREATE TABLE IF NOT EXISTS host_auth (
                host_id INTEGER PRIMARY KEY REFERENCES hosts(id) ON DELETE CASCADE,
                method TEXT NOT NULL,
                identity_id INTEGER REFERENCES identities(id) ON DELETE RESTRICT,
                key_path BLOB,
                CHECK (
                    (method = 'agent' AND identity_id IS NULL AND key_path IS NULL) OR
                    (method = 'identity' AND identity_id IS NOT NULL AND key_path IS NULL) OR
                    (method = 'key' AND identity_id IS NULL AND key_path IS NOT NULL)
                )
            );
            CREATE TABLE IF NOT EXISTS host_groups (
                name TEXT PRIMARY KEY NOT NULL CHECK(length(trim(name)) > 0)
            );",
        )?;
        let columns = {
            let mut statement = transaction.prepare("PRAGMA table_info(hosts)")?;
            let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
            columns.collect::<Result<Vec<_>>>()?
        };
        for column in ["group_name", "os"] {
            if !columns.iter().any(|name| name == column) {
                transaction.execute(&format!("ALTER TABLE hosts ADD COLUMN {column} TEXT"), [])?;
            }
        }
        // Hosts saved by earlier versions only carry the group name.
        transaction.execute(
            "INSERT OR IGNORE INTO host_groups (name)
             SELECT group_name FROM hosts WHERE length(trim(group_name)) > 0",
            [],
        )?;
        let has_local_column: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('identities') WHERE name = 'password_local')",
            [], |row| row.get(0),
        )?;
        if !has_local_column {
            transaction.execute(
                "ALTER TABLE identities ADD COLUMN password_local INTEGER NOT NULL DEFAULT 0 CHECK(password_local IN (0, 1))",
                [],
            )?;
        }
        transaction.commit()?;
        Ok(Self(connection, vault))
    }

    pub fn list(&self) -> Result<Vec<Host>> {
        let mut statement = self.0.prepare(
            "SELECT h.id, h.name, h.hostname, h.username, h.port, h.group_name,
                    a.method, a.identity_id, a.key_path, h.os
               FROM hosts h LEFT JOIN host_auth a ON h.id = a.host_id
              ORDER BY h.name COLLATE NOCASE, h.id",
        )?;
        let rows = statement.query_map([], |row| {
            let auth = match row.get::<_, Option<String>>(6)?.as_deref() {
                None => None,
                Some("agent") => Some(HostAuth::Agent),
                Some("identity") => Some(HostAuth::Identity(row.get(7)?)),
                Some("key") => {
                    let bytes = row.get::<_, Vec<u8>>(8)?;
                    #[cfg(unix)]
                    let path = {
                        use std::os::unix::ffi::OsStringExt;
                        PathBuf::from(std::ffi::OsString::from_vec(bytes))
                    };
                    #[cfg(not(unix))]
                    let path = PathBuf::from(String::from_utf8_lossy(&bytes).into_owned());
                    Some(HostAuth::Key(path))
                }
                Some(_) => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok(Host {
                id: row.get(0)?,
                name: row.get(1)?,
                hostname: row.get(2)?,
                username: row.get(3)?,
                port: row.get(4)?,
                group: row.get(5)?,
                auth,
                os: row.get(9)?,
            })
        })?;
        rows.collect()
    }

    pub(crate) fn save_host(&mut self, host: &mut Host) -> Result<()> {
        let transaction = self.0.transaction()?;
        if let Some(group) = &mut host.group {
            // Reuse the existing spelling so "prod" does not create a twin of "Prod".
            let existing = transaction
                .query_row(
                    "SELECT name FROM host_groups WHERE name = ?1 COLLATE NOCASE
                      ORDER BY name <> ?1 LIMIT 1",
                    [group.as_str()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            match existing {
                Some(name) => *group = name,
                None => {
                    transaction.execute("INSERT INTO host_groups (name) VALUES (?1)", [&*group])?;
                }
            }
        }
        let values = params![
            host.name,
            host.hostname,
            host.username,
            host.port,
            host.group
        ];
        let id = if host.id == 0 {
            transaction.execute(
                "INSERT INTO hosts (name, hostname, username, port, group_name) VALUES (?1, ?2, ?3, ?4, ?5)",
                values,
            )?;
            transaction.last_insert_rowid()
        } else {
            let changed = transaction.execute(
                // A different endpoint may run a different system.
                "UPDATE hosts SET name = ?1, hostname = ?2, username = ?3, port = ?4, group_name = ?5,
                    os = CASE WHEN hostname = ?2 AND port = ?4 THEN os END WHERE id = ?6",
                params![host.name, host.hostname, host.username, host.port, host.group, host.id],
            )?;
            if changed == 0 {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            host.id
        };

        if let Some(auth) = &host.auth {
            let (method, identity_id, key_path) = match auth {
                HostAuth::Agent => ("agent", None, None),
                HostAuth::Identity(id) => ("identity", Some(*id), None),
                HostAuth::Key(path) => ("key", None, Some(path.as_os_str().as_encoded_bytes())),
            };
            transaction.execute(
                "INSERT INTO host_auth (host_id, method, identity_id, key_path) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(host_id) DO UPDATE SET method = excluded.method,
                    identity_id = excluded.identity_id, key_path = excluded.key_path",
                params![id, method, identity_id, key_path],
            )?;
        } else {
            transaction.execute("DELETE FROM host_auth WHERE host_id = ?1", [id])?;
        }
        let os =
            transaction.query_row("SELECT os FROM hosts WHERE id = ?1", [id], |row| row.get(0))?;
        transaction.commit()?;
        host.id = id;
        host.os = os;
        Ok(())
    }

    /// Records the detected system unless the host moved to another endpoint meanwhile.
    pub(crate) fn set_os(&self, id: i64, hostname: &str, port: u16, os: &str) -> Result<bool> {
        let changed = self.0.execute(
            "UPDATE hosts SET os = ?4 WHERE id = ?1 AND hostname = ?2 AND port = ?3",
            params![id, hostname, port, os],
        )?;
        Ok(changed > 0)
    }

    pub(crate) fn list_groups(&self) -> Result<Vec<String>> {
        let mut statement = self
            .0
            .prepare("SELECT name FROM host_groups ORDER BY name COLLATE NOCASE, name")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect()
    }

    /// Creates a group, or renames `original` together with the hosts inside it.
    pub(crate) fn save_group(
        &mut self,
        original: Option<&str>,
        name: &str,
    ) -> std::result::Result<(), String> {
        let storage_error = |error| format!("No se pudo guardar el grupo. {error}");
        let transaction = self.0.transaction().map_err(storage_error)?;
        let taken: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM host_groups
                  WHERE name = ?1 COLLATE NOCASE AND name IS NOT ?2)",
                params![name, original],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if taken {
            return Err("Ya existe un grupo con ese nombre.".into());
        }
        if let Some(original) = original {
            let changed = transaction
                .execute(
                    "UPDATE host_groups SET name = ?2 WHERE name = ?1",
                    params![original, name],
                )
                .map_err(storage_error)?;
            if changed == 0 {
                return Err("El grupo ya no existe.".into());
            }
            transaction
                .execute(
                    "UPDATE hosts SET group_name = ?2 WHERE group_name = ?1",
                    params![original, name],
                )
                .map_err(storage_error)?;
        } else {
            transaction
                .execute("INSERT INTO host_groups (name) VALUES (?1)", [name])
                .map_err(storage_error)?;
        }
        transaction.commit().map_err(storage_error)
    }

    /// Removes the group. Its hosts stay in the inventory without a group.
    pub(crate) fn delete_group(&mut self, name: &str) -> Result<()> {
        let transaction = self.0.transaction()?;
        transaction.execute(
            "UPDATE hosts SET group_name = NULL WHERE group_name = ?1",
            [name],
        )?;
        transaction.execute("DELETE FROM host_groups WHERE name = ?1", [name])?;
        transaction.commit()
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        let changed = self.0.execute("DELETE FROM hosts WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub(crate) fn vault(&self) -> Vault {
        self.1.clone()
    }

    pub(crate) fn list_identities(&self) -> Result<Vec<Identity>> {
        let mut statement = self.0.prepare(
            "SELECT id, name, username, password_ref, password_local FROM identities ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Identity {
                id: row.get(0)?,
                name: row.get(1)?,
                username: row.get(2)?,
                password_ref: row.get(3)?,
                password_local: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    pub(crate) fn save_identity(
        &mut self,
        id: Option<i64>,
        name: String,
        username: String,
        password_update: PasswordUpdate<'_>,
    ) -> Result<Identity, String> {
        let storage_error =
            |error| format!("No se pudo guardar la identidad en la base local. {error}");
        let transaction = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let previous: Option<(String, bool)> = if let Some(id) = id {
            Some(
                transaction
                    .query_row(
                        "SELECT password_ref, password_local FROM identities WHERE id = ?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
                    .map_err(storage_error)?
                    .ok_or("La identidad ya no existe.")?,
            )
        } else {
            None
        };
        let imported = if matches!(password_update, PasswordUpdate::ImportKeychain) {
            let reference = previous
                .as_ref()
                .filter(|(_, local)| !local)
                .ok_or("La identidad ya no necesita importarse.")?;
            Some(identities::import_keychain_password(&reference.0)?)
        } else {
            None
        };
        let password = match password_update {
            PasswordUpdate::Entered(value) => Some(value),
            _ => imported.as_deref().map(String::as_str),
        };
        let password_local =
            password.is_some() || previous.as_ref().is_some_and(|(_, local)| *local);
        let password_ref: String = if password.is_some() {
            transaction
                .query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))
                .map_err(storage_error)?
        } else {
            previous
                .as_ref()
                .map(|(reference, _)| reference.clone())
                .ok_or("Escribe la contraseña SSH.")?
        };
        let id = if let Some(id) = id {
            transaction.execute(
                "UPDATE identities SET name = ?1, username = ?2, password_ref = ?3, password_local = ?4 WHERE id = ?5",
                params![name, username, password_ref, password_local, id],
            ).map_err(storage_error)?;
            id
        } else {
            transaction
                .execute(
                    "INSERT INTO identities (name, username, password_ref, password_local) VALUES (?1, ?2, ?3, ?4)",
                    params![name, username, password_ref, password_local],
                )
                .map_err(storage_error)?;
            transaction.last_insert_rowid()
        };

        // Publish a new encrypted record before changing the SQLite reference.
        // A failed update leaves the previous credential intact.
        if let Some(password) = password {
            self.1.save(&password_ref, password)?;
        }
        if let Err(error) = transaction.commit() {
            if password.is_some() {
                self.1.discard(&password_ref);
            }
            return Err(storage_error(error));
        }
        if password.is_some()
            && let Some((old_ref, true)) = previous
        {
            self.1.discard(&old_ref);
        }
        Ok(Identity {
            id,
            name,
            username,
            password_ref,
            password_local,
        })
    }

    /// Removes an identity that no host uses, together with its password in the vault.
    pub(crate) fn delete_identity(&mut self, id: i64) -> Result<(), String> {
        let storage_error = |error: rusqlite::Error| error.to_string();
        let transaction = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let used: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM host_auth WHERE identity_id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if used {
            return Err("Hay hosts que usan esta identidad.".into());
        }
        let (password_ref, password_local): (String, bool) = transaction
            .query_row(
                "DELETE FROM identities WHERE id = ?1 RETURNING password_ref, password_local",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(storage_error)?
            .ok_or("La identidad ya no existe.")?;
        transaction.commit().map_err(storage_error)?;
        // Only after the commit, so a failure never leaves an identity without its password.
        if password_local {
            self.1.discard(&password_ref);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        Host {
            id: 0,
            name: "Servidor".into(),
            hostname: "example.org".into(),
            username: Some("admin".into()),
            port: 2222,
            group: None,
            auth: Some(HostAuth::Agent),
            os: None,
        }
    }

    fn store() -> HostStore {
        HostStore::initialize(
            Connection::open_in_memory().unwrap(),
            Vault::new(Path::new(".")),
        )
        .unwrap()
    }

    #[test]
    fn groups_can_be_created_renamed_and_deleted_without_losing_hosts() {
        let mut store = store();
        store.save_group(None, "Vacío").unwrap();
        let mut host = Host {
            group: Some("Prod".into()),
            ..host()
        };
        store.save_host(&mut host).unwrap();
        let mut other = Host {
            id: 0,
            group: Some("prod".into()),
            ..host.clone()
        };
        store.save_host(&mut other).unwrap();
        assert_eq!(other.group.as_deref(), Some("Prod"));
        assert_eq!(store.list_groups().unwrap(), ["Prod", "Vacío"]);

        assert!(store.save_group(None, "PROD").is_err());
        assert!(store.save_group(Some("Vacío"), "prod").is_err());
        assert!(store.save_group(Some("Inexistente"), "Nuevo").is_err());
        store.save_group(Some("Prod"), "PROD").unwrap();
        store.save_group(Some("PROD"), "Producción").unwrap();
        assert!(
            store
                .list()
                .unwrap()
                .iter()
                .all(|host| host.group.as_deref() == Some("Producción"))
        );

        store.delete_group("Producción").unwrap();
        assert_eq!(store.list_groups().unwrap(), ["Vacío"]);
        let hosts = store.list().unwrap();
        assert_eq!(hosts.len(), 2);
        assert!(hosts.iter().all(|host| host.group.is_none()));
    }

    #[test]
    fn detected_system_survives_edits_until_the_endpoint_changes() {
        let mut store = store();
        let mut saved = host();
        store.save_host(&mut saved).unwrap();
        assert!(
            !store
                .set_os(saved.id, "otro.example", 2222, "debian")
                .unwrap()
        );
        assert!(
            store
                .set_os(saved.id, "example.org", 2222, "debian")
                .unwrap()
        );

        let mut renamed = Host {
            name: "Otro nombre".into(),
            ..saved.clone()
        };
        store.save_host(&mut renamed).unwrap();
        assert_eq!(renamed.os.as_deref(), Some("debian"));

        let mut moved = Host {
            port: 22,
            ..renamed
        };
        store.save_host(&mut moved).unwrap();
        assert_eq!(moved.os, None);
        assert_eq!(store.list().unwrap()[0].os, None);
    }

    #[test]
    fn persists_non_secret_metadata_and_rejects_invalid_hosts() {
        let mut store = HostStore::initialize(
            Connection::open_in_memory().unwrap(),
            Vault::new(Path::new(".")),
        )
        .unwrap();
        let mut host = host();
        store.save_host(&mut host).unwrap();
        assert_eq!(store.list().unwrap(), vec![host.clone()]);
        for invalid in [
            Host {
                name: " ".into(),
                ..host.clone()
            },
            Host {
                hostname: "".into(),
                ..host.clone()
            },
            Host {
                port: 0,
                ..host.clone()
            },
        ] {
            assert!(store.save_host(&mut Host { id: 0, ..invalid }).is_err());
        }
    }

    #[test]
    fn migrates_existing_schema_and_supports_group_crud() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE hosts (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL CHECK(length(trim(name)) > 0),
                hostname TEXT NOT NULL CHECK(length(trim(hostname)) > 0),
                username TEXT,
                port INTEGER NOT NULL DEFAULT 22 CHECK(port BETWEEN 1 AND 65535)
            );
            INSERT INTO hosts (name, hostname, username, port)
            VALUES ('Old host', 'old.example', NULL, 22);",
            )
            .unwrap();

        let mut store = HostStore::initialize(connection, Vault::new(Path::new("."))).unwrap();
        let old = &store.list().unwrap()[0];
        assert_eq!(old.group, None);
        assert_eq!(old.auth, None);
        assert_eq!(old.os, None);
        assert!(store.list_groups().unwrap().is_empty());

        let mut updated = Host {
            group: Some("prod".into()),
            ..host()
        };
        store.save_host(&mut updated).unwrap();
        updated.group = Some("staging".into());
        updated.auth = Some(HostAuth::Key("/test/ssh_key".into()));
        store.save_host(&mut updated).unwrap();
        let saved = store
            .list()
            .unwrap()
            .into_iter()
            .find(|host| host.id == updated.id)
            .unwrap();
        assert_eq!(saved, updated);
        store.delete(updated.id).unwrap();
        assert!(store.delete(updated.id).is_err());
    }

    #[test]
    fn deletes_only_identities_without_hosts_and_discards_their_password() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = HostStore::initialize(
            Connection::open_in_memory().unwrap(),
            Vault::new(directory.path()),
        )
        .unwrap();
        let identity = store
            .save_identity(
                None,
                "Debian".into(),
                "debian".into(),
                PasswordUpdate::Entered("example-password"),
            )
            .unwrap();
        let mut user = Host {
            auth: Some(HostAuth::Identity(identity.id)),
            ..host()
        };
        store.save_host(&mut user).unwrap();

        assert!(store.delete_identity(identity.id).is_err());
        assert!(store.vault().load(&identity.password_ref).is_ok());

        store.delete(user.id).unwrap();
        store.delete_identity(identity.id).unwrap();
        assert!(store.list_identities().unwrap().is_empty());
        assert!(store.vault().load(&identity.password_ref).is_err());
        assert!(store.delete_identity(identity.id).is_err());
    }

    #[test]
    fn hosts_share_an_identity_and_invalid_references_roll_back() {
        let mut store = HostStore::initialize(
            Connection::open_in_memory().unwrap(),
            Vault::new(Path::new(".")),
        )
        .unwrap();
        store.0.execute(
            "INSERT INTO identities (name, username, password_ref) VALUES ('Debian', 'debian', 'example-reference')",
            [],
        ).unwrap();
        let id = store.list_identities().unwrap()[0].id;
        for name in ["One", "Two"] {
            store
                .save_host(&mut Host {
                    name: name.into(),
                    auth: Some(HostAuth::Identity(id)),
                    ..host()
                })
                .unwrap();
        }
        assert!(
            store
                .save_host(&mut Host {
                    auth: Some(HostAuth::Identity(id + 1)),
                    ..host()
                })
                .is_err()
        );
        assert_eq!(store.list().unwrap().len(), 2);
        let edited = store
            .save_identity(
                Some(id),
                "Linux".into(),
                "operator".into(),
                PasswordUpdate::Keep,
            )
            .unwrap();
        assert_eq!(edited.password_ref, "example-reference");
        assert_eq!(store.list_identities().unwrap()[0].username, "operator");
        assert!(
            store
                .list()
                .unwrap()
                .iter()
                .all(|host| host.auth == Some(HostAuth::Identity(id)))
        );
    }
}
