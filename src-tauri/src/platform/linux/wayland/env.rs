use crate::app::identity::APP_ID;

const DISABLE_DMABUF_RENDERER: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
const FORCE_SHARED_MEMORY: &str = "WEBKIT_DMABUF_RENDERER_FORCE_SHM";

pub fn configure_linux_session_environment() {
    // CRITICAL: Set app identity BEFORE any GTK/Portal operations
    // This must happen at the very start so all D-Bus calls are signed with the correct app_id
    // GTK uses the prgname as the Wayland app_id.
    gtk::glib::set_prgname(Some(APP_ID));
    gtk::glib::set_application_name("Voquill");

    std::env::set_var("WEBKIT_DISABLE_GPU_SANDBOX", "1");

    if should_force_wayland_backend() {
        // Enforce Wayland backend for GTK on native Wayland sessions.
        std::env::set_var("GDK_BACKEND", "wayland");
    }

    if std::env::var("GDK_BACKEND")
        .is_ok_and(|backend| backend.split(',').next() == Some("wayland"))
    {
        configure_wayland_webkit_renderer();
    } else {
        std::env::set_var(DISABLE_DMABUF_RENDERER, "1");
    }
}

/// Force GTK's native Wayland backend only on a real Wayland session with a
/// reachable display, and never over a `GDK_BACKEND` the user chose
/// (APP_STANDARD.md §2).
fn should_force_wayland_backend() -> bool {
    std::env::var_os("GDK_BACKEND").is_none()
        && std::env::var("XDG_SESSION_TYPE")
            .is_ok_and(|value| value.eq_ignore_ascii_case("wayland"))
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

fn configure_wayland_webkit_renderer() {
    // These WebKitGTK getters read the linked library version without initializing GTK.
    let (major, minor, micro) = unsafe {
        (
            webkit2gtk_sys::webkit_get_major_version(),
            webkit2gtk_sys::webkit_get_minor_version(),
            webkit2gtk_sys::webkit_get_micro_version(),
        )
    };

    if std::env::var_os(DISABLE_DMABUF_RENDERER).is_some()
        || std::env::var_os(FORCE_SHARED_MEMORY).is_some()
    {
        crate::log_info!("Wayland WebKitGTK {major}.{minor}.{micro}: using renderer override");
        return;
    }

    // Keep the EGL crash workaround. On 2.54+, disabling the renderer drops
    // pixels outside the latest repaint. Forcing shared memory keeps the
    // compositor active and avoids DMA-BUF imports.
    let renderer_setting = if (major, minor) >= (2, 54) {
        FORCE_SHARED_MEMORY
    } else {
        DISABLE_DMABUF_RENDERER
    };
    std::env::set_var(renderer_setting, "1");
    crate::log_info!("Wayland WebKitGTK {major}.{minor}.{micro}: set {renderer_setting}=1");
}

pub fn check_wayland_display() {
    // Diagnostic: Confirm we are running on Wayland
    if let Some(display) = gdk::Display::default() {
        use gtk::glib::prelude::ObjectExt;
        let type_name = display.type_().name();
        let backend = if type_name.contains("Wayland") {
            "Wayland"
        } else if type_name.contains("X11") {
            "X11"
        } else {
            "Unknown"
        };
        crate::log_info!("GDK Backend: {} ({})", backend, type_name);
    }
}
