// SDL keycodes use Unicode for printable keys and the scancode mask for special keys.
const SC: i32 = 1 << 30;
fn shifted(c: u8) -> u8 {
    let plain = b"`1234567890-=[]\\;',./";
    let upper = b"~!@#$%^&*()_+{}|:\"<>?";
    plain
        .iter()
        .position(|&v| v == c)
        .map_or(c.to_ascii_uppercase(), |i| upper[i])
}
pub fn encode(key: i32, mods: u16, app: bool, extended: bool) -> Option<Vec<u8>> {
    let shift = mods & 3 != 0;
    let alt = mods & 0x300 != 0;
    let ctrl = mods & 0xc0 != 0;
    // AltGr belongs to the platform text input method.
    if mods & 0x4000 != 0 || (mods & 0x200 != 0 && ctrl && key < SC) {
        return None;
    }
    let m = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let scan = key - SC;
    let final_byte = match scan {
        79 => b'C',
        80 => b'D',
        81 => b'B',
        82 => b'A',
        74 => b'H',
        77 => b'F',
        58..=61 => b'P' + (scan - 58) as u8,
        _ => 0,
    };
    if final_byte != 0 && !(scan == 60 && extended) {
        if m == 1 {
            return Some(vec![
                27,
                if app || scan < 62 { b'O' } else { b'[' },
                final_byte,
            ]);
        }
        return Some(vec![27, b'[', b'1', b';', b'0' + m, final_byte]);
    }
    let number = match scan {
        60 => 13,
        73 => 2,
        75 => 5,
        78 => 6,
        62..=69 => [15, 17, 18, 19, 20, 21, 23, 24][(scan - 62) as usize],
        _ if key == 127 => 3,
        _ => 0,
    };
    if number != 0 {
        return Some(
            if m == 1 {
                format!("\x1b[{number}~")
            } else {
                format!("\x1b[{number};{m}~")
            }
            .into_bytes(),
        );
    }
    let ch = if scan == 88 {
        13
    } else {
        u8::try_from(key).ok()?
    };
    if !matches!(ch, 8 | 9 | 13 | 27 | 32..=126) {
        return None;
    }
    if extended && (ch == 27 || ctrl || alt || (shift && ch < 32)) {
        let code = if ch == 8 { 127 } else { ch };
        return Some(
            if m == 1 {
                format!("\x1b[{code}u")
            } else {
                format!("\x1b[{code};{m}u")
            }
            .into_bytes(),
        );
    }
    if ch == 9 && shift && !ctrl {
        return Some(if alt {
            b"\x1b\x1b[Z".to_vec()
        } else {
            b"\x1b[Z".to_vec()
        });
    }
    let shifted = if shift { shifted(ch) } else { ch };
    let code = match ch {
        8 if ctrl => 8,
        8 => 127,
        9 | 13 | 27 => ch,
        _ if ctrl => match shifted {
            b' ' | b'@' | b'2' => 0,
            b'a'..=b'z' | b'A'..=b'Z' | b'['..=b'_' => shifted & 31,
            b'3'..=b'7' => shifted - b'3' + 27,
            b'?' | b'8' => 127,
            b'/' => 31,
            _ => return None,
        },
        _ if alt => shifted,
        _ => return None,
    };
    Some(if alt { vec![27, code] } else { vec![code] })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zellij() {
        for (sc, end) in [(79, 'C'), (80, 'D'), (81, 'B'), (82, 'A')] {
            assert_eq!(
                encode(SC + sc, 256, true, false).unwrap(),
                format!("\x1b[1;3{end}").as_bytes()
            );
        }
        for k in b"cfni ohjkl=-[]p" {
            assert_eq!(encode(*k as i32, 256, false, false).unwrap(), [27, *k])
        }
        assert_eq!(encode(112, 257, false, false).unwrap(), b"\x1bP");
        assert_eq!(encode(112, 257, false, true).unwrap(), b"\x1b[112;4u");
        assert_eq!(encode(61, 257, false, false).unwrap(), b"\x1b+");
    }
    #[test]
    fn modifiers() {
        assert_eq!(encode(SC + 80, 0, true, false).unwrap(), b"\x1bOD");
        assert_eq!(encode(SC + 80, 65, false, false).unwrap(), b"\x1b[1;6D");
        assert_eq!(encode(SC + 69, 64, false, false).unwrap(), b"\x1b[24;5~");
        assert_eq!(encode(9, 1, false, false).unwrap(), b"\x1b[Z");
        assert_eq!(encode(99, 64, false, false).unwrap(), [3]);
        assert_eq!(encode(32, 64, false, false).unwrap(), [0]);
        assert!(encode(99, 0, false, false).is_none());
        assert!(encode(101, 0x4240, false, false).is_none());
    }
}
