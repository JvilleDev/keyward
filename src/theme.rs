//! Color tokens of the interface.
pub(crate) const GROUND: u32 = 0xfbfbfc;
pub(crate) const SURFACE: u32 = 0xffffff;
pub(crate) const CHROME: u32 = 0xeceef2;
pub(crate) const SUNKEN: u32 = 0xf4f5f7;
pub(crate) const HOVER: u32 = 0xf2f4f7;
pub(crate) const PRESSED: u32 = 0xe8ebf0;
pub(crate) const LINE: u32 = 0xdee2e8;
pub(crate) const LINE_STRONG: u32 = 0xc8ced8;
pub(crate) const INK: u32 = 0x1b1f27;
pub(crate) const INK2: u32 = 0x4f5664;
/// Only on white or the ground: it is too light for the chrome.
pub(crate) const INK3: u32 = 0x687080;
pub(crate) const DISABLED: u32 = 0x858c99;
pub(crate) const PRIMARY: u32 = 0x1e2532;
pub(crate) const ACCENT: u32 = 0x2a56c6;
pub(crate) const ACCENT_TINT: u32 = 0xe9effc;
pub(crate) const ACCENT_LINE: u32 = 0xb9cbf3;
pub(crate) const OK: u32 = 0x1c7a52;
pub(crate) const OK_FILL: u32 = 0x2e9e6b;
pub(crate) const WARN: u32 = 0x8a5300;
pub(crate) const WARN_FILL: u32 = 0xd08a16;
pub(crate) const DANGER: u32 = 0xb4232a;
pub(crate) const DANGER_TINT: u32 = 0xfdecec;
pub(crate) const DANGER_FILL: u32 = 0xd0383f;
pub(crate) const DANGER_LINE: u32 = 0xf2c4c6;
pub(crate) const WARN_LINE: u32 = 0xefd2a0;
pub(crate) const IDENTITY: u32 = 0x4f5b93;

/// Meaning carried by a color. Always shown next to words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tone {
    Neutral,
    Ok,
    Warn,
    Danger,
    Info,
}

impl Tone {
    pub(crate) fn ink(self) -> u32 {
        match self {
            Self::Neutral => INK2,
            Self::Ok => OK,
            Self::Warn => WARN,
            Self::Danger => DANGER,
            Self::Info => 0x3a4f75,
        }
    }

    pub(crate) fn dot(self) -> u32 {
        match self {
            Self::Neutral => 0x9aa1ad,
            Self::Ok => OK_FILL,
            Self::Warn => WARN_FILL,
            Self::Danger => DANGER_FILL,
            Self::Info => 0x6b86bf,
        }
    }

    pub(crate) fn tint(self) -> u32 {
        match self {
            Self::Neutral => 0xeef0f3,
            Self::Ok => 0xe3f3eb,
            Self::Warn => 0xfdf1dc,
            Self::Danger => DANGER_TINT,
            Self::Info => 0xe8edf6,
        }
    }

    pub(crate) fn line(self) -> u32 {
        match self {
            Self::Neutral => LINE,
            Self::Ok => 0xb7deca,
            Self::Warn => WARN_LINE,
            Self::Danger => DANGER_LINE,
            Self::Info => 0xc7d3ea,
        }
    }
}
