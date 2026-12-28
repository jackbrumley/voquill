//! The connection Voquill sends X11 key events through, and the keyboard map
//! that turns characters into key codes. This is the only code that opens or
//! closes that connection.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as XTestExt;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperExt;

pub(super) type InputResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(super) const XK_SHIFT_L: u32 = 0xFFE1;
pub(super) const XK_SHIFT_R: u32 = 0xFFE2;
pub(super) const XK_CONTROL_L: u32 = 0xFFE3;
pub(super) const XK_CONTROL_R: u32 = 0xFFE4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ResolvedKey {
    pub(super) keycode: u8,
    pub(super) needs_shift: bool,
}

pub(super) struct KeyboardMap {
    pub(super) keysyms_per_keycode: usize,
    pub(super) min_keycode: u8,
    pub(super) keysyms: Vec<u32>,
    pub(super) shift_keycode: u8,
    pub(super) ctrl_keycode: u8,
}

fn load_keyboard_map(
    connection: &RustConnection,
) -> Result<KeyboardMap, Box<dyn std::error::Error + Send + Sync>> {
    let setup = connection.setup();
    let min_keycode = setup.min_keycode;
    let keycode_count = setup.max_keycode - setup.min_keycode + 1;
    let reply = connection
        .get_keyboard_mapping(min_keycode, keycode_count)?
        .reply()?;

    let keysyms_per_keycode = reply.keysyms_per_keycode as usize;
    let keysyms = reply.keysyms;

    let shift_keycode = resolve_keysym_keycode_raw(
        min_keycode,
        keysyms_per_keycode,
        &keysyms,
        &[XK_SHIFT_L, XK_SHIFT_R],
    )
    .unwrap_or(50);

    let ctrl_keycode = resolve_keysym_keycode_raw(
        min_keycode,
        keysyms_per_keycode,
        &keysyms,
        &[XK_CONTROL_L, XK_CONTROL_R],
    )
    .unwrap_or(37);

    Ok(KeyboardMap {
        keysyms_per_keycode,
        min_keycode,
        keysyms,
        shift_keycode,
        ctrl_keycode,
    })
}

fn resolve_keysym_keycode_raw(
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: &[u32],
    targets: &[u32],
) -> Option<u8> {
    for (index, chunk) in keysyms.chunks(keysyms_per_keycode).enumerate() {
        if chunk.iter().any(|keysym| targets.contains(keysym)) {
            return Some(min_keycode.saturating_add(index as u8));
        }
    }
    None
}

pub(super) fn resolve_keysym_keycode(
    keyboard_map: &KeyboardMap,
    target: u32,
) -> Option<ResolvedKey> {
    for (index, chunk) in keyboard_map
        .keysyms
        .chunks(keyboard_map.keysyms_per_keycode)
        .enumerate()
    {
        // Only the first two columns (unshifted and Shift) can be typed with
        // Shift alone; later columns need AltGr or another group, so a match
        // there would type the wrong character.
        for (column, keysym) in chunk.iter().take(2).enumerate() {
            if *keysym == target {
                return Some(ResolvedKey {
                    keycode: keyboard_map.min_keycode.saturating_add(index as u8),
                    needs_shift: column == 1,
                });
            }
        }
    }

    None
}

/// Sends key events to the X server. Only reachable through
/// [`with_virtual_keyboard`].
pub(super) struct VirtualKeyboard {
    connection: RustConnection,
    pub(super) map: KeyboardMap,
}

impl VirtualKeyboard {
    fn connect() -> InputResult<Self> {
        let (connection, _screen_number) = RustConnection::connect(None)?;
        let map = load_keyboard_map(&connection)?;
        Ok(Self { connection, map })
    }

    pub(super) fn press(&self, keycode: u8) -> InputResult<()> {
        self.send_key_event(KEY_PRESS_EVENT, keycode)
    }

    pub(super) fn release(&self, keycode: u8) -> InputResult<()> {
        self.send_key_event(KEY_RELEASE_EVENT, keycode)
    }

    /// Hands every queued event to the X server without waiting for it.
    pub(super) fn flush(&self) -> InputResult<()> {
        self.connection.flush()?;
        Ok(())
    }

    fn send_key_event(&self, event_type: u8, keycode: u8) -> InputResult<()> {
        self.connection
            .xtest_fake_input(event_type, keycode, 0, x11rb::NONE, 0, 0, 0)?;
        Ok(())
    }

    /// Waits until the X server has processed every event sent so far.
    fn wait_until_processed(&self) -> InputResult<()> {
        self.connection.sync()?;
        Ok(())
    }
}

/// Runs `operation` with a connected keyboard and closes the connection only
/// once the X server has processed every event. The server discards whatever
/// it has not read yet when a client disconnects, so closing after a mere
/// flush can lose the last key release and leave that key repeating.
pub(super) fn with_virtual_keyboard<T>(
    operation: impl FnOnce(&VirtualKeyboard) -> InputResult<T>,
) -> InputResult<T> {
    let keyboard = VirtualKeyboard::connect()?;
    let outcome = operation(&keyboard);
    let processed = keyboard.wait_until_processed();
    let value = outcome?;
    processed?;
    Ok(value)
}
