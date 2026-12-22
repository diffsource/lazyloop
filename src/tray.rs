//! Symbol im Infobereich neben der Uhr, dazu die zur Laufzeit gezeichneten Symbole.

use crate::logo::{self, Sign};
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Idle,
    Record,
    Play,
}

impl State {
    fn sign(self) -> Sign {
        match self {
            State::Idle => Sign::Idle,
            State::Record => Sign::Record,
            State::Play => Sign::Play,
        }
    }
}

pub struct Tray {
    hwnd: HWND,
    msg: u32,
    size: u32,
    /// Je Zustand ein Symbol, gezeichnet beim ersten Gebrauch.
    icons: [Option<HICON>; 3],
    state: State,
    tip: String,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, msg: u32, dpi: u32) -> Tray {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16) as u32;
        Tray { hwnd, msg, size, icons: [None; 3], state: State::Idle, tip: "LazyLoop".into(), added: false }
    }

    pub fn added(&self) -> bool {
        self.added
    }

    fn data(&mut self) -> NOTIFYICONDATAW {
        let icon = *self.icons[self.state as usize].get_or_insert_with(|| draw_icon(self.size, self.state.sign()));
        let mut d = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: self.msg,
            hIcon: icon,
            ..Default::default()
        };
        fill(&mut d.szTip, &self.tip);
        d
    }

    /// Anmelden, auch nach einem Neustart des Explorers. false: später noch einmal versuchen.
    pub fn add(&mut self) -> bool {
        let mut d = self.data();
        unsafe {
            // Ein Rest von vorher würde das Anmelden verhindern.
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            self.added = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            if self.added {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
        self.added
    }

    pub fn set(&mut self, state: State, tip: &str) {
        if (self.state, self.tip.as_str()) == (state, tip) {
            return;
        }
        (self.state, self.tip) = (state, tip.into());
        if self.added {
            let d = self.data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
            }
        }
    }

    /// Kurze Benachrichtigung von Windows.
    pub fn notify(&mut self, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut d = self.data();
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        fill(&mut d.szInfoTitle, title);
        fill(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&mut self) {
        if std::mem::take(&mut self.added) {
            let d = self.data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        for i in self.icons.into_iter().flatten() {
            unsafe {
                let _ = DestroyIcon(i);
            }
        }
    }
}

/// Text mit Abschluss in ein festes Feld, zu Langes wird abgeschnitten.
fn fill(to: &mut [u16], s: &str) {
    let mut n = 0;
    for c in s.chars() {
        let mut b = [0; 2];
        let u = c.encode_utf16(&mut b);
        if n + u.len() >= to.len() {
            break;
        }
        to[n..n + u.len()].copy_from_slice(u);
        n += u.len();
    }
    to[n..].fill(0);
}

/// Windows erwartet bei Symbolen Farben, die nicht mit Alpha vormultipliziert sind.
fn straight(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            p[..3].iter_mut().for_each(|c| *c = (*c as u32 * 255 / a).min(255) as u8);
        }
    }
}

/// Programmsymbol aus der exe, notfalls frisch gezeichnet.
pub fn app_icon(size: u32) -> HICON {
    unsafe {
        let me: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        // Nummer 1 legt build.rs fest.
        let i = LoadImageW(me, PCWSTR(1 as _), IMAGE_ICON, size as i32, size as i32, LR_DEFAULTCOLOR);
        i.map_or_else(|_| draw_icon(size, Sign::App), |h| HICON(h.0))
    }
}

pub fn draw_icon(size: u32, sign: Sign) -> HICON {
    let mut px = logo::bitmap(size, sign);
    straight(&mut px);
    let n = size as i32;
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n,
                biHeight: -n,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return HICON::default() };
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len().min((size * size * 4) as usize));
        // Die Maske zählt bei 32 Bit nicht, muss aber da sein.
        let mask = CreateBitmap(n, n, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_at_whole_characters() {
        let mut b = [7u16; 6];
        fill(&mut b, "Grüße!");
        assert_eq!(String::from_utf16_lossy(&b), "Grüße\0");
        let mut b = [7u16; 4];
        fill(&mut b, "ab😀");
        assert_eq!(b, [97, 98, 0, 0]);
    }

    #[test]
    fn colors_lose_their_alpha_factor() {
        let mut px = [50, 25, 0, 128, 9, 9, 9, 0, 1, 2, 3, 255];
        straight(&mut px);
        assert_eq!(px, [99, 49, 0, 128, 9, 9, 9, 0, 1, 2, 3, 255]);
    }

    #[test]
    fn icon_can_be_made() {
        for i in [draw_icon(16, Sign::Record), app_icon(32)] {
            assert!(!i.is_invalid());
            unsafe { DestroyIcon(i).unwrap() };
        }
    }
}
