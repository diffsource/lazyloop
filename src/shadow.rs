//! Weicher Schatten als klickdurchlässiges Fenster direkt hinter dem Hauptfenster.
//! Unter dem Hauptfenster bleibt er ausgespart, sonst würde das Glas dunkler.

use std::ffi::c_void;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Shadow {
    hwnd: HWND,
    /// Breite, Höhe, Radius und Skalierung des zuletzt gerechneten Bildes.
    made: Option<(i32, i32, f32, f32)>,
    shown: bool,
}

impl Shadow {
    pub fn new() -> Result<Shadow> {
        Ok(Shadow { hwnd: layered_window(w!("LazyLoopSchatten"), WINDOW_EX_STYLE(0))?, made: None, shown: false })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Bei jeder Änderung von Lage, Größe oder Reihenfolge des Hauptfensters aufrufen (WM_WINDOWPOSCHANGED).
    /// Ist es unsichtbar, minimiert oder maximiert, verschwindet der Schatten von selbst.
    pub fn follow(&mut self, main: HWND, radius: f32, scale: f32) {
        let mut r = RECT::default();
        unsafe {
            if !IsWindowVisible(main).as_bool()
                || IsIconic(main).as_bool()
                || IsZoomed(main).as_bool()
                || GetWindowRect(main, &mut r).is_err()
            {
                return self.hide();
            }
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return self.hide();
        }
        let m = margin(scale);
        let (x, y) = (r.left - m, r.top - m);
        let want = Some((w, h, radius, scale));
        if self.made != want {
            let px = render(w, h, radius * scale, scale);
            if !paint_layered(self.hwnd, x, y, w + 2 * m, h + 2 * m, &px, 255) {
                return self.hide();
            }
            self.made = want;
        }
        let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        // Einfügen hinter `main`: Der Schatten liegt immer unmittelbar darunter.
        unsafe {
            let _ = SetWindowPos(self.hwnd, main, x, y, 0, 0, flags);
        }
        self.shown = true;
    }

    pub fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

impl Drop for Shadow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Platz rundherum in Pixeln.
fn margin(scale: f32) -> i32 {
    (76.0 * scale).ceil() as i32
}

/// Schattenbild als vormultipliziertes BGRA (schwarz, also zählt nur Alpha).
fn render(w: i32, h: i32, radius: f32, scale: f32) -> Vec<u8> {
    let m = margin(scale);
    let (tw, th) = ((w + 2 * m) as usize, (h + 2 * m) as usize);
    let radius = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
    // Abstand zum Rand des runden Rechtecks, innen negativ.
    let dist = |x: f32, y: f32| {
        let (qx, qy) = (x.abs() - hw + radius, y.abs() - hh + radius);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
    };
    // Weit und weich für die Höhe, eng und dunkel für den Kontakt.
    let layers = [(23.0 * scale, 13.0 * scale, 0.36f32), (5.0 * scale, 2.0 * scale, 0.20)];
    let mut px = vec![0u8; tw * th * 4];
    for ty in 0..th {
        let y = ty as f32 + 0.5 - m as f32 - hh;
        let row = &mut px[ty * tw * 4..][..tw * 4];
        // Links und rechts sind gleich.
        for tx in 0..tw.div_ceil(2) {
            let x = tx as f32 + 0.5 - m as f32 - hw;
            let edge = dist(x, y);
            if edge < -0.5 {
                // Ab hier liegt die ganze Zeile unter dem Fenster.
                break;
            }
            let clear: f32 = layers.iter().map(|&(s, dy, a)| 1.0 - a * falloff(dist(x, y - dy) / s)).product();
            // Haarlinie trennt das Fenster von einem gleich hellen Hintergrund.
            let line = (1.0 - (edge - 0.5).abs()).clamp(0.0, 1.0) * 0.18;
            let a = (1.0 - clear * (1.0 - line)) * (edge + 0.5).clamp(0.0, 1.0);
            let v = (a * 255.0 + dither(tx, ty)) as u8;
            row[tx * 4 + 3] = v;
            row[(tw - 1 - tx) * 4 + 3] = v;
        }
    }
    px
}

/// Anteil einer Gauß-Unschärfe jenseits von d Standardabweichungen (Abramowitz und Stegun 7.1.25).
fn falloff(d: f32) -> f32 {
    let x = d.abs() / std::f32::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.47047 * x);
    let e = 0.5 * t * (0.3480242 + t * (-0.0958798 + t * 0.7478556)) * (-x * x).exp();
    // Am Rand des Bildes sicher auf null auslaufen lassen.
    if d < 0.0 { 1.0 - e } else { (e - 0.0015).max(0.0) }
}

/// Feines Muster gegen sichtbare Stufen im weichen Verlauf.
fn dither(x: usize, y: usize) -> f32 {
    const M: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    M[(y & 3) * 4 + (x & 3)] / 16.0
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, w, l)
}

