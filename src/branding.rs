use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
};

use gpui::{App, Image, ImageFormat};

/// The interface font, bundled so it looks the same on every Mac.
pub(crate) const UI_FONT: &str = "Inter";

/// Static cuts of the weights the interface uses. The system font changes its shapes
/// with the size, and GPUI then clips the bottom of large titles.
pub(crate) fn load_fonts(cx: &App) {
    let fonts: [&[u8]; 4] = [
        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts.map(Cow::Borrowed).into()) {
        eprintln!("Keyward: no se pudo cargar la fuente {UI_FONT}: {error}");
    }
}

pub(crate) fn titlebar_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    ICON.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/keyward-titlebar.png").to_vec(),
        ))
    })
    .clone()
}

/// The whole logo, for the places that show it large.
pub(crate) fn logo() -> Arc<Image> {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    LOGO.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/keyward-logo.png").to_vec(),
        ))
    })
    .clone()
}

#[cfg(target_os = "macos")]
pub(crate) fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../assets/Keyward.icns"));
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
        let app = NSApplication::sharedApplication(main_thread);
        // AppKit receives a non-null image on the main thread.
        unsafe { app.setApplicationIconImage(Some(&icon)) };
    }
}
