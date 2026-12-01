use std::sync::{Arc, OnceLock};

use gpui::{Image, ImageFormat};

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