/// Unsichtbares, klickdurchlässiges Fenster, dessen Bild `paint_layered` liefert.
pub(crate) fn layered_window(class: PCWSTR, extra: WINDOW_EX_STYLE) -> Result<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: class, ..Default::default() };
        // Beim zweiten Mal gibt es die Klasse schon, das ist in Ordnung.
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | extra,
            class,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            inst,
            None,
        )
    }
}

/// Bild (vormultipliziertes BGRA) samt Lage und Größe setzen.
pub(crate) fn paint_layered(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, px: &[u8], alpha: u8) -> bool {
    if w <= 0 || h <= 0 || px.len() < w as usize * h as usize * 4 {
        return false;
    }
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let mut ok = false;
        if let Ok(bmp) = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, w as usize * h as usize * 4);
            let old = SelectObject(dc, bmp);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            ok = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: w, cy: h }),
                dc,
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok();
            SelectObject(dc, old);
            let _ = DeleteObject(bmp);
        }
        let _ = DeleteDC(dc);
        ok
    }
}

/// Nur die Gesamtdeckkraft ändern, das Bild bleibt.
pub(crate) fn fade_layered(hwnd: HWND, alpha: u8) {
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = UpdateLayeredWindow(hwnd, None, None, None, None, None, COLORREF(0), Some(&blend), ULW_ALPHA);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hole_is_clear_and_border_fades_out() {
        for scale in [1.0, 1.5, 2.0] {
            let (w, h, m) = (400, 260, margin(scale));
            let px = render(w, h, 26.0 * scale, scale);
            let tw = (w + 2 * m) as usize;
            let a = |x: i32, y: i32| px[(y as usize * tw + x as usize) * 4 + 3];
            // Unter dem Fenster völlig frei, auch dicht am Rand.
            for (x, y) in [(m + w / 2, m + h / 2), (m + 1, m + h / 2), (m + w / 2, m + 1), (m + w - 2, m + h / 2)] {
                assert_eq!(a(x, y), 0);
            }
            // Direkt daneben sichtbar, unten kräftiger als oben, in der Ecke des Fensters ebenfalls Schatten.
            assert!(a(m + w / 2, m + h + 2) > a(m + w / 2, m - 3));
            assert!(a(m + w / 2, m + h + 2) > 50 && a(m, m) > 5, "{} {}", a(m + w / 2, m + h + 2), a(m, m));
            // Außen herum bis auf null, sonst sähe man eine Kante.
            for x in 0..tw as i32 {
                assert!(a(x, 0) <= 1 && a(x, h + 2 * m - 1) <= 1, "Rand bei {x}: {} {}", a(x, 0), a(x, h + 2 * m - 1));
            }
            for y in 0..h + 2 * m {
                assert!(a(0, y) <= 1);
                assert_eq!(a(0, y), a(tw as i32 - 1, y));
            }
        }
        // Winzige Fenster dürfen nicht abstürzen.
        render(1, 1, 40.0, 1.0);
        render(3, 200, 40.0, 1.5);
    }

    /// Fenster, das nie gezeigt wird: Bild setzen, verblassen, falsche Maße ablehnen.
    #[test]
    fn layered_picture_on_hidden_window() {
        let hwnd = layered_window(w!("LazyLoopSchattenTest"), WINDOW_EX_STYLE(0)).unwrap();
        let px = render(120, 80, 20.0, 1.0);
        let (w, h) = (120 + 2 * margin(1.0), 80 + 2 * margin(1.0));
        assert!(paint_layered(hwnd, 0, 0, w, h, &px, 255));
        assert!(!paint_layered(hwnd, 0, 0, w, h + 1, &px, 255) && !paint_layered(hwnd, 0, 0, 0, 0, &px, 255));
        fade_layered(hwnd, 90);
        let mut s = Shadow::new().unwrap();
        // Hauptfenster unsichtbar oder ungültig: Der Schatten bleibt weg.
        s.follow(hwnd, 20.0, 1.0);
        s.follow(HWND::default(), 20.0, 1.0);
        assert!(!unsafe { IsWindowVisible(s.hwnd()) }.as_bool());
        unsafe { DestroyWindow(hwnd).unwrap() };
    }
}
