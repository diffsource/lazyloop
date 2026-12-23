//! Bereich, Punkt oder Farbe auf einem eingefrorenen Bildschirmfoto wählen, dazu der grüne Rahmen "hier ist es".
//! Alles in physischen Pixeln, über alle Monitore hinweg.

use crate::gfx::*;
use crate::input;
use crate::lang::tr;
use crate::model::Area;
use crate::shadow::{fade_layered, layered_window, paint_layered};
use crate::vision::{self, Frame};
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Kleinere Ausschnitte lassen sich nicht zuverlässig wiederfinden.
const MIN: i32 = 6;

/// Bereich aufziehen. Liefert ihn in Bildschirmkoordinaten samt Ausschnitt aus dem eingefrorenen Bild.
/// Das eigene Fenster vorher ausblenden, sonst ist es mit auf dem Foto.
pub fn pick_rect(hint: &str) -> Option<(Area, Frame)> {
    let (v, done) = run(Mode::Rect, hint)?;
    let Done::Rect(a) = done else { return None };
    let f = v.frame.crop(a)?;
    Some((a, f))
}

pub fn pick_point(hint: &str) -> Option<(i32, i32)> {
    let (_, done) = run(Mode::Point, hint)?;
    let Done::Point(x, y) = done else { return None };
    Some((x, y))
}

