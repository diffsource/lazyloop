//! Aufnahme über globale Low-Level-Hooks. Die Hooks laufen in einem eigenen Thread und
//! nur solange aufgenommen wird. Bei verstecktem Zeiger (Spiele) kommt die Bewegung
//! stattdessen roh über Raw Input.

use crate::condense::{Raw, RawKind};
use crate::input::{cursor, cursor_hidden, virtual_screen, MAGIC};
use crate::lang::tr;
use crate::model::{Button, Key};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Shared {
    start: Instant,
    events: Vec<Raw>,
    last_move: u32,
    /// Fenster der App, Klicks darauf gehören nicht zur Aufnahme.
    own: isize,
    /// Tasten der App (Aufnahme, Wiedergabe).
    ignore: [u16; 2],
    /// Gerade über der App gedrückte Maustasten.
    swallowed: Vec<Button>,
    /// Raw Input ist angemeldet, versteckte Bewegungen kommen von dort.
    raw: bool,
    /// Letzter Blick auf den Zeiger: (Zeit, versteckt).
    pointer: Option<(u32, bool)>,
}

static REC: Mutex<Option<Shared>> = Mutex::new(None);

fn rec() -> MutexGuard<'static, Option<Shared>> {
    REC.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ein Panic in einem Hook würde das ganze Programm beenden, deshalb hier auffangen.
fn quietly(f: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
}

