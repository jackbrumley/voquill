pub mod input;
mod keyboard;
pub mod overlay;
pub mod permissions;
pub mod shortcuts;

use async_trait::async_trait;
use tauri::{Manager, WebviewWindow};

use crate::platform::traits::{
    GlobalShortcutEngine, InputSimulation, PermissionManager, WindowManagement,
};

#[derive(Default)]
pub struct X11Backend;

#[async_trait]
impl InputSimulation for X11Backend {
    fn supported_paste_shortcuts(&self) -> &'static [crate::config::PasteShortcut] {
        &[
            crate::config::PasteShortcut::ShiftInsert,
            crate::config::PasteShortcut::CtrlV,
            crate::config::PasteShortcut::CtrlShiftV,
        ]
    }

    async fn type_text_hardware(
        &self,
        app_handle: &tauri::AppHandle,
        text: &str,
        typing_interval_ms: u64,
        key_press_duration_ms: u64,
    ) -> Result<(), String> {
        let session_state = app_handle.state::<crate::AppState>().session_state.clone();
        input::type_text_hardware(
            text,
            typing_interval_ms,
            key_press_duration_ms,
            &session_state,
        )
        .map_err(|error| error.to_string())
    }

    async fn send_paste_shortcut(
        &self,
        _app_handle: &tauri::AppHandle,
        shortcut: crate::config::PasteShortcut,
    ) -> Result<(), String> {
        input::send_paste_shortcut(shortcut).map_err(|error| error.to_string())
    }

    async fn send_key_combination(
        &self,
        _app_handle: &tauri::AppHandle,
        combination: &str,
        hold_duration_ms: u64,
    ) -> Result<(), String> {
        input::send_key_combination(combination, hold_duration_ms)
            .map_err(|error| error.to_string())
    }

    async fn send_key_down(&self, _app_handle: &tauri::AppHandle, key: &str) -> Result<(), String> {
        input::send_key_down(key).map_err(|error| error.to_string())
    }

    async fn send_key_up(&self, _app_handle: &tauri::AppHandle, key: &str) -> Result<(), String> {
        input::send_key_up(key).map_err(|error| error.to_string())
    }
}

#[async_trait]
impl GlobalShortcutEngine for X11Backend {
    fn supports_fn_modifier(&self) -> bool {
        false
    }

    async fn start_engine(&self, app_handle: tauri::AppHandle, _force: bool) -> Result<(), String> {
        shortcuts::start_x11_hotkey_engine(app_handle).await
    }
}

#[async_trait]
impl PermissionManager for X11Backend {
    // X11 gates neither the microphone nor input emulation.
    async fn request_audio_permission(&self, _app_handle: tauri::AppHandle) -> Result<(), String> {
        Ok(())
    }

    async fn request_input_permission(&self, _app_handle: tauri::AppHandle) -> Result<(), String> {
        Ok(())
    }

    async fn check_permissions(
        &self,
        _config: &crate::config::Config,
    ) -> crate::platform::permissions::PlatformPermissions {
        // All "true" because X11 is open
        crate::platform::permissions::PlatformPermissions {
            audio: true,
            shortcuts: true,
            input_emulation: true,
            input_emulation_restoring: false,
            shortcuts_status: "ready".to_string(),
            shortcuts_detail: None,
            manual_overlay_offset_supported: true,
            overlay_positioning_detail: None,
        }
    }
}

#[async_trait]
impl WindowManagement for X11Backend {
    fn apply_overlay_hints(&self, window: &WebviewWindow) {
        let app_handle = window.app_handle();
        let app_state = app_handle.state::<crate::AppState>();
        let pixels_from_bottom_logical = {
            let config = app_state.config.lock().unwrap();
            config.pixels_from_bottom
        };
        overlay::apply_linux_unfocusable_hints(window, pixels_from_bottom_logical);
    }

    fn position_overlay_window(
        &self,
        window: &WebviewWindow,
        pixels_from_bottom: i32,
    ) -> Result<(), String> {
        overlay::position_overlay_window(window, pixels_from_bottom)
    }
}
