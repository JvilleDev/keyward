use gpui::{
    App, Div, FontWeight, KeyBinding, Menu, MenuItem, MouseButton, Pixels, Window,
    WindowControlArea, actions, div, img, prelude::*, px, rgb, svg,
};

use crate::{
    branding, icons,
    motion::{Activate, MotionFrame, Palette},
    theme::{CHROME, INK2, LINE},
    widgets::{keys, tip},
    workspace::Workspace,
};

actions!(keyward_window, [Close, Minimize, Zoom, CloseTabOrWindow]);

#[derive(Clone, Copy)]
enum Control {
    Minimize,
    Zoom,
    Close,
}

impl Control {
    fn label(self) -> &'static str {
        match self {
            Self::Minimize => "Minimizar",
            Self::Zoom => "Ampliar o restaurar",
            Self::Close => "Cerrar ventana",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Minimize => icons::WINDOW_MINIMIZE,
            Self::Zoom => icons::WINDOW_ZOOM,
            Self::Close => icons::WINDOW_CLOSE,
        }
    }

    /// Windows handles clicks on its own title bar controls once told where they are.
    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Zoom => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    fn perform(self, window: &mut Window) {
        match self {
            Self::Minimize => window.minimize_window(),
            Self::Zoom => window.zoom_window(),
            Self::Close => window.remove_window(),
        }
    }
}

pub(crate) struct WindowChrome;

impl WindowChrome {
    pub(crate) fn render(
        session_bar: Option<(Pixels, Div)>,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let mut controls = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(2.))
            .pr_2();
        for control in [Control::Minimize, Control::Zoom, Control::Close] {
            controls = controls.child(window_button(control, motion, window, cx));
        }

        let title = drag_region(div().h_full().flex().items_center().gap_2().pl(px(14.)))
            .child(img(branding::titlebar_icon()).size(px(22.)).flex_shrink_0())
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Keyward"),
            );
        let center = match session_bar {
            Some((sidebar_width, bar)) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(
                    title
                        .w(sidebar_width)
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(rgb(LINE)),
                )
                .child(bar)
                .child(drag_region(div().flex_1().min_w(px(52.)).h_full())),
            None => title.flex_1(),
        };

        div()
            .h(px(44.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(CHROME))
            .child(center)
            .child(controls)
    }

    pub(crate) fn bind_keys(cx: &mut App) {
        cx.bind_keys([
            KeyBinding::new(keys("cmd-w", "ctrl-shift-w"), CloseTabOrWindow, None),
            KeyBinding::new(keys("cmd-m", "ctrl-shift-m"), Minimize, None),
        ]);
        cx.on_action(|_: &CloseTabOrWindow, cx| close_tab_or_window(cx));
        cx.on_action(|_: &Close, cx| perform_active(Control::Close, cx));
        cx.on_action(|_: &Minimize, cx| perform_active(Control::Minimize, cx));
        cx.on_action(|_: &Zoom, cx| perform_active(Control::Zoom, cx));
    }

    pub(crate) fn menu() -> Menu {
        Menu {
            name: "Ventana".into(),
            items: vec![
                MenuItem::action(Control::Minimize.label(), Minimize),
                MenuItem::action(Control::Zoom.label(), Zoom),
                MenuItem::separator(),
                MenuItem::action(Control::Close.label(), Close),
            ],
        }
    }
}

/// Moves the window when dragged.
pub(crate) fn drag_region(region: Div) -> Div {
    let region = if cfg!(windows) {
        region.window_control_area(WindowControlArea::Drag)
    } else {
        region
    };
    region.on_mouse_down(MouseButton::Left, |event, window, _| {
        if event.click_count == 2 {
            window.titlebar_double_click();
        } else if event.click_count == 1 {
            start_drag(window);
        }
    })
}

/// ⌘W closes the session in view; anywhere else, the window.
fn close_tab_or_window(cx: &mut App) {
    if let Some(handle) = cx
        .active_window()
        .and_then(|handle| handle.downcast::<Workspace>())
    {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |workspace, window, cx| {
                if !workspace.close_current_session(window, cx) {
                    window.remove_window();
                }
            });
        });
    } else {
        perform_active(Control::Close, cx);
    }
}

fn perform_active(control: Control, cx: &mut App) {
    if let Some(handle) = cx.active_window() {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| control.perform(window));
        });
    }
}

fn window_button(
    control: Control,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (hover, active) = if matches!(control, Control::Close) {
        (0xf3e0e2, 0xeccecf)
    } else {
        (0xe0e3e9, 0xd4d9e1)
    };
    motion
        .surface(
            control.icon(),
            Palette::new(CHROME, hover, active),
            true,
            window,
            cx,
        )
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(CHROME))
        .child(
            svg()
                .path(control.icon())
                .size(px(15.))
                .text_color(rgb(INK2)),
        )
        .when(cfg!(windows), |button| {
            button.window_control_area(control.area())
        })
        .on_activate(move |_, window, _| control.perform(window))
        .tooltip(tip(
            control.label(),
            match control {
                Control::Minimize => Some(keys("⌘M", "Ctrl+Shift+M")),
                Control::Zoom => None,
                Control::Close => Some(keys("⌘W", "Ctrl+Shift+W")),
            },
        ))
}

#[cfg(target_os = "macos")]
fn with_native_window(window: &Window, callback: impl FnOnce(&objc2_app_kit::NSWindow)) {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // GPUI's AppKit handle borrows a live NSView. These callbacks run on the UI thread
    // and keep the view borrowed only while retrieving its owning window.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    if let Some(native_window) = view.window() {
        callback(&native_window);
    }
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub(crate) fn hide_standard_buttons(window: &Window) {
    #[cfg(target_os = "macos")]
    with_native_window(window, |native_window| {
        use objc2_app_kit::NSWindowButton;
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = native_window.standardWindowButton(button) {
                button.setHidden(true);
            }
        }
    });
}

fn start_drag(window: &Window) {
    #[cfg(target_os = "macos")]
    with_native_window(window, |native_window| {
        use objc2_app_kit::NSEventType;
        if let Some(event) = native_window.currentEvent()
            && event.r#type() == NSEventType::LeftMouseDown
        {
            native_window.performWindowDragWithEvent(&event);
        }
    });

    #[cfg(not(target_os = "macos"))]
    window.start_window_move();
}