/// Thread mit Maus- und Tastatur-Hook, lebt bis zum Drop.
struct Hooks {
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl Hooks {
    /// `begin` und `end` laufen im Hook-Thread, solange die Hooks sitzen.
    fn start(key: HOOKPROC, mouse: HOOKPROC, begin: fn() -> isize, end: fn(isize)) -> Option<Hooks> {
        let (tx, rx) = mpsc::channel();
        let work = move || unsafe {
            // Jede Eingabe des PCs läuft hier durch, das darf auch unter Last nicht stocken.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let inst: HINSTANCE = GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default();
            let kb = SetWindowsHookExW(WH_KEYBOARD_LL, key, inst, 0);
            let ms = SetWindowsHookExW(WH_MOUSE_LL, mouse, inst, 0);
            let ok = kb.is_ok() && ms.is_ok();
            let extra = if ok { begin() } else { 0 };
            let _ = tx.send(ok.then(|| GetCurrentThreadId()));
            if ok {
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).0 > 0 {
                    if m.message == WM_INPUT {
                        quietly(|| on_raw(HRAWINPUT(m.lParam.0 as *mut _)));
                    }
                    DispatchMessageW(&m);
                }
                end(extra);
            }
            for h in [kb, ms].into_iter().flatten() {
                let _ = UnhookWindowsHookEx(h);
            }
        };
        let join = std::thread::Builder::new().name("hooks".into()).spawn(work).ok()?;
        match rx.recv() {
            Ok(Some(thread)) => Some(Hooks { thread, join: Some(join) }),
            _ => {
                let _ = join.join();
                None
            }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        if let Some(j) = self.join.take() {
            unsafe {
                let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            let _ = j.join();
        }
    }
}

pub struct Recorder {
    hooks: Option<Hooks>,
}

impl Recorder {
    pub fn start(own: HWND, ignore: [u16; 2]) -> Result<Recorder, String> {
        *rec() = Some(Shared {
            start: Instant::now(),
            events: Vec::with_capacity(4096),
            last_move: 0,
            own: own.0 as isize,
            ignore,
            swallowed: vec![],
            raw: false,
            pointer: None,
        });
        let begin = || {
            let h = unsafe { raw_start() }.map_or(0, |h| h.0 as isize);
            if let Some(s) = rec().as_mut() {
                s.raw = h != 0;
            }
            h
        };
        let end = |h: isize| {
            if h != 0 {
                unsafe { raw_stop(HWND(h as *mut _)) }
            }
        };
        match Hooks::start(Some(on_key), Some(on_mouse), begin, end) {
            Some(h) => Ok(Recorder { hooks: Some(h) }),
            None => {
                *rec() = None;
                Err(tr("Windows hat die Aufnahme nicht zugelassen.").into())
            }
        }
    }

    pub fn count() -> usize {
        rec()
            .as_ref()
            .map_or(0, |s| s.events.iter().filter(|e| matches!(e.kind, RawKind::Btn(_, true) | RawKind::Key(_, true) | RawKind::Wheel(..))).count())
    }

    pub fn stop(mut self) -> Vec<Raw> {
        self.hooks = None;
        rec().take().map_or(vec![], |s| sort_out(s.events))
    }
}

/// Was der Mensch am PC gerade tut, solange ein Makro läuft. Eigene Eingaben zählen nie.
pub struct Real {
    since: Instant,
    /// Zeitpunkt der letzten echten Eingabe in ms seit `since`, 0 = noch keine.
    last: AtomicU64,
    /// Maus wurde ganz in die linke obere Ecke des Hauptmonitors geschoben.
    pub corner: AtomicBool,
}

impl Real {
    /// Kurz nach dem Start liegt die Hand noch auf der Maus, das zählt nicht.
    const GRACE_MS: u64 = 1000;

    pub fn new() -> Real {
        Real { since: Instant::now(), last: AtomicU64::new(0), corner: AtomicBool::new(false) }
    }

    fn touch(&self) {
        let t = self.since.elapsed().as_millis() as u64;
        if t >= Self::GRACE_MS {
            self.last.store(t, Ordering::Relaxed);
        }
    }

    fn idle_ms(&self) -> u64 {
        match self.last.load(Ordering::Relaxed) {
            0 => u64::MAX,
            t => (self.since.elapsed().as_millis() as u64).saturating_sub(t),
        }
    }
}

struct Guard {
    real: Arc<Real>,
    /// Tasten der App, die nicht als Eingabe zählen.
    ignore: Vec<u16>,
    /// Aufsummierte echte Mausbewegung: (Beginn in ms, Strecke).
    moved: (u64, i64),
}

static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

fn guard() -> MutexGuard<'static, Option<Guard>> {
    GUARD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Zeit seit der letzten echten Eingabe. Ohne laufenden Wächter: schon ewig ruhig.
pub fn user_idle_ms() -> u64 {
    guard().as_ref().map_or(u64::MAX, |g| g.real.idle_ms())
}

/// Beobachtet während der Wiedergabe echte Eingaben, ohne sie aufzuzeichnen.
pub struct Watch {
    hooks: Option<Hooks>,
}

impl Watch {
    pub fn start(real: Arc<Real>, ignore: Vec<u16>) -> Watch {
        *guard() = Some(Guard { real, ignore, moved: (0, 0) });
        // Tests setzen keine globalen Hooks.
        let hooks = if cfg!(test) { None } else { Hooks::start(Some(watch_key), Some(watch_mouse), || 0, |_| {}) };
        Watch { hooks }
    }

    /// false: Windows hat die Hooks nicht zugelassen, dann gibt es keine automatische Pause.
    pub fn active(&self) -> bool {
        self.hooks.is_some()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.hooks = None;
        *guard() = None;
    }
}

unsafe extern "system" fn watch_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lp.0 != 0 {
        let d = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if d.dwExtraInfo != MAGIC && d.flags.0 & LLKHF_INJECTED.0 == 0 {
            quietly(|| {
                if let Some(g) = guard().as_ref() {
                    if !g.ignore.contains(&(d.vkCode as u16)) {
                        g.real.touch();
                    }
                }
            });
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn watch_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lp.0 != 0 {
        let d = &*(lp.0 as *const MSLLHOOKSTRUCT);
        if d.dwExtraInfo != MAGIC && d.flags & LLMHF_INJECTED == 0 {
            quietly(|| {
                if let Some(g) = guard().as_mut() {
                    g.mouse(wp.0 as u32 == WM_MOUSEMOVE, (d.pt.x, d.pt.y), cursor());
                }
            });
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

impl Guard {
    /// `to` ist das Ziel der Bewegung, `from` der Zeiger davor.
    fn mouse(&mut self, is_move: bool, to: (i32, i32), from: (i32, i32)) {
        if !is_move {
            self.real.touch();
            return;
        }
        // Beim Anstoßen am Rand meldet Windows Werte außerhalb des Bildschirms.
        let v = virtual_screen();
        let (x, y) = (to.0.max(v.x), to.1.max(v.y));
        if (0..=1).contains(&x) && (0..=1).contains(&y) {
            self.real.corner.store(true, Ordering::Relaxed);
        }
        // Eine wackelnde Maus auf dem Tisch ist noch kein Mensch: erst ab 5 Punkten in einer halben Sekunde.
        let now = self.real.since.elapsed().as_millis() as u64;
        if now.saturating_sub(self.moved.0) > 500 {
            self.moved = (now, 0);
        }
        self.moved.1 += (to.0 as i64 - from.0 as i64).abs() + (to.1 as i64 - from.1 as i64).abs();
        if self.moved.1 >= 5 {
            self.real.touch();
        }
    }
}

/// Windows versteckt den Zeiger auch beim Tippen, bis sich die Maus wieder bewegt. Nur wenn er
/// trotz Bewegung versteckt bleibt, ist es ein Spiel. Sonst bleibt alles eine normale Aufnahme.
fn sort_out(mut ev: Vec<Raw>) -> Vec<Raw> {
    const GAME_MS: u32 = 60;
    let mut first = None;
    let game = ev.iter().any(|e| match e.kind {
        _ if !e.hidden => {
            first = None;
            false
        }
        RawKind::Look(..) => e.t.saturating_sub(*first.get_or_insert(e.t)) >= GAME_MS,
        _ => false,
    });
    if !game {
        ev.retain(|e| !matches!(e.kind, RawKind::Look(..)));
        for e in ev.iter_mut().filter(|e| matches!(e.kind, RawKind::Key(..))) {
            e.hidden = false;
        }
    }
    ev
}

const MOUSE: (u16, u16) = (1, 2);

/// Unsichtbares Nachrichten-Fenster, das die rohen Mausbewegungen auch im Hintergrund bekommt.
unsafe fn raw_start() -> Option<HWND> {
    let none = WINDOW_STYLE(0);
    let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, none, 0, 0, 0, 0, HWND_MESSAGE, None, None, None).ok()?;
    let dev = RAWINPUTDEVICE { usUsagePage: MOUSE.0, usUsage: MOUSE.1, dwFlags: RIDEV_INPUTSINK, hwndTarget: h };
    if RegisterRawInputDevices(&[dev], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_err() {
        let _ = DestroyWindow(h);
        return None;
    }
    Some(h)
}

unsafe fn raw_stop(h: HWND) {
    let dev = RAWINPUTDEVICE { usUsagePage: MOUSE.0, usUsage: MOUSE.1, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
    let _ = RegisterRawInputDevices(&[dev], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    let _ = DestroyWindow(h);
}

unsafe fn on_raw(h: HRAWINPUT) {
    let mut r = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    let head = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let n = GetRawInputData(h, RID_INPUT, Some(&mut r as *mut _ as *mut _), &mut size, head);
    if n == u32::MAX || n == 0 || r.header.dwType != RIM_TYPEMOUSE.0 {
        return;
    }
    let m = r.data.mouse;
    // Bit 0: absolute Koordinaten (Stift, Fernzugriff), daraus wird keine Drehung.
    if m.usFlags.0 & 1 != 0 || m.ulExtraInformation as usize == MAGIC || (m.lLastX == 0 && m.lLastY == 0) {
        return;
    }
    if let Some(s) = rec().as_mut() {
        s.look(m.lLastX, m.lLastY);
    }
}

fn over_own(own: isize, p: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(p);
        !h.is_invalid() && GetAncestor(h, GA_ROOT).0 as isize == own
    }
}

unsafe extern "system" fn on_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lp.0 != 0 {
        let d = &*(lp.0 as *const MSLLHOOKSTRUCT);
        if d.dwExtraInfo != MAGIC {
            quietly(|| {
                let hi = (d.mouseData >> 16) as u16;
                let x = if hi == 2 { Button::X2 } else { Button::X1 };
                let kind = match wp.0 as u32 {
                    WM_MOUSEMOVE => RawKind::Move,
                    WM_LBUTTONDOWN => RawKind::Btn(Button::Left, true),
                    WM_LBUTTONUP => RawKind::Btn(Button::Left, false),
                    WM_RBUTTONDOWN => RawKind::Btn(Button::Right, true),
                    WM_RBUTTONUP => RawKind::Btn(Button::Right, false),
                    WM_MBUTTONDOWN => RawKind::Btn(Button::Middle, true),
                    WM_MBUTTONUP => RawKind::Btn(Button::Middle, false),
                    WM_XBUTTONDOWN => RawKind::Btn(x, true),
                    WM_XBUTTONUP => RawKind::Btn(x, false),
                    WM_MOUSEWHEEL => RawKind::Wheel(hi as i16 as i32, false),
                    WM_MOUSEHWHEEL => RawKind::Wheel(hi as i16 as i32, true),
                    _ => return,
                };
                if let Some(s) = rec().as_mut() {
                    s.mouse(kind, d.pt);
                }
            });
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

impl Shared {
    fn now(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    /// Bei Bewegungen reicht ein Blick alle paar Millisekunden, Mäuse melden bis zu 8000 Mal pro Sekunde.
    fn hidden(&mut self, t: u32, max_age: u32) -> bool {
        match self.pointer {
            Some((at, h)) if t.saturating_sub(at) < max_age => h,
            _ => {
                let h = cursor_hidden();
                self.pointer = Some((t, h));
                h
            }
        }
    }

    fn mouse(&mut self, kind: RawKind, p: POINT) {
        let t = self.now();
        let mut hidden = false;
        match kind {
            RawKind::Move => {
                if t.saturating_sub(self.last_move) < 8 {
                    return;
                }
                self.last_move = t;
                if self.raw && self.hidden(t, 8) {
                    return;
                }
            }
            RawKind::Btn(b, true) if over_own(self.own, p) => {
                self.swallowed.push(b);
                return;
            }
            RawKind::Btn(b, false) if self.swallowed.contains(&b) => {
                self.swallowed.retain(|x| *x != b);
                return;
            }
            RawKind::Wheel(..) if over_own(self.own, p) => return,
            _ => hidden = self.hidden(t, 0),
        }
        self.events.push(Raw { t, x: p.x, y: p.y, kind, hidden });
    }

    fn look(&mut self, dx: i32, dy: i32) {
        let t = self.now();
        if !self.hidden(t, 8) {
            return;
        }
        // Meldungen innerhalb von 4 ms zusammenzählen, die Summe bleibt exakt.
        if let Some(Raw { t: at, kind: RawKind::Look(x, y), .. }) = self.events.last_mut() {
            if t.saturating_sub(*at) < 4 {
                *x = x.saturating_add(dx);
                *y = y.saturating_add(dy);
                return;
            }
        }
        self.events.push(Raw { t, x: 0, y: 0, kind: RawKind::Look(dx, dy), hidden: true });
    }
}

unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lp.0 != 0 {
        let d = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // 0x21D ist das künstliche Strg, das Windows vor AltGr einschiebt.
        if d.dwExtraInfo != MAGIC && d.scanCode != 0x21D {
            quietly(|| {
                if let Some(s) = rec().as_mut() {
                    let vk = d.vkCode as u16;
                    if !s.ignore.contains(&vk) && vk != 0xE7 {
                        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                        let ext = d.flags.0 & LLKHF_EXTENDED.0 != 0;
                        let key = Key { vk, scan: d.scanCode as u16, ext };
                        let t = s.now();
                        let hidden = s.hidden(t, 0);
                        s.events.push(Raw { t, x: 0, y: 0, kind: RawKind::Key(key, down), hidden });
                    }
                }
            });
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Wartet, bis der Nutzer die Taste losgelassen hat, mit der er gestartet hat.
pub fn wait_released(vk: u16, max_ms: u64) {
    let t = Instant::now();
    while unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0 && t.elapsed().as_millis() < max_ms as u128 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(t: u32, kind: RawKind, hidden: bool) -> Raw {
        Raw { t, x: 0, y: 0, kind, hidden }
    }
    fn key(t: u32, hidden: bool) -> Raw {
        raw(t, RawKind::Key(Key { vk: 0x41, scan: 30, ext: false }, true), hidden)
    }

    #[test]
    fn typing_hides_pointer_but_is_no_game() {
        // Notepad: Zeiger beim Tippen versteckt, taucht kurz nach der ersten Bewegung wieder auf.
        let ev = vec![
            key(0, true), raw(500, RawKind::Look(3, 0), true), raw(508, RawKind::Look(4, 0), true),
            raw(520, RawKind::Move, false), raw(900, RawKind::Look(1, 0), true), raw(910, RawKind::Btn(Button::Left, true), true),
        ];
        let out = sort_out(ev);
        assert_eq!(out, [key(0, false), raw(520, RawKind::Move, false), raw(910, RawKind::Btn(Button::Left, true), true)]);
    }

    #[test]
    fn game_keeps_everything() {
        let ev = vec![key(0, true), raw(10, RawKind::Look(3, 0), true), key(40, true), raw(80, RawKind::Look(4, 0), true)];
        assert_eq!(sort_out(ev.clone()), ev);
    }

    #[test]
    fn poisoned_lock_is_survived() {
        let _ = std::thread::spawn(|| {
            let _g = rec();
            panic!("Absicht");
        })
        .join();
        assert_eq!(Recorder::count(), 0);
        quietly(|| panic!("Absicht"));
    }

    #[test]
    fn guard_ignores_jitter_and_sees_corner() {
        let mut real = Real::new();
        real.since = Instant::now().checked_sub(std::time::Duration::from_secs(5)).unwrap();
        let real = Arc::new(real);
        let mut g = Guard { real: real.clone(), ignore: vec![], moved: (0, 0) };
        g.mouse(true, (500, 500), (501, 500));
        g.mouse(true, (501, 500), (500, 500));
        assert_eq!(real.idle_ms(), u64::MAX, "Wackeln zählt nicht");
        g.mouse(true, (540, 520), (501, 500));
        assert!(real.idle_ms() < 100);
        assert!(!real.corner.load(Ordering::Relaxed));
        g.mouse(true, (0, 0), (20, 30));
        assert!(real.corner.load(Ordering::Relaxed));

        // In der ersten Sekunde nach dem Start zählt nichts.
        let fresh = Arc::new(Real::new());
        Guard { real: fresh.clone(), ignore: vec![], moved: (0, 0) }.mouse(false, (5, 5), (5, 5));
        assert_eq!(fresh.idle_ms(), u64::MAX);
    }
}