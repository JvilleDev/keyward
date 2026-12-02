use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub(crate) const SERVER: &str = "server";
pub(crate) const TERMINAL: &str = "terminal";
pub(crate) const KEY: &str = "key";
pub(crate) const SHIELD: &str = "shield";
pub(crate) const PLUS: &str = "plus";
pub(crate) const GROUP: &str = "group";
pub(crate) const ACTIVITY: &str = "activity";
pub(crate) const CHECK: &str = "check";
pub(crate) const SEARCH: &str = "search";
pub(crate) const CHEVRON_RIGHT: &str = "chevron-right";
pub(crate) const CHEVRON_LEFT: &str = "chevron-left";
pub(crate) const CHEVRON_DOWN: &str = "chevron-down";
pub(crate) const CHEVRON_UP: &str = "chevron-up";
pub(crate) const COPY: &str = "copy";
pub(crate) const PENCIL: &str = "pencil";
pub(crate) const TRASH: &str = "trash";
pub(crate) const ALERT: &str = "alert";
pub(crate) const LOCK: &str = "lock";
pub(crate) const REFRESH: &str = "refresh";
pub(crate) const INFO: &str = "info";
pub(crate) const USER: &str = "user";
pub(crate) const AGENT: &str = "agent";
pub(crate) const MORE: &str = "more";
pub(crate) const CLOCK: &str = "clock";
pub(crate) const IMPORT: &str = "import";
pub(crate) const LOADER: &str = "loader";
pub(crate) const FILE_KEY: &str = "file-key";
pub(crate) const PAUSE: &str = "pause";
pub(crate) const SHIELD_CHECK: &str = "shield-check";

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
            SHIELD => r#"M12 3 20 6v6c0 4.4-4 7.3-8 9-4-1.7-8-4.6-8-9V6l8-3Zm0 5v4m0 3h.1"#,
            PLUS => r#"M12 5v14M5 12h14"#,
            GROUP => r#"M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"#,
            ACTIVITY => r#"M3 12h4l3-7 4 14 3-7h4"#,
            CHECK => r#"m5 12.5 4.5 4.5L19 7.5"#,
            SEARCH => "M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14Zm5 12 4 4",
            CHEVRON_RIGHT => "m9 6 6 6-6 6",
            CHEVRON_LEFT => "m15 6-6 6 6 6",
            CHEVRON_DOWN => "m6 9 6 6 6-6",
            CHEVRON_UP => "m6 15 6-6 6 6",
            COPY => "M9 9h10v11H9Zm-4 6V4h10",
            PENCIL => "M4 20h4L19 9l-4-4L4 16v4Zm9-13 4 4",
            TRASH => "M4 7h16M10 7V4h4v3m-8 0 1 13h10l1-13M10 11v6m4-6v6",
            ALERT => "M12 4 2.5 20h19L12 4Zm0 6v5m0 2.5h.1",
            LOCK => "M6 11h12v9H6Zm2 0V8a4 4 0 0 1 8 0v3",
            REFRESH => "M20 12a8 8 0 1 1-2.3-5.6M20 4v4h-4",
            INFO => "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Zm0 8v5m0-8h.1",
            USER => "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm-7 8a7 7 0 0 1 14 0",
            AGENT => "M8 7V3m8 4V3M6 7h12v4a6 6 0 0 1-12 0V7Zm6 10v4",
            MORE => "M5 12h.1M12 12h.1M19 12h.1",
            CLOCK => "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18Zm0 4v5l3 2",
            IMPORT => "M12 4v11m-5-5 5 5 5-5M5 20h14",
            LOADER => "M12 3a9 9 0 1 0 9 9",
            FILE_KEY => "M14 3H6v18h12V7Zm0 0v4h4M12 13a2 2 0 1 0 0 .1M12 15v3",
            PAUSE => "M8 5v14m8-14v14",
            SHIELD_CHECK => {
                "M12 3 20 6v6c0 4.4-4 7.3-8 9-4-1.7-8-4.6-8-9V6l8-3Zm-3.5 9 2.5 2.5 4.5-5"
            }
            WINDOW_MINIMIZE => "M6 12h12",
            WINDOW_ZOOM => "M6 6h12v12H6Z",
            WINDOW_CLOSE => "m6.5 6.5 11 11m0-11-11 11",
            _ => return Ok(None),
        };
        // Dots need a heavier stroke to read.
        let width = if path == MORE { "2.6" } else { "1.7" };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{shape}" fill="none" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok([
            SERVER,
            TERMINAL,
            KEY,
            SHIELD,
            PLUS,
            GROUP,
            ACTIVITY,
            CHECK,
            SEARCH,
            CHEVRON_RIGHT,
            CHEVRON_LEFT,
            CHEVRON_DOWN,
            CHEVRON_UP,
            COPY,
            PENCIL,
            TRASH,
            ALERT,
            LOCK,
            REFRESH,
            INFO,
            USER,
            AGENT,
            MORE,
            CLOCK,
            IMPORT,
            LOADER,
            FILE_KEY,
            PAUSE,
            SHIELD_CHECK,
            WINDOW_MINIMIZE,
            WINDOW_ZOOM,
            WINDOW_CLOSE,
        ]
        .map(Into::into)
        .into())
    }
}
