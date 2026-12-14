use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, Wry};

use crate::clipboard::ClipboardState;
use crate::state::{AppState, VAULT_LOCKED_EVENT, VaultLockedPayload};

/// Identifier for the Noxis system tray icon.
pub const TRAY_ID: &str = "noxis-tray";

const MENU_SHOW_HIDE: &str = "show_hide";
const MENU_LOCK_VAULT: &str = "lock_vault";
const MENU_QUIT: &str = "quit";

/// Managed handle to dynamic tray menu items.
pub struct TrayState {
    lock_item: MenuItem<Wry>,
}

/// Toggle visibility of the main window, focusing it when shown.
pub fn toggle_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
    } else {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Synchronize tray tooltip and `Lock Vault` enabled state with the current vault lock status.
pub fn sync_tray_state(app: &AppHandle, unlocked: bool) {
    if let Some(tray_state) = app.try_state::<TrayState>() {
        let _ = tray_state.lock_item.set_enabled(unlocked);
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tooltip = if unlocked {
            "Noxis — Unlocked"
        } else {
            "Noxis — Locked"
        };
        let _ = tray.set_tooltip(Some(tooltip));
    }
}

/// Initialize the Linux StatusNotifierItem system tray icon and menu.
pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let show_hide_item = MenuItem::with_id(app, MENU_SHOW_HIDE, "Show / Hide Noxis", true, None::<&str>)?;
    let lock_item = MenuItem::with_id(app, MENU_LOCK_VAULT, "Lock Vault", false, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&show_hide_item, &lock_item, &separator, &quit_item])?;

    app.manage(TrayState { lock_item });

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Noxis — Locked")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW_HIDE => {
                toggle_main_window(app);
            }
            MENU_LOCK_VAULT => {
                let was_unlocked = app.state::<AppState>().lock();
                sync_tray_state(app, false);
                if was_unlocked {
                    let _ = app.emit(VAULT_LOCKED_EVENT, VaultLockedPayload { reason: "manual" });
                }
                app.state::<ClipboardState>()
                    .smart_clear_async("vault_locked", app.clone());
            }
            MENU_QUIT => {
                app.state::<AppState>().lock();
                let _ = app
                    .state::<ClipboardState>()
                    .smart_clear_sync(None, "vault_locked", None);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}
