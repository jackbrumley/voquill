use std::thread;
use std::time::Duration;

use super::keyboard::{
    resolve_keysym_keycode, with_virtual_keyboard, InputResult, KeyboardMap, ResolvedKey,
    VirtualKeyboard, XK_CONTROL_L, XK_CONTROL_R, XK_SHIFT_L, XK_SHIFT_R,
};

const XK_INSERT: u32 = 0xFF63;
const XK_RETURN: u32 = 0xFF0D;
const XK_TAB: u32 = 0xFF09;

fn resolve_text_keys(
    text: &str,
    keyboard_map: &KeyboardMap,
) -> Result<Vec<ResolvedKey>, Vec<char>> {
    let mut resolved = Vec::with_capacity(text.chars().count());
    let mut unsupported = Vec::new();

    for character in text.chars() {
        let keysym = crate::platform::linux::keysym::keysym_for_char(character);
        let Some(key) = resolve_keysym_keycode(keyboard_map, keysym) else {
            unsupported.push(character);
            continue;
        };

        resolved.push(key);
    }

    if unsupported.is_empty() {
        Ok(resolved)
    } else {
        Err(unsupported)
    }
}

fn paste_via_clipboard_shortcut(
    keyboard: &VirtualKeyboard,
    shortcut: crate::config::PasteShortcut,
) -> InputResult<()> {
    // Safety clear: release modifiers first to clear any latent modifier state
    keyboard.release(keyboard.map.ctrl_keycode)?;
    keyboard.release(keyboard.map.shift_keycode)?;
    keyboard.flush()?;
    thread::sleep(Duration::from_millis(10));

    match shortcut {
        crate::config::PasteShortcut::CommandV => {
            return Err("Command+V paste is only supported on macOS".into());
        }
        crate::config::PasteShortcut::ShiftInsert => {
            let insert_key = resolve_keysym_keycode(&keyboard.map, XK_INSERT)
                .ok_or_else(|| "Failed to resolve keycode for Insert".to_string())?;

            keyboard.press(keyboard.map.shift_keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.press(insert_key.keycode)?;
            keyboard.release(insert_key.keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.release(keyboard.map.shift_keycode)?;
            keyboard.flush()?;
        }
        crate::config::PasteShortcut::CtrlV => {
            let v_key = resolve_keysym_keycode(&keyboard.map, 'v' as u32)
                .ok_or_else(|| "Failed to resolve keycode for 'v'".to_string())?;

            keyboard.press(keyboard.map.ctrl_keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.press(v_key.keycode)?;
            keyboard.release(v_key.keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.release(keyboard.map.ctrl_keycode)?;
            keyboard.flush()?;
        }
        crate::config::PasteShortcut::CtrlShiftV => {
            let v_key = resolve_keysym_keycode(&keyboard.map, 'v' as u32)
                .ok_or_else(|| "Failed to resolve keycode for 'v'".to_string())?;

            keyboard.press(keyboard.map.ctrl_keycode)?;
            keyboard.press(keyboard.map.shift_keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.press(v_key.keycode)?;
            keyboard.release(v_key.keycode)?;
            keyboard.flush()?;
            thread::sleep(Duration::from_millis(50));

            keyboard.release(keyboard.map.shift_keycode)?;
            keyboard.release(keyboard.map.ctrl_keycode)?;
            keyboard.flush()?;
        }
    }
    Ok(())
}

pub fn send_paste_shortcut(shortcut: crate::config::PasteShortcut) -> InputResult<()> {
    crate::log_info!("[X11] send_paste_shortcut: connecting to X11 display...");
    let result = with_virtual_keyboard(|keyboard| {
        crate::log_info!(
            "[X11] send_paste_shortcut: loaded keyboard map, sending {:?} via XTest",
            shortcut
        );
        paste_via_clipboard_shortcut(keyboard, shortcut)
    });
    match &result {
        Ok(()) => crate::log_info!("[X11] send_paste_shortcut: completed successfully"),
        Err(e) => crate::log_warn!("[X11] send_paste_shortcut: failed: {}", e),
    }
    result
}

pub fn type_text_hardware(
    text: &str,
    typing_interval_ms: u64,
    key_press_duration_ms: u64,
    session_state: &std::sync::Arc<std::sync::Mutex<crate::app::state::SessionState>>,
) -> InputResult<()> {
    let interval_ms = typing_interval_ms;
    let hold_duration = Duration::from_millis(key_press_duration_ms);

    crate::log_info!(
        "[X11 Engine] Typing: '{}' (Speed: {}ms, Hold: {}ms)",
        text,
        interval_ms,
        key_press_duration_ms
    );

    with_virtual_keyboard(|keyboard| {
        let resolved_keys = match resolve_text_keys(text, &keyboard.map) {
            Ok(keys) => keys,
            Err(unsupported_characters) => {
                let unsupported = unsupported_characters
                    .iter()
                    .map(|character| format!("'{}'", character))
                    .collect::<Vec<String>>()
                    .join(", ");
                crate::log_warn!(
                    "[X11 Engine] Cannot type these characters ({}). Pasting the text instead.",
                    unsupported
                );
                crate::typing::copy_to_clipboard(text)?;
                paste_via_clipboard_shortcut(keyboard, crate::config::PasteShortcut::ShiftInsert)?;
                crate::log_info!("X11 Clipboard fallback paste complete");
                return Ok(());
            }
        };

        for key in resolved_keys {
            if *session_state.lock().unwrap() != crate::app::state::SessionState::Typing {
                crate::log_info!("[X11 Engine] Typing aborted: session was cancelled");
                break;
            }

            if key.needs_shift {
                keyboard.press(keyboard.map.shift_keycode)?;
            }

            keyboard.press(key.keycode)?;
            keyboard.flush()?;
            thread::sleep(hold_duration);

            keyboard.release(key.keycode)?;

            if key.needs_shift {
                keyboard.release(keyboard.map.shift_keycode)?;
            }

            keyboard.flush()?;
            if interval_ms > 0 {
                thread::sleep(Duration::from_millis(interval_ms));
            }
        }

        crate::log_info!("X11 Hardware typing complete");
        Ok(())
    })
}

fn parse_x11_keysym(token: &str) -> Result<u32, String> {
    let lower = token.trim().to_lowercase();
    let stripped = lower.strip_prefix("key").unwrap_or(&lower);
    let stripped_digit = stripped.strip_prefix("digit").unwrap_or(stripped);
    let stripped_num = stripped_digit.strip_prefix("num").unwrap_or(stripped_digit);

    if stripped_num.len() == 1 {
        let ch = stripped_num.chars().next().unwrap();
        if ch.is_ascii_alphabetic() {
            return Ok(ch.to_ascii_lowercase() as u32);
        }
        if ch.is_ascii_digit() {
            return Ok(ch as u32);
        }
        match ch {
            ' ' => return Ok(0x0020),
            '.' => return Ok(0x002e),
            ',' => return Ok(0x002c),
            ';' => return Ok(0x003b),
            '/' => return Ok(0x002f),
            '[' => return Ok(0x005b),
            ']' => return Ok(0x005d),
            '\\' => return Ok(0x005c),
            '-' => return Ok(0x002d),
            '=' => return Ok(0x003d),
            '`' => return Ok(0x0060),
            '\'' => return Ok(0x0027),
            _ => {}
        }
    }

    match lower.as_str() {
        "ctrl" | "control" | "lctrl" | "rctrl" => Ok(XK_CONTROL_L),
        "shift" | "lshift" | "rshift" => Ok(XK_SHIFT_L),
        "alt" | "menu" | "lalt" | "ralt" => Ok(0xFFE9),
        "super" | "win" | "cmd" | "meta" => Ok(0xFFEB),
        "space" => Ok(0x0020),
        "enter" | "return" => Ok(XK_RETURN),
        "tab" => Ok(XK_TAB),
        "esc" | "escape" => Ok(0xFF1B),
        "backspace" => Ok(0xFF08),
        "delete" | "del" => Ok(0xFFFF),
        "insert" | "ins" => Ok(XK_INSERT),
        "home" => Ok(0xFF50),
        "end" => Ok(0xFF57),
        "pageup" | "pgup" => Ok(0xFF55),
        "pagedown" | "pgdn" => Ok(0xFF56),
        "up" | "arrowup" => Ok(0xFF52),
        "down" | "arrowdown" => Ok(0xFF54),
        "left" | "arrowleft" => Ok(0xFF51),
        "right" | "arrowright" => Ok(0xFF53),
        "f1" => Ok(0xFFBE),
        "f2" => Ok(0xFFBF),
        "f3" => Ok(0xFFC0),
        "f4" => Ok(0xFFC1),
        "f5" => Ok(0xFFC2),
        "f6" => Ok(0xFFC3),
        "f7" => Ok(0xFFC4),
        "f8" => Ok(0xFFC5),
        "f9" => Ok(0xFFC6),
        "f10" => Ok(0xFFC7),
        "f11" => Ok(0xFFC8),
        "f12" => Ok(0xFFC9),
        _ => Err(format!(
            "Unrecognized key token '{token}'. Expected a valid key (e.g. F1-F12, Ctrl, Alt, Shift, Super, A-Z, 0-9, Space, Enter, Tab, Escape, etc.)"
        )),
    }
}

pub fn send_key_combination(combination: &str, hold_duration_ms: u64) -> InputResult<()> {
    let hold_duration = Duration::from_millis(hold_duration_ms.max(20));
    let parts: Vec<&str> = combination
        .split('+')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err("Empty key combination".into());
    }

    with_virtual_keyboard(|keyboard| {
        let mut modifier_keycodes = Vec::new();
        let mut main_keycodes = Vec::new();

        for part in parts {
            let keysym = parse_x11_keysym(part)?;
            if keysym == XK_CONTROL_L || keysym == XK_CONTROL_R {
                if !modifier_keycodes.contains(&keyboard.map.ctrl_keycode) {
                    modifier_keycodes.push(keyboard.map.ctrl_keycode);
                }
            } else if keysym == XK_SHIFT_L || keysym == XK_SHIFT_R {
                if !modifier_keycodes.contains(&keyboard.map.shift_keycode) {
                    modifier_keycodes.push(keyboard.map.shift_keycode);
                }
            } else {
                let resolved = resolve_keysym_keycode(&keyboard.map, keysym).ok_or_else(|| {
                    format!("Failed to resolve X11 keycode for keysym {:#x}", keysym)
                })?;
                main_keycodes.push(resolved.keycode);
            }
        }

        crate::log_info!(
            "[X11] Sending key combination '{}' (modifiers: {}, keys: {}, hold: {}ms)",
            combination,
            modifier_keycodes.len(),
            main_keycodes.len(),
            hold_duration_ms
        );

        for &mod_code in &modifier_keycodes {
            keyboard.press(mod_code)?;
        }
        keyboard.flush()?;
        thread::sleep(Duration::from_millis(10));

        for &code in &main_keycodes {
            keyboard.press(code)?;
        }
        keyboard.flush()?;

        thread::sleep(hold_duration);

        for &code in main_keycodes.iter().rev() {
            keyboard.release(code)?;
        }
        keyboard.flush()?;
        thread::sleep(Duration::from_millis(10));

        for &mod_code in modifier_keycodes.iter().rev() {
            keyboard.release(mod_code)?;
        }
        keyboard.flush()?;

        crate::log_info!("[X11] Key combination complete");
        Ok(())
    })
}

fn keycode_for_token(keyboard_map: &KeyboardMap, token: &str) -> InputResult<u8> {
    match parse_x11_keysym(token)? {
        XK_CONTROL_L | XK_CONTROL_R => Ok(keyboard_map.ctrl_keycode),
        XK_SHIFT_L | XK_SHIFT_R => Ok(keyboard_map.shift_keycode),
        keysym => resolve_keysym_keycode(keyboard_map, keysym)
            .map(|key| key.keycode)
            .ok_or_else(|| {
                format!("Failed to resolve X11 keycode for keysym {:#x}", keysym).into()
            }),
    }
}

pub fn send_key_down(key: &str) -> InputResult<()> {
    with_virtual_keyboard(|keyboard| {
        let keycode = keycode_for_token(&keyboard.map, key)?;
        crate::log_info!("[X11] Sending KeyDown: '{}' (keycode: {})", key, keycode);
        keyboard.press(keycode)
    })
}

pub fn send_key_up(key: &str) -> InputResult<()> {
    with_virtual_keyboard(|keyboard| {
        let keycode = keycode_for_token(&keyboard.map, key)?;
        crate::log_info!("[X11] Sending KeyUp: '{}' (keycode: {})", key, keycode);
        keyboard.release(keycode)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two keys of a German core keyboard map, laid out the way the X server
    /// reports it: unshifted, Shift, the same pair again, then AltGr levels.
    fn german_keyboard_map() -> KeyboardMap {
        const AT: u32 = 0x40;
        const UDIAERESIS: u32 = 0xFC;
        const UPPER_UDIAERESIS: u32 = 0xDC;
        KeyboardMap {
            keysyms_per_keycode: 6,
            min_keycode: 24,
            keysyms: vec![
                'q' as u32,
                'Q' as u32,
                'q' as u32,
                'Q' as u32,
                AT,
                0,
                UDIAERESIS,
                UPPER_UDIAERESIS,
                UDIAERESIS,
                UPPER_UDIAERESIS,
                0,
                0,
            ],
            shift_keycode: 50,
            ctrl_keycode: 37,
        }
    }

    #[test]
    fn umlauts_resolve_to_their_key_on_a_german_layout() {
        let keys = resolve_text_keys("üÜ", &german_keyboard_map()).unwrap();
        assert_eq!(
            keys,
            vec![
                ResolvedKey {
                    keycode: 25,
                    needs_shift: false
                },
                ResolvedKey {
                    keycode: 25,
                    needs_shift: true
                },
            ]
        );
    }

    #[test]
    fn altgr_characters_are_unsupported_instead_of_typed_as_the_base_key() {
        assert_eq!(
            resolve_text_keys("q@", &german_keyboard_map()),
            Err(vec!['@'])
        );
    }

    /// Types on the display it runs on, so it only runs where CI starts it: in
    /// a virtual display (`xvfb-run`).
    #[test]
    #[ignore = "types on the current X display; run it under xvfb-run"]
    fn no_key_stays_pressed_after_typing() {
        use x11rb::protocol::xproto::ConnectionExt;

        const ROUNDS: usize = 200;
        let (observer, _screen_number) =
            x11rb::rust_connection::RustConnection::connect(None).unwrap();
        let session_state = std::sync::Arc::new(std::sync::Mutex::new(
            crate::app::state::SessionState::Typing,
        ));

        for round in 0..ROUNDS {
            type_text_hardware("a ", 0, 1, &session_state).unwrap();
            let pressed_keys = observer.query_keymap().unwrap().reply().unwrap().keys;
            assert_eq!(pressed_keys, [0; 32], "key still pressed in round {round}");
        }
    }
}
