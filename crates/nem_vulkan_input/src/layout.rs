//! A minimal built-in **US-QWERTY** layout: evdev key code → character.
//!
//! This is intentionally dependency-free (no `libxkbcommon`) and therefore
//! US-only, with no AltGr / dead-key / IME support. Caps Lock affects letters
//! only; Shift affects everything.

use evdev::KeyCode;

/// The printable character produced by `code` under the US layout, or `None` for
/// keys that don't produce text (function keys, modifiers, navigation, …).
pub(crate) fn us_char(code: KeyCode, shift: bool, caps: bool) -> Option<char> {
    if let Some((lower, upper)) = letter(code) {
        // For letters, Caps Lock and Shift combine.
        return Some(if shift ^ caps { upper } else { lower });
    }
    if let Some((base, shifted)) = symbol(code) {
        // For everything else, only Shift matters.
        return Some(if shift { shifted } else { base });
    }
    match code {
        KeyCode::KEY_SPACE => Some(' '),
        _ => None,
    }
}

/// `(lowercase, uppercase)` for the letter keys.
fn letter(code: KeyCode) -> Option<(char, char)> {
    Some(match code {
        KeyCode::KEY_A => ('a', 'A'),
        KeyCode::KEY_B => ('b', 'B'),
        KeyCode::KEY_C => ('c', 'C'),
        KeyCode::KEY_D => ('d', 'D'),
        KeyCode::KEY_E => ('e', 'E'),
        KeyCode::KEY_F => ('f', 'F'),
        KeyCode::KEY_G => ('g', 'G'),
        KeyCode::KEY_H => ('h', 'H'),
        KeyCode::KEY_I => ('i', 'I'),
        KeyCode::KEY_J => ('j', 'J'),
        KeyCode::KEY_K => ('k', 'K'),
        KeyCode::KEY_L => ('l', 'L'),
        KeyCode::KEY_M => ('m', 'M'),
        KeyCode::KEY_N => ('n', 'N'),
        KeyCode::KEY_O => ('o', 'O'),
        KeyCode::KEY_P => ('p', 'P'),
        KeyCode::KEY_Q => ('q', 'Q'),
        KeyCode::KEY_R => ('r', 'R'),
        KeyCode::KEY_S => ('s', 'S'),
        KeyCode::KEY_T => ('t', 'T'),
        KeyCode::KEY_U => ('u', 'U'),
        KeyCode::KEY_V => ('v', 'V'),
        KeyCode::KEY_W => ('w', 'W'),
        KeyCode::KEY_X => ('x', 'X'),
        KeyCode::KEY_Y => ('y', 'Y'),
        KeyCode::KEY_Z => ('z', 'Z'),
        _ => return None,
    })
}

/// `(unshifted, shifted)` for the digit/punctuation keys.
fn symbol(code: KeyCode) -> Option<(char, char)> {
    Some(match code {
        KeyCode::KEY_1 => ('1', '!'),
        KeyCode::KEY_2 => ('2', '@'),
        KeyCode::KEY_3 => ('3', '#'),
        KeyCode::KEY_4 => ('4', '$'),
        KeyCode::KEY_5 => ('5', '%'),
        KeyCode::KEY_6 => ('6', '^'),
        KeyCode::KEY_7 => ('7', '&'),
        KeyCode::KEY_8 => ('8', '*'),
        KeyCode::KEY_9 => ('9', '('),
        KeyCode::KEY_0 => ('0', ')'),
        KeyCode::KEY_MINUS => ('-', '_'),
        KeyCode::KEY_EQUAL => ('=', '+'),
        KeyCode::KEY_LEFTBRACE => ('[', '{'),
        KeyCode::KEY_RIGHTBRACE => (']', '}'),
        KeyCode::KEY_BACKSLASH => ('\\', '|'),
        KeyCode::KEY_SEMICOLON => (';', ':'),
        KeyCode::KEY_APOSTROPHE => ('\'', '"'),
        KeyCode::KEY_GRAVE => ('`', '~'),
        KeyCode::KEY_COMMA => (',', '<'),
        KeyCode::KEY_DOT => ('.', '>'),
        KeyCode::KEY_SLASH => ('/', '?'),
        _ => return None,
    })
}