/// Punkt samt Farbe (RGB), gemittelt über 3 × 3 Pixel.
pub fn pick_color(hint: &str) -> Option<((i32, i32), [u8; 3])> {
    let (v, done) = run(Mode::Color, hint)?;
    let Done::Point(x, y) = done else { return None };
    Some(((x, y), mean3(&v.frame, x - v.frame.x, y - v.frame.y)))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Rect,
    Point,
    Color,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Done {
    Rect(Area),
    Point(i32, i32),
}

pub(crate) struct Monitor {
    pub r: R,
    pub scale: f32,
}

/// Zustand der Auswahl, Koordinaten relativ zur linken oberen Ecke des Fotos.
struct View {
    mode: Mode,
    hint: String,
    frame: Frame,
    monitors: Vec<Monitor>,
    mouse: (i32, i32),
    start: Option<(i32, i32)>,
    /// Zuletzt war der Bereich zu klein.
    small: Option<Instant>,
}

impl View {
    fn monitor(&self) -> (R, f32) {
        let (x, y) = (self.mouse.0 as f32, self.mouse.1 as f32);
        let m = self.monitors.iter().find(|m| m.r.contains(x, y)).or(self.monitors.first());
        m.map_or((R::new(0.0, 0.0, self.frame.w as f32, self.frame.h as f32), 1.0), |m| (m.r, m.scale))
    }

    fn clamp(&self, x: i32, y: i32) -> (i32, i32) {
        (x.clamp(0, self.frame.w as i32 - 1), y.clamp(0, self.frame.h as i32 - 1))
    }

    /// Aufgezogener Bereich, beide Eckpixel gehören dazu.
    fn selection(&self) -> Option<Area> {
        let (a, b) = (self.start?, self.mouse);
        let (x, y) = (a.0.min(b.0), a.1.min(b.1));
        Some(Area { x, y, w: (a.0 - b.0).abs() + 1, h: (a.1 - b.1).abs() + 1 })
    }

    fn down(&mut self, x: i32, y: i32) {
        self.mouse = self.clamp(x, y);
        self.small = None;
        if self.mode == Mode::Rect {
            self.start = Some(self.mouse);
        }
    }

    fn up(&mut self, x: i32, y: i32) -> Option<Done> {
        self.mouse = self.clamp(x, y);
        let (ox, oy) = (self.frame.x, self.frame.y);
        if self.mode != Mode::Rect {
            return Some(Done::Point(self.mouse.0 + ox, self.mouse.1 + oy));
        }
        let a = self.selection();
        self.start = None;
        let a = a?;
        if a.w < MIN || a.h < MIN {
            self.small = Some(Instant::now());
            return None;
        }
        Some(Done::Rect(Area { x: a.x + ox, y: a.y + oy, ..a }))
    }
}

/// Mittlere Farbe von 3 × 3 Pixeln, am Bildrand entsprechend weniger.
fn mean3(f: &Frame, x: i32, y: i32) -> [u8; 3] {
    let (mut sum, mut n) = ([0u32; 3], 0);
    for yy in y - 1..=y + 1 {
        for xx in x - 1..=x + 1 {
            if xx >= 0 && yy >= 0 && (xx as usize) < f.w && (yy as usize) < f.h {
                let i = (yy as usize * f.w + xx as usize) * 4;
                if let Some(p) = f.px.get(i..i + 3) {
                    sum = [sum[0] + p[2] as u32, sum[1] + p[1] as u32, sum[2] + p[0] as u32];
                    n += 1;
                }
            }
        }
    }
    sum.map(|s| ((s + n / 2) / n.max(1)) as u8)
}

// ---- Zeichnen (auch ohne Fenster prüfbar) ----

fn paint(g: &mut Gfx, pic: &Pic, v: &View) {
    let all = R::new(0.0, 0.0, v.frame.w as f32, v.frame.h as f32);
    let (mon, k) = v.monitor();
    let (mx, my) = (v.mouse.0 as f32, v.mouse.1 as f32);
    g.pic(pic, all, all, 0.0, true);
    if v.mode == Mode::Rect {
        g.fill(all, 0.0, C::BLACK.a(0.42));
        if let Some(a) = v.selection() {
            let s = R::new(a.x as f32, a.y as f32, a.w as f32, a.h as f32);
            g.pic(pic, s, s, 0.0, true);
            g.stroke(s.inset(-2.0), 0.0, 1.0, C::BLACK.a(0.35));
            g.stroke(s.inset(-1.0), 0.0, 1.0, C::WHITE);
            size_label(g, s, &format!("{} × {}", a.w, a.h), mon, k);
        } else {
            cross(g, mx, my, mon, C::WHITE.a(0.45));
        }
    } else {
        g.fill(all, 0.0, C::BLACK.a(0.16));
        cross(g, mx, my, mon, C::WHITE.a(0.6));
    }
    let hint = if v.small.is_some() { tr("Zu klein, bitte einen größeren Bereich aufziehen") } else { &v.hint };
    hint_pill(g, hint, mon, k, my);
    loupe(g, pic, v, mon, k);
}

/// Feine Linien durch den Mauszeiger, nur auf dem Monitor mit der Maus.
fn cross(g: &mut Gfx, x: f32, y: f32, m: R, c: C) {
    g.fill(R::new(m.x, y, m.w, 1.0), 0.0, c);
    g.fill(R::new(x, m.y, 1.0, m.h), 0.0, c);
}

/// Dunkle Glasfläche, wie überall im Overlay.
fn plate(g: &mut Gfx, r: R, radius: f32, k: f32) {
    g.shadow(r, radius, 9.0 * k, 4.0 * k, C::BLACK.a(0.45));
    g.frost(r, radius, 14.0 * k, C::hex(0x1C1C22).a(0.66));
    g.edge(r, radius, C::WHITE.a(0.34), C::WHITE.a(0.10));
}

fn hint_pill(g: &mut Gfx, hint: &str, m: R, k: f32, my: f32) {
    let (size, esc) = (14.0 * k, tr("Esc bricht ab"));
    let gap = if hint.is_empty() { 0.0 } else { 16.0 * k };
    let we = g.measure(esc, size, 400);
    let room = (m.w - 40.0 * k - we - gap - 36.0 * k).max(0.0);
    let wh = g.measure(hint, size, 600).min(room);
    let (w, h) = ((wh + gap + we + 36.0 * k).round(), (40.0 * k).round());
    // Weicht nach unten aus, wenn die Maus oben arbeitet.
    let top = my - m.y > 170.0 * k;
    let y = if top { m.y + 28.0 * k } else { m.bottom() - 28.0 * k - h };
    let r = R::new((m.cx() - w / 2.0).round(), y.round(), w, h);
    plate(g, r, h / 2.0, k);
    let x = r.x + 18.0 * k;
    g.text(hint, R::new(x, r.y, wh + 1.0, h), size, 600, C::WHITE.a(0.95), Al::L);
    g.text(esc, R::new(x + wh + gap, r.y, we + 1.0, h), size, 400, C::WHITE.a(0.64), Al::L);
}

/// Maße unter der rechten unteren Ecke, bei Platzmangel darüber oder innen.
fn size_label(g: &mut Gfx, s: R, text: &str, m: R, k: f32) {
    let (w, h) = ((g.measure(text, 13.0 * k, 600) + 20.0 * k).round(), (26.0 * k).round());
    let x = (s.right() - w).max(m.x + 6.0 * k).min(m.right() - w - 6.0 * k);
    let below = s.bottom() + 8.0 * k;
    let above = s.y - 8.0 * k - h;
    let y = if below + h <= m.bottom() {
        below
    } else if above >= m.y {
        above
    } else {
        s.bottom() - 8.0 * k - h
    };
    let r = R::new(x.round(), y.round(), w, h);
    plate(g, r, h / 2.0, k);
    g.text(text, r, 13.0 * k, 600, C::WHITE.a(0.95), Al::C);
}

/// Lupe neben dem Mauszeiger, das Pixel unter der Spitze sitzt genau in der Mitte.
fn loupe(g: &mut Gfx, pic: &Pic, v: &View, m: R, k: f32) {
    const N: i32 = 17;
    let zoom = (8.0 * k).round().max(8.0);
    let d = N as f32 * zoom;
    let (mx, my) = v.mouse;
    let (label_h, gap, away) = ((28.0 * k).round(), 8.0 * k, 26.0 * k);
    let label = v.mode != Mode::Rect || v.start.is_none();
    let full = d + if label { gap + label_h } else { 0.0 };
    // Beim Aufziehen liegt die Lupe außerhalb des Bereichs, sonst rechts unten. Am Rand wechselt sie die Seite.
    let (mut right, mut down) = v.start.map_or((true, true), |s| (mx >= s.0, my >= s.1));
    let (fx, fy) = (mx as f32, my as f32);
    if right && fx + away + d > m.right() {
        right = false;
    } else if !right && fx - away - d < m.x {
        right = true;
    }
    if down && fy + away + full > m.bottom() {
        down = false;
    } else if !down && fy - away - full < m.y {
        down = true;
    }
    let x = (if right { fx + away } else { fx - away - d }).clamp(m.x, (m.right() - d).max(m.x));
    let y = (if down { fy + away } else { fy - away - full }).clamp(m.y, (m.bottom() - full).max(m.y));
    let r = R::new(x.round(), y.round(), d, d);
    let rad = d / 2.0;
    g.shadow(r, rad, 12.0 * k, 5.0 * k, C::BLACK.a(0.5));
    g.fill(r, rad, C::hex(0x1C1C22));
    let src = R::new((mx - N / 2) as f32, (my - N / 2) as f32, N as f32, N as f32);
    let ok = src.intersect(R::new(0.0, 0.0, v.frame.w as f32, v.frame.h as f32));
    // Außerhalb des Bildschirms bleibt die Lupe dunkel.
    g.push_clip(R::new(r.x + (ok.x - src.x) * zoom, r.y + (ok.y - src.y) * zoom, ok.w * zoom, ok.h * zoom));
    g.pic(pic, src, r, rad, true);
    g.pop_clip();
    // Fadenkreuz lässt das mittlere Pixel frei.
    let mid = R::new(r.x + (N / 2) as f32 * zoom, r.y + (N / 2) as f32 * zoom, zoom, zoom);
    let (arm, line) = ((N / 2) as f32 * zoom, C::WHITE.a(0.30));
    let ends = 3.0 * k;
    for (x, y, w, h) in [
        (r.x + ends, mid.y, arm - ends, zoom),
        (mid.right(), mid.y, arm - ends, zoom),
        (mid.x, r.y + ends, zoom, arm - ends),
        (mid.x, mid.bottom(), zoom, arm - ends),
    ] {
        g.fill(R::new(x, y, w, h), 0.0, line);
    }
    g.stroke(mid.inset(-2.0), 0.0, 1.0, C::BLACK.a(0.7));
    g.stroke(mid.inset(-1.0), 0.0, 1.0, C::WHITE);
    g.ring(r.cx(), r.cy(), rad - k, 2.0 * k, C::WHITE.a(0.95));
    g.ring(r.cx(), r.cy(), rad + 0.5, 1.0, C::BLACK.a(0.35));

    if !label {
        return;
    }
    let (size, pad, chip) = (13.0 * k, 11.0 * k, (16.0 * k).round());
    let color = (v.mode == Mode::Color).then(|| mean3(&v.frame, mx, my));
    let text = match color {
        Some([r, g, b]) => format!("#{r:02X}{g:02X}{b:02X}"),
        None => format!("{}, {}", mx + v.frame.x, my + v.frame.y),
    };
    let lead = if color.is_some() { chip + 7.0 * k } else { 0.0 };
    let tw = g.measure(&text, size, 600);
    let w = (tw + 2.0 * pad + lead).round();
    let b = R::new((r.cx() - w / 2.0).round(), (r.bottom() + gap).round(), w, label_h);
    plate(g, b, label_h / 2.0, k);
    if let Some([cr, cg, cb]) = color {
        let c = R::new(b.x + pad - 2.0 * k, (b.cy() - chip / 2.0).round(), chip, chip);
        g.fill(c, 4.0 * k, C(cr as f32 / 255.0, cg as f32 / 255.0, cb as f32 / 255.0, 1.0));
        g.stroke(c, 4.0 * k, k, C::WHITE.a(0.55));
    }
    g.text(&text, R::new(b.x + pad + lead, b.y, tw + 1.0, label_h), size, 600, C::WHITE.a(0.95), Al::L);
}

// ---- Fenster und Nachrichtenschleife ----

const LOST: u32 = WM_APP + 1;

thread_local! {
    /// Läuft gerade eine Auswahl in diesem Thread?
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // Erst wenn das Fenster den Fokus wirklich hatte, kommt diese Nachricht mit WA_INACTIVE.
        WM_ACTIVATE if w.0 & 0xffff == WA_INACTIVE as usize => {
            let _ = PostMessageW(hwnd, LOST, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        // Das Fenster liegt über mehreren Monitoren und behält seine Größe in physischen Pixeln.
        WM_DPICHANGED => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            let _ = PostMessageW(hwnd, LOST, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

/// Alles in physischen Pixeln, egal wie der Aufrufer eingestellt ist.
pub(crate) struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    pub fn physical() -> Dpi {
        Dpi(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

pub(crate) fn monitors(origin: (i32, i32)) -> Vec<Monitor> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> BOOL {
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (*(out.0 as *mut Vec<(RECT, f32)>)).push((*r, x as f32 / 96.0));
        BOOL(1)
    }
    let mut list: Vec<(RECT, f32)> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut _ as isize));
    }
    list.into_iter()
        .map(|(r, scale)| Monitor {
            r: R::new(
                (r.left - origin.0) as f32,
                (r.top - origin.1) as f32,
                (r.right - r.left) as f32,
                (r.bottom - r.top) as f32,
            ),
            scale,
        })
        .collect()
}

fn run(mode: Mode, hint: &str) -> Option<(View, Done)> {
    // Zwei Auswahlen übereinander kann es nicht geben.
    if ACTIVE.replace(true) {
        return None;
    }
    let out = run_inner(mode, hint);
    ACTIVE.set(false);
    out
}

fn run_inner(mode: Mode, hint: &str) -> Option<(View, Done)> {
    let _dpi = Dpi::physical();
    let area = input::virtual_screen();
    // Ein eben ausgeblendetes Fenster ist erst nach dem nächsten Bild wirklich weg.
    unsafe {
        let _ = DwmFlush();
        let _ = DwmFlush();
    }
    let frame = vision::capture(area)?;
    let (cx, cy) = input::cursor();
    let mut v = View {
        mode,
        hint: hint.into(),
        monitors: monitors((area.x, area.y)),
        mouse: (0, 0),
        start: None,
        small: None,
        frame,
    };
    v.mouse = v.clamp(cx - area.x, cy - area.y);

    let class = w!("LazyLoopAuswahl");
    let hwnd = unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("LazyLoop"),
            WS_POPUP,
            area.x,
            area.y,
            area.w,
            area.h,
            None,
            None,
            inst,
            None,
        )
        .ok()?
    };
    let done = Gfx::flat(hwnd, area.w as u32, area.h as u32, 1.0).ok().and_then(|g| message_loop(hwnd, g, &mut v));
    unsafe {
        let _ = ReleaseCapture();
        let _ = DestroyWindow(hwnd);
    }
    done.map(|d| (v, d))
}

/// Holt nur Nachrichten dieses Fensters ab. Die des Hauptfensters warten, bis die Auswahl vorbei ist,
/// der Aufrufer wird also nicht mittendrin erneut betreten.
fn message_loop(hwnd: HWND, mut g: Gfx, v: &mut View) -> Option<Done> {
    let pic = g.upload(&v.frame)?;
    let mut draw = |v: &View| {
        g.begin();
        paint(&mut g, &pic, v);
        g.end().is_ok()
    };
    if !draw(v) {
        return None;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
    }
    let mut msg = MSG::default();
    let (mut dirty, mut pressed) = (true, false);
    loop {
        // Erst alles Wartende abholen, dann einmal zeichnen: schnelle Mausbewegung staut sich nicht.
        let have = unsafe {
            if dirty {
                PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE).as_bool()
            } else {
                GetMessageW(&mut msg, hwnd, 0, 0).0 > 0
            }
        };
        if msg.message == WM_QUIT {
            unsafe { PostQuitMessage(msg.wParam.0 as i32) };
            return None;
        }
        if !have {
            if !dirty || !draw(v) {
                return None;
            }
            dirty = false;
            continue;
        }
        let at = || (msg.lParam.0 as i16 as i32, (msg.lParam.0 >> 16) as i16 as i32);
        match msg.message {
            WM_MOUSEMOVE => {
                let (x, y) = at();
                let to = v.clamp(x, y);
                dirty |= to != v.mouse;
                v.mouse = to;
            }
            WM_LBUTTONDOWN => {
                unsafe { SetCapture(hwnd) };
                pressed = true;
                let (x, y) = at();
                v.down(x, y);
                dirty = true;
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (x, y) = at();
                // Ohne vorheriges Drücken (etwa der Rest des Klicks auf den Knopf davor) passiert nichts.
                if std::mem::take(&mut pressed) {
                    if let Some(d) = v.up(x, y) {
                        return Some(d);
                    }
                    if v.small.is_some() {
                        unsafe { SetTimer(hwnd, 1, 2200, None) };
                    }
                    dirty = true;
                }
            }
            // Erst beim Loslassen, sonst öffnet das Fenster darunter sein Kontextmenü.
            WM_RBUTTONUP | LOST => return None,
            WM_KEYDOWN => {
                let step = if unsafe { GetKeyState(0x10) } < 0 { 10 } else { 1 };
                let (dx, dy) = match msg.wParam.0 {
                    0x1B => return None,
                    0x25 => (-step, 0),
                    0x26 => (0, -step),
                    0x27 => (step, 0),
                    0x28 => (0, step),
                    0x0D if v.mode != Mode::Rect => {
                        let (x, y) = v.mouse;
                        return v.up(x, y);
                    }
                    _ => (0, 0),
                };
                if (dx, dy) != (0, 0) {
                    // Pfeiltasten schieben den Zeiger pixelgenau.
                    v.mouse = v.clamp(v.mouse.0 + dx, v.mouse.1 + dy);
                    unsafe {
                        let _ = SetCursorPos(v.mouse.0 + v.frame.x, v.mouse.1 + v.frame.y);
                    }
                    dirty = true;
                }
            }
            WM_TIMER => {
                unsafe {
                    let _ = KillTimer(hwnd, 1);
                }
                v.small = None;
                dirty = true;
            }
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
}

// ---- Rahmen "hier ist es" ----

/// Der jeweils neueste Rahmen löst den vorigen ab.
static FLASH: AtomicU32 = AtomicU32::new(0);

/// Grüner Rahmen um einen Bereich für etwa 1,5 s. Kehrt sofort zurück, Klicks gehen hindurch.
pub fn flash(a: Area, label: &str) {
    if a.w <= 0 || a.h <= 0 {
        return;
    }
    let (label, mine) = (label.to_string(), FLASH.fetch_add(1, Ordering::Relaxed) + 1);
    let _ = std::thread::Builder::new().name("rahmen".into()).spawn(move || {
        let _dpi = Dpi::physical();
        let k = monitors((0, 0))
            .iter()
            .find(|m| m.r.contains((a.x + a.w / 2) as f32, (a.y + a.h / 2) as f32))
            .map_or(1.0, |m| m.scale);
        let Some((x, y, w, h, px)) = flash_image(a, &label, k) else { return };
        let Ok(hwnd) = layered_window(w!("LazyLoopRahmen"), WS_EX_TOPMOST) else { return };
        if paint_layered(hwnd, x, y, w, h, &px, 255) {
            let start = Instant::now();
            let (hold, fade) = (1.25f32, 0.3f32);
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            loop {
                let mut msg = MSG::default();
                while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&msg) };
                }
                let t = start.elapsed().as_secs_f32();
                if t >= hold + fade || FLASH.load(Ordering::Relaxed) != mine {
                    break;
                }
                if t > hold {
                    fade_layered(hwnd, ((1.0 - (t - hold) / fade) * 255.0) as u8);
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    });
}

/// Bild des Rahmens: (x, y, Breite, Höhe, vormultipliziertes BGRA).
fn flash_image(a: Area, label: &str, k: f32) -> Option<(i32, i32, i32, i32, Vec<u8>)> {
    let m = (10.0 * k).ceil();
    let head = if label.is_empty() { 0.0 } else { (34.0 * k).ceil() };
    let green = C::hex(0x30D158);
    // Die Beschriftung darf breiter sein als ein kleiner Treffer.
    let mut probe = Gfx::offscreen(1, 1, 1.0).ok()?;
    let tw = probe.measure(label, 13.0 * k, 600).min(420.0 * k);
    let pill = if label.is_empty() { 0.0 } else { (tw + 36.0 * k).ceil() };
    let w = (a.w as f32).max(pill) + 2.0 * m;
    let h = a.h as f32 + 2.0 * m + head;
    let mut g = Gfx::offscreen(w as u32, h as u32, 1.0).ok()?;
    let r = R::new(m, m + head, a.w as f32, a.h as f32);
    let p = R::new(m, (3.0 * k).round(), pill, (28.0 * k).round());
    g.begin();
    draw_frame(&mut g, r, Some(p).filter(|_| !label.is_empty()), label, 13.0, green, k);
    g.end().ok()?;
    let px = g.pixels().ok()?;
    Some((a.x - m as i32, a.y - (m + head) as i32, w as i32, h as i32, px))
}

pub(crate) const FRAME_WIDTH: f32 = 2.5;

/// Rahmen außen um `r` und die Beschriftung daneben.
pub(crate) fn draw_frame(g: &mut Gfx, r: R, pill: Option<R>, label: &str, size: f32, color: C, k: f32) {
    let width = (FRAME_WIDTH * k).round().max(2.0);
    let frame = r.inset(-width);
    g.shadow(frame, 6.0 * k, 3.0 * k, 0.0, C::BLACK.a(0.55));
    g.stroke(frame, 6.0 * k, width, color);
    if let Some(p) = pill {
        let x = p.h / 2.0;
        g.fill(p, p.h / 2.0, C::hex(0x1C1C22).a(0.92));
        g.edge(p, p.h / 2.0, C::WHITE.a(0.32), C::WHITE.a(0.08));
        g.circle(p.x + x, p.cy(), 4.0 * k, color);
        let t = R::new(p.x + x + 10.0 * k, p.y, p.w - x - 20.0 * k, p.h);
        g.text(label, t, size * k, 600, C::WHITE.a(0.95), Al::L);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verlauf, an dem sich jede Stelle erkennen lässt. Ursprung links oben außerhalb des Hauptmonitors.
    fn view(mode: Mode) -> View {
        let (w, h) = (600usize, 300usize);
        let px = (0..w * h).flat_map(|i| [(i % w % 256) as u8, (i / w % 256) as u8, (i % w / 256) as u8, 0]).collect();
        View {
            mode,
            hint: "Knopf umrahmen".into(),
            frame: Frame { x: -200, y: 40, w, h, px },
            monitors: vec![
                Monitor { r: R::new(0.0, 0.0, 200.0, 300.0), scale: 1.0 },
                Monitor { r: R::new(200.0, 0.0, 400.0, 300.0), scale: 1.5 },
            ],
            mouse: (0, 0),
            start: None,
            small: None,
        }
    }

    #[test]
    fn rect_in_any_direction() {
        for (a, b) in [((210, 50), (249, 89)), ((249, 89), (210, 50)), ((210, 89), (249, 50))] {
            let mut v = view(Mode::Rect);
            v.down(a.0, a.1);
            v.mouse = b;
            let Some(Done::Rect(r)) = v.up(b.0, b.1) else { panic!() };
            assert_eq!(r, Area { x: 10, y: 90, w: 40, h: 40 });
            let f = v.frame.crop(r).unwrap();
            assert_eq!((f.w, f.h, f.px[0], f.px[1]), (40, 40, 210, 50));
        }
    }

    #[test]
    fn tiny_and_outside_are_safe() {
        let mut v = view(Mode::Rect);
        v.down(100, 100);
        assert_eq!(v.up(104, 180), None);
        assert!(v.small.is_some() && v.start.is_none(), "zu klein, aber weiter offen");
        // Loslassen ohne Drücken.
        assert_eq!(v.up(10, 10), None);
        // Weit über den Rand gezogen: auf das Bild begrenzt.
        v.down(590, 290);
        let Some(Done::Rect(r)) = v.up(5000, 5000) else { panic!() };
        assert_eq!(r, Area { x: 390, y: 330, w: 10, h: 10 });
        assert!(v.frame.crop(r).is_some());
        let mut v = view(Mode::Point);
        assert_eq!(v.up(-50, 7), Some(Done::Point(-200, 47)));
    }

    #[test]
    fn color_is_mean_and_safe_at_edges() {
        let mut f = Frame { x: 0, y: 0, w: 4, h: 4, px: vec![0; 64] };
        // Ein roter Punkt bei 1,1 (BGRA)
        f.px[(4 + 1) * 4 + 2] = 90;
        assert_eq!(mean3(&f, 1, 1), [10, 0, 0]);
        assert_eq!(mean3(&f, 0, 0), [23, 0, 0]);
        assert_eq!(mean3(&f, 3, 3), [0, 0, 0]);
        assert_eq!(mean3(&f, 50, 50), [0, 0, 0]);
    }

    #[test]
    fn paints_everywhere_without_window() {
        for mode in [Mode::Rect, Mode::Point, Mode::Color] {
            let mut v = view(mode);
            let mut g = Gfx::offscreen(600, 300, 1.0).unwrap();
            let pic = g.upload(&v.frame).unwrap();
            for (x, y) in [(0, 0), (599, 0), (0, 299), (599, 299), (300, 150), (199, 20)] {
                for start in [None, Some((300, 150)), Some((0, 0))] {
                    v.mouse = (x, y);
                    v.start = start.filter(|_| mode == Mode::Rect);
                    g.begin();
                    paint(&mut g, &pic, &v);
                    g.end().unwrap();
                }
            }
        }
    }

    #[test]
    fn flash_fits_small_and_large() {
        for (w, h) in [(1, 1), (20, 20), (1920, 1080)] {
            let (x, y, iw, ih, px) = flash_image(Area { x: 100, y: 100, w, h }, "Gefunden, 97 %", 1.0).unwrap();
            assert!(x < 100 && y < 100 && x + iw >= 100 + w && y + ih >= 100 + h);
            assert_eq!(px.len(), (iw * ih * 4) as usize);
        }
    }

    /// Schreibt Ansichtsbilder, wenn LAZYLOOP_BILDER auf einen Ordner zeigt.
    #[test]
    fn preview_pictures() {
        let Some(dir) = std::env::var_os("LAZYLOOP_BILDER").map(std::path::PathBuf::from) else { return };
        let Ok(desk) = Frame::load_png(&dir.join("schreibtisch.png")) else { return };
        let (w, h) = (desk.w, desk.h);
        let save = |g: &mut Gfx, name: &str| {
            let px = g.pixels().unwrap();
            Frame { x: 0, y: 0, w, h, px }.save_png(&dir.join(name)).unwrap();
        };
        let mut g = Gfx::offscreen(w as u32, h as u32, 1.0).unwrap();
        for (scale, tag) in [(1.0, "100"), (1.5, "150")] {
            let mut v = view(Mode::Rect);
            v.frame = Frame { px: desk.px.clone(), ..desk };
            v.monitors = vec![Monitor { r: R::new(0.0, 0.0, w as f32, h as f32), scale }];
            v.hint = "Zieh einen Rahmen um das Bild".into();
            let pic = g.upload(&v.frame).unwrap();
            for (mode, start, mouse, name) in [
                (Mode::Rect, Some((330, 350)), (640, 520), "bereich"),
                (Mode::Rect, None, (700, 90), "start"),
                (Mode::Point, None, (380, 420), "punkt"),
                (Mode::Color, None, (w as i32 - 3, 300), "farbe-rand"),
                (Mode::Color, None, (366, 640), "farbe"),
            ] {
                (v.mode, v.start, v.mouse) = (mode, start, mouse);
                g.begin();
                paint(&mut g, &pic, &v);
                g.end().unwrap();
                save(&mut g, &format!("auswahl-{name}-{tag}.png"));
            }
            let t = Instant::now();
            for i in 0..100 {
                v.mouse = (300 + i, 300 + i);
                g.begin();
                paint(&mut g, &pic, &v);
                g.end().unwrap();
            }
            g.pixels().unwrap();
            println!("{w}x{h}: {:.2} ms je Bild", t.elapsed().as_secs_f32() * 10.0);
        }
        let (_, _, w, h, px) = flash_image(Area { x: 0, y: 0, w: 180, h: 90 }, "Gefunden, 97 %", 1.0).unwrap();
        let mut g = Gfx::offscreen(w as u32, h as u32, 1.0).unwrap();
        // Auf Grau rechnen, damit man Schatten und Rahmen sieht.
        let px = px.chunks_exact(4).flat_map(|p| [0, 1, 2, 3].map(|i| p[i].saturating_add(((255 - p[3] as u32) * 150 / 255) as u8))).collect();
        let pic = g.upload(&Frame { x: 0, y: 0, w: w as usize, h: h as usize, px }).unwrap();
        g.begin();
        let r = R::new(0.0, 0.0, w as f32, h as f32);
        g.pic(&pic, r, r, 0.0, true);
        g.end().unwrap();
        let px = g.pixels().unwrap();
        Frame { x: 0, y: 0, w: w as usize, h: h as usize, px }.save_png(&dir.join("rahmen.png")).unwrap();
    }
}
