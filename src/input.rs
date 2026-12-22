//! Maus und Tastatur ansteuern (SendInput) und Tasten lesbar benennen.

use crate::lang::tr;
use crate::model::{Area, Button, Key, Mods};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Markiert unsere eigenen Eingaben, damit der Recorder sie nicht mitschneidet.
pub const MAGIC: usize = 0x4E4F_434D;

pub const VK_SHIFT_L: u16 = 0xA0;
pub const VK_CTRL_L: u16 = 0xA2;
pub const VK_ALT_L: u16 = 0xA4;
pub const VK_ALT_R: u16 = 0xA5;
pub const VK_WIN_L: u16 = 0x5B;

pub fn virtual_screen() -> Area {
    unsafe {
        Area {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// In Tests kommt nie etwas am echten PC an, egal welcher Host benutzt wird.
#[cfg(test)]
fn send(_: &[INPUT]) -> bool {
    true
}

#[cfg(not(test))]
fn send(inputs: &[INPUT]) -> bool {
    unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) as usize == inputs.len() }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: MAGIC },
        },
    }
}

pub fn move_to(x: i32, y: i32) {
    let v = virtual_screen();
    // Windows rechnet floor(n * breite / 65536), deshalb hier aufrunden.
    let norm = |p: i32, o: i32, s: i32| -> i32 {
        let s = s.max(1) as i64;
        let p = ((p - o) as i64).clamp(0, s - 1);
        ((p * 65536 + s - 1) / s) as i32
    };
    send(&[mouse(
        norm(x, v.x, v.w),
        norm(y, v.y, v.h),
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )]);
}

/// Relative Bewegung in rohen Mauszählern, für Spiele mit festgehaltenem Zeiger.
pub fn look(dx: i32, dy: i32) {
    send(&[mouse(dx, dy, 0, MOUSEEVENTF_MOVE)]);
}

/// Spiele verstecken den Zeiger, solange die Maus die Kamera steuert.
pub fn cursor_hidden() -> bool {
    let mut c = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut c).is_ok() && (c.flags.0 == 0 || (c.flags == CURSOR_SHOWING && c.hCursor.is_invalid())) }
}

pub fn button(b: Button, down: bool) {
    let (flag, data) = match (b, down) {
        (Button::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (Button::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (Button::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (Button::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (Button::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (Button::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (Button::X1, true) => (MOUSEEVENTF_XDOWN, 1),
        (Button::X1, false) => (MOUSEEVENTF_XUP, 1),
        (Button::X2, true) => (MOUSEEVENTF_XDOWN, 2),
        (Button::X2, false) => (MOUSEEVENTF_XUP, 2),
    };
    send(&[mouse(0, 0, data, flag)]);
}

pub fn wheel(notch: i32, horizontal: bool) {
    let f = if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL };
    send(&[mouse(0, 0, notch * 120, f)]);
}

fn kbd(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MAGIC },
        },
    }
}

/// Scancodes statt reiner VK-Codes, weil viele Spiele nur Scancodes lesen.
pub fn key(k: Key, down: bool) {
    let mut f = KEYBD_EVENT_FLAGS(0);
    if k.ext {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        f |= KEYEVENTF_KEYUP;
    }
    // Pause und Medientasten haben keinen brauchbaren Scancode.
    if k.scan != 0 && k.vk != 0x13 && !(0xA6..=0xB7).contains(&k.vk) {
        send(&[kbd(0, k.scan, f | KEYEVENTF_SCANCODE)]);
    } else {
        send(&[kbd(k.vk, k.scan, f)]);
    }
}

pub fn key_from_vk(vk: u16) -> Key {
    let full = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
    let always_ext = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B..=0x5D | 0xA3 | 0xA5 | 0x6F | 0x90);
    Key { vk, scan: (full & 0xff) as u16, ext: always_ext || (full >> 8) == 0xE0 }
}

pub fn mod_keys(m: Mods) -> Vec<Key> {
    [(m.ctrl, VK_CTRL_L), (m.alt, VK_ALT_L), (m.shift, VK_SHIFT_L), (m.win, VK_WIN_L)]
        .into_iter()
        .filter(|x| x.0)
        .map(|x| key_from_vk(x.1))
        .collect()
}

/// Wie ein Zeichen getippt wird: echte Taste, wenn das Layout sie hat, sonst als Unicode.
pub enum CharKey {
    Key(Key, Mods),
    Unicode,
}

pub fn char_key(c: char) -> CharKey {
    let mut buf = [0u16; 2];
    let u = c.encode_utf16(&mut buf);
    if u.len() != 1 {
        return CharKey::Unicode;
    }
    let r = unsafe { VkKeyScanW(u[0]) };
    let (vk, st) = ((r & 0xff) as u16, (r >> 8) as u8);
    if r == -1 || st & !7 != 0 {
        return CharKey::Unicode;
    }
    // Tottasten wie ^ und ´ würden auf den nächsten Buchstaben warten.
    if unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_CHAR) } & 0x8000_0000 != 0 {
        return CharKey::Unicode;
    }
    // AltGr-Zeichen und eingeschaltete Feststelltaste sind als Unicode zuverlässiger.
    if st & 6 != 0 || (caps_on() && c.is_alphabetic()) {
        return CharKey::Unicode;
    }
    CharKey::Key(key_from_vk(vk), Mods { shift: st & 1 != 0, ..Default::default() })
}

