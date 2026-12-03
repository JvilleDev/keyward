//! How a terminal looks. Themes color what the server sends; they never change it.

/// Settings keys in the local database.
pub(crate) const THEME_SETTING: &str = "terminal_theme";
pub(crate) const FONT_SIZE_SETTING: &str = "terminal_font_size";
pub(crate) const NUMBERS_SETTING: &str = "terminal_line_numbers";
pub(crate) const HEADER_SETTING: &str = "terminal_host_header";
pub(crate) const GROUPING_SETTING: &str = "terminal_command_blocks";

pub(crate) const FONT_SIZES: [u8; 7] = [11, 12, 13, 14, 15, 16, 18];
pub(crate) const DEFAULT_FONT_SIZE: u8 = 13;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Theme {
    /// Stored in the database.
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) background: u32,
    pub(crate) foreground: u32,
    pub(crate) cursor: u32,
    /// The cursor of a terminal without the keyboard.
    pub(crate) cursor_idle: u32,
    pub(crate) selection: u32,
    /// The 16 ANSI colors: normal, then bright.
    pub(crate) ansi: [u32; 16],
    /// The margin with line numbers, its edge, its text and the cursor's number.
    pub(crate) panel: u32,
    pub(crate) rule: u32,
    pub(crate) muted: u32,
    pub(crate) marker: u32,
}

/// The first one is the default.
pub(crate) static THEMES: [Theme; 4] = [
    Theme {
        id: "noche",
        label: "Noche",
        background: 0x15171c,
        foreground: 0xd7dce5,
        cursor: 0xa6b6d5,
        cursor_idle: 0x596170,
        selection: 0x3d527a,
        ansi: [
            0x22252d, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
            0x5c6370, 0xff7a85, 0xb0db91, 0xffd68e, 0x80c7ff, 0xdf98f4, 0x70d4df, 0xffffff,
        ],
        panel: 0x1b1e25,
        rule: 0x2a2f3a,
        muted: 0x858d9c,
        marker: 0xffd68e,
    },
    Theme {
        id: "dia",
        label: "Día",
        background: 0xfbfbfc,
        foreground: 0x1b1f27,
        cursor: 0x2a56c6,
        cursor_idle: 0xa9b0bd,
        selection: 0xccdaf7,
        ansi: [
            0x1b1f27, 0xb4232a, 0x1c7a52, 0x8a5300, 0x2a56c6, 0x8b3fa8, 0x0f7285, 0x6b7280,
            0x4f5664, 0xd0383f, 0x218a5e, 0xa56500, 0x3b6be0, 0xa34fc2, 0x12859b, 0x858c99,
        ],
        panel: 0xf1f2f5,
        rule: 0xdee2e8,
        muted: 0x687080,
        marker: 0xa56500,
    },
    Theme {
        id: "nord",
        label: "Nord",
        background: 0x2e3440,
        foreground: 0xd8dee9,
        cursor: 0xd8dee9,
        cursor_idle: 0x616e88,
        selection: 0x4c566a,
        ansi: [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x616e88, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
        panel: 0x343b48,
        rule: 0x434c5e,
        muted: 0x949fb3,
        marker: 0xebcb8b,
    },
    Theme {
        id: "gruvbox",
        label: "Gruvbox",
        background: 0x282828,
        foreground: 0xebdbb2,
        cursor: 0xebdbb2,
        cursor_idle: 0x7c6f64,
        selection: 0x504945,
        ansi: [
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
        panel: 0x302f2e,
        rule: 0x3c3836,
        muted: 0xa89984,
        marker: 0xfabd2f,
    },
];

/// The theme with this id, or the default for an unknown or missing one.
pub(crate) fn theme(id: Option<&str>) -> &'static Theme {
    THEMES
        .iter()
        .find(|theme| Some(theme.id) == id)
        .unwrap_or(&THEMES[0])
}

/// A stored font size, or the default for anything not offered.
pub(crate) fn font_size(stored: Option<&str>) -> u8 {
    stored
        .and_then(|value| value.parse().ok())
        .filter(|size| FONT_SIZES.contains(size))
        .unwrap_or(DEFAULT_FONT_SIZE)
}

impl Theme {
    /// The color of a terminal color index: the 256 palette, then the named slots.
    pub(crate) fn color(&self, index: usize) -> u32 {
        match index {
            0..=15 => self.ansi[index],
            16..=231 => {
                let n = index - 16;
                let component = |n: usize| if n == 0 { 0 } else { 55 + n * 40 };
                ((component(n / 36) << 16) | (component(n / 6 % 6) << 8) | component(n % 6)) as u32
            }
            232..=255 => (8 + (index as u32 - 232) * 10) * 0x010101,
            257 => self.background,
            258 => self.cursor,
            // The dim variants of the first eight colors.
            259..=266 => self.ansi[index - 259],
            _ => self.foreground,
        }
    }
}

/// A choice among a few options, stored by id.
pub(crate) trait Choice: Copy + PartialEq + 'static {
    /// Each option with its stored id and its label. The first is the default.
    const ALL: &'static [(Self, &'static str, &'static str)];

    fn stored(id: Option<&str>) -> Self {
        Self::ALL
            .iter()
            .find(|option| Some(option.1) == id)
            .unwrap_or(&Self::ALL[0])
            .0
    }

    fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|option| option.0 == self)
            .map_or("", |option| option.1)
    }
}

