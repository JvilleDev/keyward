//! Identifies the remote operating system and describes how to present it.

/// Read-only probe. `ver` only runs when the Unix half fails, which covers Windows.
pub(crate) const PROBE: &str = "uname -s && cat /etc/os-release || ver";

#[derive(Debug)]
pub(crate) struct System {
    /// Stored in the database.
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) color: u32,
    pub(crate) icon: &'static str,
}

macro_rules! system {
    ($id:literal, $label:literal, $color:literal, $icon:literal) => {
        System {
            id: $id,
            label: $label,
            color: $color,
            icon: concat!("os/", $icon),
        }
    };
}

const SYSTEMS: &[System] = &[
    system!("debian", "Debian", 0xc22a5a, "debian"),
    system!("ubuntu", "Ubuntu", 0xe0592a, "ubuntu"),
    system!("rhel", "Red Hat", 0xd9261c, "redhat"),
    system!("centos", "CentOS", 0x5b3a8e, "centos"),
    system!("fedora", "Fedora", 0x3c6eb4, "fedora"),
    system!("rocky", "Rocky Linux", 0x0f8f68, "rockylinux"),
    system!("almalinux", "AlmaLinux", 0x16507a, "almalinux"),
    system!("alpine", "Alpine Linux", 0x0d597f, "alpinelinux"),
    system!("arch", "Arch Linux", 0x1479b0, "archlinux"),
    system!("opensuse", "openSUSE", 0x4a8f24, "opensuse"),
    system!("kali", "Kali Linux", 0x2f6fdb, "kalilinux"),
    system!("raspbian", "Raspberry Pi OS", 0xb01e4c, "raspberrypi"),
    system!("amzn", "Amazon Linux", 0xc66a0c, "linux"),
    system!("ol", "Oracle Linux", 0xb5432f, "linux"),
    system!("linux", "Linux", 0x41454d, "linux"),
    system!("macos", "macOS", 0x555a63, "apple"),
    system!("freebsd", "FreeBSD", 0xab2b28, "freebsd"),
    system!("windows", "Windows", 0x0f6fc0, "windows"),
];

pub(crate) fn lookup(id: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|system| system.id == id)
}

/// Returns the identifier for the output of [`PROBE`], if it is recognizable.
pub(crate) fn identify(output: &str) -> Option<&'static str> {
    if output.contains("Microsoft Windows") {
        return Some("windows");
    }
    let mut lines = output.lines().map(str::trim);
    match lines.next()? {
        "Darwin" => Some("macos"),
        "FreeBSD" => Some("freebsd"),
        "Linux" => {
            let id = lines
                .find_map(|line| line.strip_prefix("ID="))
                .map(|id| id.trim_matches(['"', '\'']));
            Some(match id {
                Some("opensuse-leap" | "opensuse-tumbleweed") => "opensuse",
                Some(id) => lookup(id).map_or("linux", |system| system.id),
                None => "linux",
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_common_systems_and_ignores_noise() {
        for (output, expected) in [
            (
                "Linux\nPRETTY_NAME=\"Debian GNU/Linux 12\"\nID=debian\n",
                Some("debian"),
            ),
            (
                "Linux\nNAME=\"Red Hat\"\nVERSION_ID=\"9.4\"\nID=\"rhel\"\n",
                Some("rhel"),
            ),
            ("Linux\nID_LIKE=debian\nID=ubuntu\n", Some("ubuntu")),
            ("Linux\nID=\"opensuse-leap\"\n", Some("opensuse")),
            ("Linux\nID=somethingnew\n", Some("linux")),
            ("Linux\n", Some("linux")),
            ("Darwin\n", Some("macos")),
            (
                "\r\nMicrosoft Windows [Version 10.0.20348]\r\n",
                Some("windows"),
            ),
            ("% Unknown command\n", None),
            ("", None),
        ] {
            assert_eq!(identify(output), expected, "{output:?}");
        }
    }

    #[test]
    fn every_system_has_a_bundled_icon() {
        use gpui::AssetSource;
        for system in SYSTEMS {
            assert!(
                crate::icons::Icons.load(system.icon).unwrap().is_some(),
                "{}",
                system.id
            );
        }
    }
}