pub fn unicode(c: char) {
    let mut buf = [0u16; 2];
    for &mut u in c.encode_utf16(&mut buf) {
        send(&[kbd(0, u, KEYEVENTF_UNICODE), kbd(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
    }
}

pub fn caps_on() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

/// Zeichen, das eine Taste mit dem aktuellen Layout erzeugt.
pub fn to_char(k: Key, shift: bool, altgr: bool, caps: bool) -> Option<char> {
    let mut st = [0u8; 256];
    if shift {
        st[0x10] = 0x80;
        st[0xA0] = 0x80;
    }
    if altgr {
        st[0x11] = 0x80;
        st[0x12] = 0x80;
    }
    if caps {
        st[0x14] = 1;
    }
    let mut buf = [0u16; 8];
    // Bit 2: Tastaturzustand des Systems nicht verändern.
    let n = unsafe { ToUnicode(k.vk as u32, k.scan as u32, Some(&st), &mut buf, 4) };
    if n != 1 {
        return None;
    }
    char::from_u32(buf[0] as u32).filter(|c| !c.is_control())
}

pub fn is_modifier(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

pub fn key_name(k: Key) -> String {
    let fixed = match k.vk {
        0x08 => tr("Rücktaste"),
        0x09 => tr("Tab"),
        0x0D => tr("Enter"),
        0x10 | 0xA0 => tr("Umschalt"),
        0xA1 => tr("Umschalt rechts"),
        0x11 | 0xA2 => tr("Strg"),
        0xA3 => tr("Strg rechts"),
        0x12 | 0xA4 => tr("Alt"),
        0xA5 => tr("AltGr"),
        0x13 => tr("Pause##Taste"),
        0x14 => tr("Feststell"),
        0x1B => tr("Esc"),
        0x20 => tr("Leertaste"),
        0x21 => tr("Bild auf"),
        0x22 => tr("Bild ab"),
        0x23 => tr("Ende##Taste"),
        0x24 => tr("Pos1"),
        0x25 => tr("Pfeil links"),
        0x26 => tr("Pfeil hoch"),
        0x27 => tr("Pfeil rechts"),
        0x28 => tr("Pfeil runter"),
        0x2C => tr("Druck##Taste"),
        0x2D => tr("Einfg"),
        0x2E => tr("Entf"),
        0x5B | 0x5C => tr("Windows"),
        0x5D => tr("Menü"),
        0xAD => tr("Stumm"),
        0xAE => tr("Leiser"),
        0xAF => tr("Lauter"),
        0xB0 => tr("Nächster Titel"),
        0xB1 => tr("Voriger Titel"),
        0xB2 => tr("Medien Stopp"),
        0xB3 => tr("Wiedergabe##Medientaste"),
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    if (0x70..=0x87).contains(&k.vk) {
        return format!("F{}", k.vk - 0x6F);
    }
    if (0x60..=0x69).contains(&k.vk) {
        return tf!("Num {}", k.vk - 0x60);
    }
    if let Some(c) = to_char(k, false, false, false) {
        return if c == 'ß' { "ß".into() } else { c.to_uppercase().to_string() };
    }
    let mut buf = [0u16; 64];
    let l = ((k.scan as i32) << 16) | if k.ext { 1 << 24 } else { 0 };
    let n = unsafe { GetKeyNameTextW(l, &mut buf) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        tf!("Taste {}", k.vk)
    }
}

pub fn combo_name(k: Key, m: Mods) -> String {
    let mut parts: Vec<String> = vec![];
    for (on, n) in [(m.ctrl, tr("Strg")), (m.alt, tr("Alt")), (m.shift, tr("Umschalt")), (m.win, tr("Windows"))] {
        if on {
            parts.push(n.into());
        }
    }
    parts.push(key_name(k));
    parts.join(" + ")
}
