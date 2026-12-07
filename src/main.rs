// Without this, Windows opens a console next to the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod appearance_ui;
mod blocks;
mod branding;
mod context_menu;
mod group_ui;
mod host_editor;
mod host_header;
mod host_trust;
mod hosts;
mod icons;
mod identities;
mod identity_ui;
mod line_count;
mod menus;
mod monitor;
mod monitor_ui;
mod motion;
mod prompt;
mod session_ui;
mod setup;
mod setup_ui;
mod ssh;
mod suggest;
mod system;
mod terminal;
mod terminal_theme;
mod text_field;
mod theme;
mod toast;
mod ui;
mod update;
mod update_ui;
mod vault;
mod widgets;
mod window_chrome;
mod workspace;

use gpui::{App, AppContext, Application, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use hosts::HostStore;
use workspace::Workspace;

/// Installs or uninstalls, in its window unless asked to be quiet.
fn run_setup(request: setup::Request) -> Result<(), Box<dyn std::error::Error>> {
    let folder = setup::folder(&request)?;
    if !request.quiet {
        setup_ui::open(request, folder);
        return Ok(());
    }
    match request.task {
        setup::Task::Install => setup::Install {
            source: std::env::current_exe()?,
            folder,
            desktop: request.desktop,
        }
        .run(|_| {})?,
        setup::Task::Uninstall => setup::uninstall(&folder)?,
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    // An update asks this of a download before installing it: it must touch nothing.
    if arguments.first().is_some_and(|first| first == "--version") {
        println!("{}", update::CURRENT);
        return Ok(());
    }
    if setup::available()
        && let Some(request) = setup::request(&std::env::current_exe()?, &arguments)
    {
        return run_setup(request);
    }
    update::clean_up();
    let data_dir = if cfg!(debug_assertions) {
        std::env::var_os("KEYWARD_DEV_DATA_DIR").map(std::path::PathBuf::from)
    } else {
        None
    };
    let data_dir = data_dir
        .or_else(|| dirs::data_dir().map(|dir| dir.join("Keyward")))
        .ok_or("No se pudo localizar el directorio de datos")?;
    std::fs::create_dir_all(&data_dir)?;
    let db_path = data_dir.join("keyward.sqlite3");
    let store = HostStore::open(&db_path)?;
    let trust = host_trust::TrustStore::new(db_path);
    let hosts = store.list()?;
    let identities = store.list_identities()?;
    let groups = store.list_groups()?;

    Application::new()
        .with_assets(icons::Icons)
        .run(move |cx: &mut App| {
            #[cfg(target_os = "macos")]
            branding::set_dock_icon();

            if cx.text_system().all_font_names().is_empty() {
                eprintln!(
                    "Keyward: no se encontraron fuentes disponibles para mostrar la interfaz."
                );
                cx.quit();
                return;
            }

            branding::load_fonts(cx);
            Workspace::bind_keys(cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::centered(size(px(1160.), px(700.)), cx)),
                        window_min_size: Some(size(px(890.), px(550.))),
                        titlebar: Some(TitlebarOptions {
                            title: Some("Keyward".into()),
                            appears_transparent: true,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    |window, cx| {
                        window_chrome::hide_standard_buttons(window);
                        let workspace = cx
                            .new(|cx| Workspace::new(store, hosts, groups, identities, trust, cx));
                        workspace.read(cx).focus.focus(window);
                        workspace
                    },
                )
                .expect("No se pudo abrir la ventana de Keyward");

            cx.activate(true);
            window
                .update(cx, |_, window, _| window.activate_window())
                .expect("No se pudo activar la ventana de Keyward");
        });

    Ok(())
}