/// The margin that numbers the lines of a terminal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Numbers {
    Absolute,
    /// Counted from the cursor's line.
    Relative,
    Hidden,
}

impl Choice for Numbers {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Absolute, "absolute", "Absolutos"),
        (Self::Relative, "relative", "Relativos al cursor"),
        (Self::Hidden, "hidden", "Ocultos"),
    ];
}

/// How much of the host's state shows above its terminal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Header {
    Strip,
    Full,
    Hidden,
}

impl Choice for Header {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::Strip, "strip", "Franja"),
        (Self::Full, "full", "Completa"),
        (Self::Hidden, "hidden", "Oculta"),
    ];
}

/// Whether output is grouped under the command that produced it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Grouping {
    On,
    Off,
}

impl Choice for Grouping {
    const ALL: &'static [(Self, &'static str, &'static str)] = &[
        (Self::On, "on", "Activados"),
        (Self::Off, "off", "Desactivados"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Appearance {
    pub(crate) theme: &'static Theme,
    pub(crate) font_size: u8,
    pub(crate) numbers: Numbers,
    pub(crate) header: Header,
    pub(crate) grouping: Grouping,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: &THEMES[0],
            font_size: DEFAULT_FONT_SIZE,
            numbers: Numbers::stored(None),
            header: Header::stored(None),
            grouping: Grouping::stored(None),
        }
    }
}

impl Appearance {
    pub(crate) fn line_height(self) -> f32 {
        (f32::from(self.font_size) * 1.54).round()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_settings_fall_back_to_the_defaults() {
        assert_eq!(theme(Some("nord")).label, "Nord");
        assert_eq!(theme(Some("borrado")).id, "noche");
        assert_eq!(theme(None).id, "noche");
        assert_eq!(font_size(Some("16")), 16);
        assert_eq!(font_size(Some("400")), DEFAULT_FONT_SIZE);
        assert_eq!(Appearance::default().line_height(), 20.);
        assert_eq!(Numbers::stored(Some("relative")), Numbers::Relative);
        assert_eq!(Numbers::stored(None), Numbers::Absolute);
        assert_eq!(Header::stored(Some("otra")), Header::Strip);
        assert_eq!(Header::Full.id(), "full");
    }

    #[test]
    fn colors_cover_the_palette_and_the_named_slots() {
        let theme = theme(Some("dia"));
        assert_eq!(theme.color(1), theme.ansi[1]);
        assert_eq!(theme.color(16), 0);
        assert_eq!(theme.color(231), 0xffffff);
        assert_eq!(theme.color(232), 0x080808);
        assert_eq!(theme.color(256), theme.foreground);
        assert_eq!(theme.color(257), theme.background);
        assert_eq!(theme.color(260), theme.ansi[1]);
    }
}
