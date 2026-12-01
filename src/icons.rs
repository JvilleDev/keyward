use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub(crate) const SERVER: &str = "server";
pub(crate) const TERMINAL: &str = "terminal";
pub(crate) const KEY: &str = "key";
pub(crate) const LOCK: &str = "lock";
pub(crate) const SHIELD: &str = "shield";
pub(crate) const PLUS: &str = "plus";
pub(crate) const EXTERNAL: &str = "external";
pub(crate) const GROUP: &str = "group";
pub(crate) const ACTIVITY: &str = "activity";

macro_rules! system_icons {
    ($($name:literal),+) => {
        fn system_icon(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("os/", $name) => {
                    Some(include_bytes!(concat!("../assets/os/", $name, ".svg")))
                })+
                _ => None,
            }
        }
    };
}
system_icons!(
    "almalinux",
    "alpinelinux",
    "apple",
    "archlinux",
    "centos",
    "debian",
    "fedora",
    "freebsd",
    "kalilinux",
    "linux",
    "opensuse",
    "raspberrypi",
    "redhat",
    "rockylinux",
    "ubuntu",
    "windows"
);

pub(crate) const WINDOW_MINIMIZE: &str = "window-minimize";
pub(crate) const WINDOW_ZOOM: &str = "window-zoom";
pub(crate) const WINDOW_CLOSE: &str = "window-close";

pub(crate) struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = system_icon(path) {
            return Ok(Some(Cow::Borrowed(icon)));
        }
        let shape = match path {
            SERVER => {
                r#"M5 4h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Zm0 9h14a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2Zm2-5.5h.1m-.1 9h.1m8-9h3m-3 9h3"#
            }
            TERMINAL => {
                r#"M6 4h12a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3Zm1 5 3 3-3 3m6 0h4"#
            }
            KEY => r#"M11 12a4.5 4.5 0 1 0 1 1l4-4 2 2 2-2-2-2 3-3-2-2Z"#,
            LOCK => {
                r#"M7 10V8a5 5 0 0 1 10 0v2M6 10h12a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1v-8a1 1 0 0 1 1-1Zm6 4v2"#
            }
            SHIELD => r#"M12 3 20 6v6c0 4.4-4 7.3-8 9-4-1.7-8-4.6-8-9V6l8-3Zm0 5v4m0 3h.1"#,
            PLUS => r#"M12 5v14M5 12h14"#,
            GROUP => r#"M4 4h6v6H4Zm10 0h6v6h-6ZM4 14h6v6H4Zm10 0h6v6h-6Z"#,
            ACTIVITY => r#"M3 12h4l3-7 4 14 3-7h4"#,
            EXTERNAL => {
                r#"M13 5h6v6m0-6-9 9m7-1v5a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1h5"#
            }
            WINDOW_MINIMIZE => "M6 12h12",
            WINDOW_ZOOM => "M6 6h12v12H6Z",
            WINDOW_CLOSE => "m6.5 6.5 11 11m0-11-11 11",
            _ => return Ok(None),
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{shape}" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok([
            SERVER,
            TERMINAL,
            KEY,
            LOCK,
            SHIELD,
            PLUS,
            EXTERNAL,
            GROUP,
            ACTIVITY,
            WINDOW_MINIMIZE,
            WINDOW_ZOOM,
            WINDOW_CLOSE,
        ]
        .map(Into::into)
        .into())
    }
}
