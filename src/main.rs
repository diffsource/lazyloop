//! LazyLoop: Fenster, globale Tasten, Infobereich und Befehlszeile. Der Zustand liegt in app.rs.
//!
//! Grundregel: Kein Windows-Aufruf, der Nachrichten auslösen kann, solange der Zustand ausgeliehen ist.

#![windows_subsystem = "windows"]
#![allow(dead_code)]

#[macro_use]
mod lang;

mod app;
mod condense;
mod configs;
mod crew;
mod describe;
mod doc;
mod gfx;
mod input;
mod live;
mod log;
mod logo;
mod model;
mod ocr;
mod phone;
mod player;
mod recorder;
mod shadow;
mod snip;
mod stats;
mod text;
mod theme;
mod tray;
mod ui;
mod update;
mod view;
mod vision;
mod window;

use app::*;
use condense::{condense, Options};
use gfx::Gfx;
use lang::tr;
use model::*;
use phone::{Note, Phone};
use player::{Done, Host, Player};
use recorder::Recorder;
use shadow::Shadow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tray::{State, Tray};
use ui::{Ev, Ui};
use update::Update;
use vision::Frame;
use windows::core::{w, Result, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("LazyLoopFenster");
/// Fortschritt der Wiedergabe.
const WM_PLAYER: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
/// Gleich klickt es bei (wparam, lparam).
const WM_ROOM: u32 = WM_APP + 3;
/// Gesammelte Befehle ausführen.
const WM_WORK: u32 = WM_APP + 4;
/// Das Ergebnis der Probenachricht liegt in TESTED.
const WM_PHONE: u32 = WM_APP + 5;
/// In NEWS liegt ein neuer Stand der Suche nach Updates.
const WM_UPDATE: u32 = WM_APP + 6;

const T_WAKE: usize = 1;
const T_LIVE: usize = 2;
const T_TRAY: usize = 3;
/// Zeitplan, Statistik und Zwischenstand.
const T_CLOCK: usize = 4;

/// So oft sucht LazyLoop nach einer neuen Version, und so bald noch einmal, wenn es nicht geklappt hat.
const LOOK_EVERY: Duration = Duration::from_secs(6 * 3600);
const LOOK_AGAIN: Duration = Duration::from_secs(3600);

/// Kennzeichen für Aufträge einer zweiten Instanz.
const ORDER: usize = 0x4E4F_4348;
/// Symbol im Infobereich per Tastatur gewählt, fehlt in der windows-Bibliothek.
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
const EDGE: f32 = 7.0;
const GAP: f32 = 12.0;

/// Wie das Fenster nach einem Umbau erscheinen soll.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Show {
    Hidden,
    Minimized,
    /// Sichtbar, der Fokus bleibt, wo er ist.
    Quiet,
    /// Sichtbar, aber hinter dem Fenster, in dem gerade gearbeitet wird.
    Behind,
    Front,
}

struct Win {
    hwnd: HWND,
    ui: Option<Ui>,
    /// Nach einem Grafikfehler erst dann wieder versuchen.
    retry: Option<Instant>,
    app: App,
    tray: Tray,
    player: Option<Player>,
    /// Startet, sobald das laufende Makro aus ist.
    next: Option<String>,
    /// Aufnahme, Feststelltaste beim Start und Bezugspunkt.
    rec: Option<(Recorder, bool, Place)>,
    /// Gestalt und Sichtbarkeit vor der Wiedergabe.
    back: (Shape, Show),
    /// Während der Wiedergabe hat die Person das Fenster selbst geöffnet oder geschlossen.
    touched: bool,
    /// Platz des Hauptfensters in Pixeln.
    home: RECT,
    keys: Vec<(u16, Hot)>,
    orders: Vec<Order>,
    system_dark: bool,
    /// Erste Hälfte eines Zeichens aus zwei Teilen.
    high: Option<u16>,
    down: bool,
    tracking: bool,
    news: Arc<AtomicBool>,
    phone: Phone,
    /// Bis hierhin steht die Laufzeit in der Statistik.
    counted: Instant,
    /// Letzter Zwischenstand fürs Handy.
    reported: Instant,
    /// Dieses Makro hat ein anderes gestartet, keine Person.
    chained: bool,
    /// Minute der Woche, in der der Zeitplan zuletzt dran war.
    minute: u32,
    /// Wann der Zeitplan ein Makro zu dieser Minute zuletzt aufgerufen hat.
    planned: HashMap<(String, u32), Instant>,
    /// Ab dann wieder nach einer neuen Version suchen.
    look_at: Instant,
}

/// Antwort auf die Probenachricht.
static TESTED: Mutex<Option<std::result::Result<(), String>>> = Mutex::new(None);
static NEWS: Mutex<Option<Update>> = Mutex::new(None);

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
    static SHADOW: RefCell<Option<Shadow>> = const { RefCell::new(None) };
    static SHAPE: Cell<Shape> = const { Cell::new(Shape::Main) };
    /// Eine Auswahl oder ein Dialog läuft, bis dahin keine neuen Befehle.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Die Pille geht gerade auf und hat noch keinen Schatten.
    static OPENING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    /// Nach dem Beenden gleich wieder starten, und ob dann das Fenster zu sehen sein soll.
    static AGAIN: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Zugriff auf den Zustand, None wenn er gerade benutzt wird oder es ihn nicht mehr gibt.
fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

/// Verbindung der Wiedergabe zum Fenster.
struct Link {
    hwnd: isize,
    news: Arc<AtomicBool>,
    log: log::Log,
    phone: Phone,
    url: String,
    frames: live::Frames,
}

impl Host for Link {
    fn changed(&self) {
        if !self.news.swap(true, Ordering::AcqRel) {
            post(hwnd(self.hwnd), WM_PLAYER);
        }
    }

    fn make_room(&self, x: i32, y: i32) {
        let h = hwnd(self.hwnd);
        unsafe {
            if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && inside(&rect(h), x, y) {
                // Höchstens kurz warten: Der Oberflächen-Thread könnte gerade selbst auf uns warten.
                SendMessageTimeoutW(h, WM_ROOM, WPARAM(x as u32 as usize), LPARAM(y as isize), SMTO_ABORTIFHUNG, 200, None);
            }
        }
    }

    fn log(&self, line: &str) {
        self.log.line(line);
    }

    fn message(&self, text: String, photo: Option<Vec<u8>>) {
        send(&self.phone, &self.url, &self.log, text, photo);
    }

    fn live(&self) -> bool {
        // Tests sollen niemandem Rahmen auf den Bildschirm malen.
        live::on() && !cfg!(test)
    }

    fn saw(&self, key: usize, s: Option<player::Sighting>) {
        self.frames.saw(key, s);
    }
}

/// Schickt eine Nachricht aufs Handy. Klappt es nicht, steht das im Protokoll.
fn send(phone: &Phone, url: &str, log: &log::Log, text: String, photo: Option<Vec<u8>>) {
    let log = log.clone();
    let done = move |r: std::result::Result<(), String>| {
        if let Err(e) = r {
            log.line(&tf!("Nachricht kam nicht an: {}", e));
        }
    };
    phone.send(Note { url: url.into(), text, photo, retry: true, done: Some(Box::new(done)) });
}

// Kleine Helfer

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

fn post(h: HWND, msg: u32) {
    unsafe {
        let _ = PostMessageW(h, msg, WPARAM(0), LPARAM(0));
    }
}

fn refresh(h: HWND) {
    unsafe {
        let _ = InvalidateRect(h, None, false);
    }
}

fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

fn inside(r: &RECT, x: i32, y: i32) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

fn scale(h: HWND) -> f32 {
    (unsafe { GetDpiForWindow(h) }).max(48) as f32 / 96.0
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() }
}

/// Alle Wege, das Fenster zu zeigen oder zu verstecken. Tests lassen es immer unsichtbar.
fn show_window(h: HWND, how: SHOW_WINDOW_CMD) {
    if !cfg!(test) || how == SW_HIDE {
        unsafe {
            let _ = ShowWindow(h, how);
        }
    }
}

fn to_front(h: HWND) {
    if !cfg!(test) {
        unsafe {
            let _ = SetForegroundWindow(h);
        }
    }
}

fn low(v: isize) -> i32 {
    v as i16 as i32
}

fn high(v: isize) -> i32 {
    (v >> 16) as i16 as i32
}

fn mods() -> Mods {
    let on = |k: VIRTUAL_KEY| (unsafe { GetKeyState(k.0 as i32) }) < 0;
    Mods { ctrl: on(VK_CONTROL), shift: on(VK_SHIFT), alt: on(VK_MENU), win: on(VK_LWIN) || on(VK_RWIN) }
}

fn system_dark() -> bool {
    let (mut light, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as _),
            Some(&mut n),
        );
    }
    light == 0
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// Startet LazyLoop mit Windows?
fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("LazyLoop"), RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

/// Trägt LazyLoop für den Start mit Windows ein oder wieder aus.
fn set_autostart(on: bool) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let line: Vec<u16> = format!("\"{}\" --tray\0", exe.display()).encode_utf16().collect();
    unsafe {
        if on {
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("LazyLoop"), REG_SZ.0, Some(line.as_ptr() as _), line.len() as u32 * 2).is_ok()
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("LazyLoop")).is_ok()
        }
    }
}

/// Töne aus dem Klangschema von Windows.
fn sound(name: PCWSTR) {
    if !cfg!(test) && with(|w| w.app.settings.sound) == Some(true) {
        unsafe {
            let _ = PlaySoundW(name, None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
        }
    }
}

/// Arbeitsbereich und Skalierung eines Monitors.
fn monitor(m: HMONITOR) -> (RECT, f32) {
    unsafe {
        let mut i = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (i.rcWork, dx.max(48) as f32 / 96.0)
    }
}

/// Mitten auf den Hauptmonitor, bei kleinen Bildschirmen entsprechend kleiner.
fn home() -> RECT {
    let (work, k) = monitor(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) });
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    let w = ((WIN_W * k) as i32).min(ww - 16);
    let h = ((WIN_H * k) as i32).min(wh - 16);
    let (x, y) = (work.left + (ww - w) / 2, work.top + (wh - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Platz für Pille und kleine Anzeige.
fn seat(shape: Shape, work: &RECT, k: f32, at: Corner, bottom: bool) -> RECT {
    let (w, h) = shape.size();
    let (w, h, gap) = ((w * k).round() as i32, (h * k).round() as i32, (GAP * k).round() as i32);
    let x = match at {
        Corner::TopLeft | Corner::BottomLeft => work.left + gap,
        Corner::TopRight | Corner::BottomRight => work.right - w - gap,
        Corner::Top | Corner::Bottom => work.left + (work.right - work.left - w) / 2,
    };
    let y = if bottom { work.bottom - h - gap } else { work.top + gap };
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

/// Der eingestellte Platz: Ecke und ob er unten liegt.
fn corner() -> (Corner, bool) {
    let c = with(|w| w.app.settings.corner).unwrap_or_default();
    (c, matches!(c, Corner::BottomLeft | Corner::Bottom | Corner::BottomRight))
}

fn place_window(h: HWND, after: Option<HWND>, r: &RECT, extra: SET_WINDOW_POS_FLAGS) {
    let flags = SWP_NOACTIVATE | extra | if after.is_none() { SWP_NOZORDER } else { SET_WINDOW_POS_FLAGS(0) };
    unsafe {
        let _ = SetWindowPos(h, after.unwrap_or_default(), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
    }
}

/// Griff zum Vergrößern unter dem Punkt, Maße in Pixeln.
fn edge_at(x: i32, y: i32, w: i32, h: i32, m: i32) -> Option<u32> {
    let corner = 2 * m;
    let (l, r, t, b) = (x < m, x >= w - m, y < m, y >= h - m);
    let (cl, cr, ct, cb) = (x < corner, x >= w - corner, y < corner, y >= h - corner);
    Some(match () {
        _ if (l && ct) || (t && cl) => HTTOPLEFT,
        _ if (r && ct) || (t && cr) => HTTOPRIGHT,
        _ if (l && cb) || (b && cl) => HTBOTTOMLEFT,
        _ if (r && cb) || (b && cr) => HTBOTTOMRIGHT,
        _ if l => HTLEFT,
        _ if r => HTRIGHT,
        _ if t => HTTOP,
        _ if b => HTBOTTOM,
        _ => return None,
    })
}

fn message(h: HWND, text: &str) {
    if !cfg!(test) {
        unsafe {
            MessageBoxW(h, &HSTRING::from(text), w!("LazyLoop"), MB_OK | MB_ICONINFORMATION);
        }
    }
}

// Zeichnen

impl Win {
    fn new(hwnd: HWND, store: Store, home: RECT) -> Win {
        Win {
            hwnd,
            ui: None,
            retry: None,
            app: App::new(store),
            tray: Tray::new(hwnd, WM_TRAY, unsafe { GetDpiForWindow(hwnd) }.max(96)),
            player: None,
            next: None,
            rec: None,
            back: (Shape::Main, Show::Front),
            touched: false,
            home,
            keys: vec![],
            orders: vec![],
            system_dark: system_dark(),
            high: None,
            down: false,
            tracking: false,
            news: Arc::new(AtomicBool::new(false)),
            phone: Phone::start(),
            counted: Instant::now(),
            reported: Instant::now(),
            chained: false,
            minute: stats::week_minute(),
            planned: HashMap::new(),
            look_at: Instant::now(),
        }
    }

    /// Überträgt in die Statistik, was seit dem letzten Mal passiert ist.
    fn count(&mut self) {
        let (Some(p), Mode::Play(on)) = (&self.player, &self.app.mode) else { return };
        let (t, id) = (p.take_tally(), on.id.clone());
        let secs = self.counted.elapsed().as_secs();
        self.counted += Duration::from_secs(secs);
        self.app.count(&id, t, secs, 0);
    }

    /// Ein Bild. true: gleich noch eins, es bewegt sich etwas.
    fn frame(&mut self, w: u32, h: u32, scale: f32) -> bool {
        let dark = match self.app.settings.theme {
            ThemeMode::System => self.system_dark,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };
        if self.ui.is_none() {
            if self.retry.is_some_and(|t| Instant::now() < t) {
                return false;
            }
            match Gfx::new(self.hwnd, w, h, scale) {
                Ok(g) => (self.ui, self.retry) = (Some(Ui::new(g, dark)), None),
                Err(e) => return self.lost(&e),
            }
        }
        let Some(ui) = &mut self.ui else { return false };
        if let Err(e) = ui.g.resize(w, h, scale) {
            return self.lost(&e);
        }
        let s = &self.app.settings;
        ui.calm = !s.motion;
        ui.set_look(dark, s.skin, s.accent, s.glass);
        self.app.motion = ui.motion && !ui.calm;
        ui.begin();
        let (vw, vh) = ui.g.size();
        self.app.frame(ui, vw, vh);
        match ui.end() {
            Ok(moving) => moving || self.app.again,
            Err(e) => self.lost(&e),
        }
    }

    /// Grafikkarte weg, etwa nach einem Treiberwechsel. In einer Sekunde neu anlegen.
    fn lost(&mut self, e: &windows::core::Error) -> bool {
        self.app.log.line(&tf!("Grafik wird neu angelegt: {}", e.message()));
        self.ui = None;
        self.retry = Some(Instant::now() + Duration::from_secs(1));
        false
    }

    fn wake(&self) -> Option<u32> {
        let ms = |d: Duration| d.as_millis() as u32 + 1;
        let ui = self.ui.as_ref().and_then(|u| u.wake_in());
        let app = self.app.wake_in().map(ms);
        let retry = self.retry.map(|t| ms(t.saturating_duration_since(Instant::now())));
        [ui, app, retry].into_iter().flatten().min()
    }

    /// Meldet globale Tasten an und ab. true: gleich noch einmal versuchen.
    fn sync_keys(&mut self) -> bool {
        let off = BUSY.get() || self.ui.as_ref().is_some_and(|u| u.capturing().is_some());
        let want = if off { vec![] } else { self.app.hotkeys() };
        if want == self.keys || cfg!(test) {
            return false;
        }
        // Eine eben eingefangene Taste ist noch unten und würde sonst sofort auslösen.
        let held = |vk: u16| (unsafe { GetAsyncKeyState(vk as i32) }) < 0;
        if self.keys.is_empty() && want.iter().any(|k| held(k.0)) {
            return true;
        }
        self.drop_keys();
        let mut failed = BTreeSet::new();
        for (i, (vk, _)) in want.iter().enumerate() {
            if unsafe { RegisterHotKey(self.hwnd, i as i32, MOD_NOREPEAT, *vk as u32) }.is_err() {
                failed.insert(*vk);
            }
        }
        if !off {
            self.app.hotkeys_failed(failed);
        }
        self.keys = want;
        false
    }

    fn drop_keys(&mut self) {
        for i in 0..self.keys.len() {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, i as i32);
            }
        }
        self.keys.clear();
    }

    fn event(&mut self, e: Ev) {
        if let Some(ui) = &mut self.ui {
            if !matches!(e, Ev::Key { .. } | Ev::Char(_) | Ev::Leave) {
                ui.mods = mods();
            }
            ui.event(e);
        }
    }
}

fn paint(h: HWND) {
    let mut c = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut c);
    }
    let k = scale(h);
    let Some((again, wake, work, opening)) = with(|w| {
        let again = w.frame(c.right.max(1) as u32, c.bottom.max(1) as u32, k);
        let failed = w.app.hot_failed.clone();
        let keys = w.sync_keys();
        // Eine belegte Taste ist rot zu sehen und bekommt eine Meldung.
        let again = again || w.app.hot_failed != failed;
        let wake = if keys { Some(w.wake().unwrap_or(50).min(50)) } else { w.wake() };
        (again, wake, !w.app.cmds.is_empty(), w.app.pill_opening())
    }) else {
        return;
    };
    if again {
        refresh(h);
    }
    set_wake(h, wake);
    if work {
        post(h, WM_WORK);
    }
    if OPENING.get() && !opening {
        OPENING.set(false);
        follow_shadow(h);
    }
}

fn set_wake(h: HWND, ms: Option<u32>) {
    unsafe {
        match ms {
            Some(ms) => {
                SetTimer(h, T_WAKE, ms, None);
            }
            None => {
                let _ = KillTimer(h, T_WAKE);
            }
        }
    }
}

/// Fällige Arbeit. Ohne sichtbares Fenster wird nicht gezeichnet, aber weiterhin gespeichert.
fn wake(h: HWND) {
    if visible(h) {
        return refresh(h);
    }
    let next = with(|w| {
        w.app.tick();
        w.app.watch_changes();
        let keys = w.sync_keys();
        w.app.wake_in().map(|d| d.as_millis() as u32 + 1).or(keys.then_some(50))
    });
    set_wake(h, next.flatten());
}

fn follow_shadow(h: HWND) {
    let shape = SHAPE.get();
    SHADOW.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(s) = s.as_mut() {
                if OPENING.get() { s.hide() } else { s.follow(h, shape.radius(), scale(h)) }
            }
        }
    });
}

/// Eigene Fenster bei der Wiedergabe aus Bildschirmfotos heraushalten, damit sie nichts verdecken.
fn hide_from_capture(h: HWND, on: bool) {
    let how = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    unsafe {
        let _ = SetWindowDisplayAffinity(h, how);
    }
    SHADOW.with(|s| {
        if let Some(s) = s.try_borrow().ok().as_deref().and_then(|s| s.as_ref()) {
            unsafe {
                let _ = SetWindowDisplayAffinity(s.hwnd(), how);
            }
        }
    });
}

// Gestalt des Fensters

/// Baut das eine Fenster um. Unsichtbar, damit nichts springt.
fn reshape(h: HWND, shape: Shape, show: Show) {
    unsafe {
        let was = SHAPE.get();
        if was == Shape::Main && !IsIconic(h).as_bool() {
            let r = rect(h);
            with(|w| w.home = r);
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY);
        if IsIconic(h).as_bool() {
            // Aus der Taskleiste holen, ohne dass es aufblitzt.
            let cloak = |on: bool| {
                let on = BOOL::from(on);
                let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &on as *const _ as _, 4);
            };
            cloak(true);
            show_window(h, SW_SHOWNOACTIVATE);
            show_window(h, SW_HIDE);
            cloak(false);
        }
        show_window(h, SW_HIDE);

        let ex = WS_EX_NOREDIRECTIONBITMAP
            | match shape {
                Shape::Main => WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
                Shape::Pill => WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                Shape::Small => WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            };
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex.0 as isize);
        if shape == Shape::Small {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        }
        SHAPE.set(shape);
        let (to, motion) = with(|w| {
            w.app.shape = shape;
            w.app.pill_since = Instant::now();
            w.app.solid.clear();
            w.event(Ev::Leave);
            (w.home, w.app.motion)
        })
        .unwrap_or((rect(h), false));
        OPENING.set(shape == Shape::Pill && motion && show == Show::Quiet);
        let to = match shape {
            Shape::Main if MonitorFromRect(&to, MONITOR_DEFAULTTONULL).is_invalid() => home(),
            Shape::Main => to,
            _ => {
                let ((work, k), (at, bottom)) = (monitor(m), corner());
                seat(shape, &work, k, at, bottom)
            }
        };
        let z = if shape == Shape::Main { HWND_NOTOPMOST } else { HWND_TOPMOST };
        place_window(h, Some(z), &to, SWP_FRAMECHANGED | SWP_NOCOPYBITS);
        // Beim Wechsel auf einen anders skalierten Monitor rechnet Windows die Größe um, deshalb noch einmal.
        if rect(h) != to {
            place_window(h, None, &to, SWP_NOCOPYBITS);
        }
        paint(h);
        appear(h, show);
    }
    refresh(h);
}

fn appear(h: HWND, show: Show) {
    match show {
        Show::Hidden => show_window(h, SW_HIDE),
        Show::Minimized => show_window(h, SW_SHOWMINNOACTIVE),
        Show::Quiet => show_window(h, SW_SHOWNOACTIVATE),
        Show::Behind => unsafe {
            let front = GetForegroundWindow();
            let top = GetWindowLongPtrW(front, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            // Hinter einem immer sichtbaren Fenster würde unseres selbst dazu.
            let after = if front.is_invalid() || front == h || top { HWND_NOTOPMOST } else { front };
            let _ = SetWindowPos(h, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            show_window(h, SW_SHOWNA);
        },
        Show::Front => {
            show_window(h, if unsafe { IsIconic(h) }.as_bool() { SW_RESTORE } else { SW_SHOW });
            to_front(h);
        }
    }
}

/// Wie das Fenster gerade dasteht.
fn stance(h: HWND) -> Show {
    unsafe {
        match () {
            _ if !IsWindowVisible(h).as_bool() => Show::Hidden,
            _ if IsIconic(h).as_bool() => Show::Minimized,
            _ if GetForegroundWindow() == h => Show::Front,
            _ => Show::Behind,
        }
    }
}

/// Gibt den Fokus dem Fenster zurück, das vor unserem aktiv war.
fn give_back(h: HWND) {
    unsafe {
        if GetForegroundWindow() != h {
            return;
        }
        let mut n = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        while !n.is_invalid() {
            let ex = GetWindowLongPtrW(n, GWL_EXSTYLE) as u32;
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(n, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let usable = IsWindowVisible(n).as_bool()
                && !IsIconic(n).as_bool()
                && cloaked == 0
                && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
                && GetWindowTextLengthW(n) > 0;
            if usable {
                return to_front(n);
            }
            n = GetWindow(n, GW_HWNDNEXT).unwrap_or_default();
        }
    }
}

/// Fenster öffnen, auch aus dem Infobereich.
fn open_window(h: HWND) {
    if with(|w| {
        w.touched = true;
        matches!(w.app.mode, Mode::Record { .. })
    }) == Some(true)
    {
        return;
    }
    if SHAPE.get() == Shape::Main { appear(h, Show::Front) } else { reshape(h, Shape::Main, Show::Front) }
    refresh(h);
}

/// Schließen heißt: weiter im Infobereich, sofern das so eingestellt ist und dort ein Symbol steht.
fn close(h: HWND) {
    let Some((keep, tray, note)) = with(|w| {
        w.touched = true;
        w.app.flush();
        (w.app.settings.close_to_tray, w.tray.added(), w.app.store.root.join("infobereich.gezeigt"))
    }) else {
        return;
    };
    if !keep {
        return quit(h);
    }
    if !tray {
        // Ohne Symbol käme man nicht mehr an das Fenster.
        return show_window(h, SW_MINIMIZE);
    }
    show_window(h, SW_HIDE);
    with(|w| {
        if let Some(ui) = &mut w.ui {
            ui.g.trim();
        }
        if !note.exists() && std::fs::write(&note, "").is_ok() {
            w.tray.notify(tr("LazyLoop läuft weiter"), tr("Du findest es hier neben der Uhr. Rechtsklick auf das Symbol, um es zu beenden."));
        }
    });
}

fn quit(h: HWND) {
    let parts = with(|w| {
        w.count();
        w.app.flush();
        w.drop_keys();
        (w.player.take(), w.rec.take())
    });
    // Hier wartet die App, bis alles losgelassen ist.
    drop(parts);
    keep_awake(false);
    unsafe {
        let _ = DestroyWindow(h);
    }
}

/// Ist das Fenster nicht zu sehen, kommt die letzte Meldung über den Infobereich.
fn tell(h: HWND) {
    let hidden = !visible(h);
    with(|w| {
        if let Some(t) = w.app.toast.as_ref().filter(|_| hidden) {
            w.tray.notify("LazyLoop", &t.text);
        }
    });
    refresh(h);
}

fn badge() {
    with(|w| {
        let (state, tip) = match &w.app.mode {
            Mode::Idle => (State::Idle, "LazyLoop".to_string()),
            Mode::Record { .. } => (State::Record, tr("LazyLoop nimmt auf").to_string()),
            Mode::Wait { id, .. } | Mode::Play(Playing { id, .. }) => {
                (State::Play, tf!("LazyLoop spielt „{}“ ab", w.app.doc.find(id).map_or("", |m| m.name.as_str())))
            }
        };
        w.tray.set(state, &tip);
    });
}

// Aufnehmen

fn toggle_record(h: HWND) {
    match with(|w| (matches!(w.app.mode, Mode::Idle), matches!(w.app.mode, Mode::Record { .. }))) {
        Some((true, _)) => start_record(h),
        Some((_, true)) => stop_record(h),
        _ => {}
    }
}

fn start_record(h: HWND) {
    give_back(h);
    let target = with(|w| w.app.doc.mac().target.clone()).flatten();
    if let Some(t) = &target {
        focus_target(t);
    }
    let Some(place) = with(|w| w.app.place()) else { return };
    let place = match place {
        Ok(p) => p,
        Err(e) => {
            with(|w| w.app.say(Tone::Bad, e));
            if visible(h) {
                to_front(h);
            }
            return tell(h);
        }
    };
    let Some(ignore) = with(|w| {
        if let Some(ui) = &mut w.ui {
            ui.blur();
        }
        w.app.toast = None;
        w.app.mode = Mode::Record { since: Instant::now(), count: 0 };
        [w.app.settings.record_vk, w.app.settings.play_vk]
    }) else {
        return;
    };
    reshape(h, Shape::Pill, Show::Quiet);
    let caps = input::caps_on();
    match Recorder::start(h, ignore) {
        Ok(r) => {
            with(|w| w.rec = Some((r, caps, place)));
            unsafe {
                SetTimer(h, T_LIVE, 100, None);
            }
        }
        Err(e) => {
            with(|w| {
                w.app.mode = Mode::Idle;
                w.app.log.line(&tf!("Aufnahme nicht möglich: {}", e));
                w.app.say(Tone::Bad, tf!("{} Starte LazyLoop neu und versuch es noch einmal.", e));
            });
            reshape(h, Shape::Main, Show::Front);
        }
    }
    badge();
}

fn stop_record(h: HWND) {
    let rec = with(|w| w.rec.take()).flatten();
    unsafe {
        let _ = KillTimer(h, T_LIVE);
    }
    let got = rec.map(|(r, caps, place)| (r.stop(), caps, place));
    with(|w| {
        w.app.mode = Mode::Idle;
        if let Some((raw, caps, place)) = got {
            let s = &w.app.settings;
            let to_char = |k: Key, shift: bool, altgr: bool, caps: bool| input::to_char(k, shift, altgr, caps);
            let steps = condense(&raw, &Options { moves: s.record_moves, merge_text: s.merge_text, caps, to_char: &to_char });
            w.app.recorded(steps, place);
            w.app.flush();
        }
    });
    badge();
    reshape(h, Shape::Main, Show::Front);
}

// Abspielen

fn keep_awake(on: bool) {
    let on = if on { ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { EXECUTION_STATE(0) };
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | on);
    }
}

/// Taste oder Knopf zum Abspielen. Ohne Id gilt das offene Makro.
fn toggle_play(h: HWND, id: Option<String>) {
    enum Do {
        Start,
        Stop,
        Nothing,
    }
    let what = with(|w| {
        let running = match &w.app.mode {
            Mode::Idle => return Do::Start,
            Mode::Record { .. } => return if id.is_none() { Do::Stop } else { Do::Nothing },
            Mode::Wait { id, .. } | Mode::Play(Playing { id, .. }) => id,
        };
        // Taste eines anderen Makros: erst dieses stoppen, dann jenes starten.
        w.next = id.clone().filter(|i| i != running);
        Do::Stop
    });
    match what {
        Some(Do::Start) => start_play(h, id, None, false),
        Some(Do::Stop) => stop(h),
        _ => {}
    }
}

/// Start von der Befehlszeile oder nach Zeitplan. Läuft schon etwas, startet das Gewünschte danach neu.
/// `quiet`: Ein verstecktes Fenster bleibt auch nach dem Ende versteckt.
fn play_now(h: HWND, id: String, quiet: bool) {
    if with(|w| matches!(w.app.mode, Mode::Record { .. })) == Some(true) {
        stop_record(h);
    }
    let idle = with(|w| {
        let idle = matches!(w.app.mode, Mode::Idle);
        if !idle {
            w.next = Some(id.clone());
        }
        idle
    });
    match idle {
        Some(true) => {
            // Noch nie gezeigt: Nach dem Ende soll das Fenster trotzdem da sein.
            let back = (!quiet && stance(h) == Show::Hidden).then_some((Shape::Main, Show::Behind));
            start_play(h, Some(id), back, false);
        }
        Some(false) => stop(h),
        None => {}
    }
}

fn stop(h: HWND) {
    enum Do {
        Record,
        Wait,
        Nothing,
    }
    let what = with(|w| match &w.app.mode {
        Mode::Record { .. } => Do::Record,
        Mode::Wait { .. } => Do::Wait,
        Mode::Play(_) => {
            if let Some(p) = &w.player {
                p.stop();
            }
            Do::Nothing
        }
        Mode::Idle => Do::Nothing,
    });
    match what {
        Some(Do::Record) => stop_record(h),
        Some(Do::Wait) => finish(h, Done::Stopped, 0),
        _ => {}
    }
}

/// `back` ist der Zustand, in den das Fenster danach zurückkehrt, None merkt sich den jetzigen.
/// `chained`: Ein anderes Makro ist gerade fertig geworden und startet dieses.
fn start_play(h: HWND, id: Option<String>, back: Option<(Shape, Show)>, chained: bool) {
    let m = with(|w| {
        let m = w.app.playable(id.as_deref())?;
        w.app.flush();
        Some(m)
    });
    let Some(m) = m.flatten() else { return tell(h) };
    let back = back.unwrap_or((SHAPE.get(), stance(h)));
    give_back(h);
    let Some((overlay, wait)) = with(|w| {
        if let Some(ui) = &mut w.ui {
            ui.blur();
        }
        let s = &w.app.settings;
        // Mindestens eine Sekunde Abstand, sonst dreht eine Kette leerer Makros durch.
        let (overlay, wait) = (s.overlay, s.countdown_s.max(chained as u32));
        w.chained = chained;
        w.app.toast = None;
        w.app.mode = Mode::Wait { id: m.id, until: Instant::now() + Duration::from_secs(wait as u64) };
        (w.back, w.touched) = (back, false);
        (overlay, wait)
    }) else {
        return;
    };
    match overlay {
        Overlay::Pill => reshape(h, Shape::Pill, Show::Quiet),
        Overlay::Small => reshape(h, Shape::Small, Show::Quiet),
        Overlay::Off => show_window(h, SW_HIDE),
    }
    unsafe {
        SetTimer(h, T_LIVE, 100, None);
    }
    if wait == 0 {
        launch(h);
    }
    badge();
}

fn launch(h: HWND) {
    let go = with(|w| {
        let Mode::Wait { id, .. } = &w.app.mode else { return None };
        let mut m = w.app.doc.find(id)?.clone();
        // Gibt es das nächste Makro nicht mehr, ist dieses das letzte.
        m.next = m.next.filter(|id| w.app.doc.find(id).is_some_and(|m| m.runs()));
        let url = w.app.settings.phone.url.clone();
        let log = w.app.log.clone();
        let frames = live::Frames::new(log.clone());
        let link = Link { hwnd: h.0 as isize, news: w.news.clone(), log, phone: w.phone.clone(), url, frames };
        Some((m, w.app.store.clone(), w.app.settings.clone(), link))
    });
    let Some((m, store, settings, link)) = go.flatten() else {
        return finish(h, Done::Stopped, 0);
    };
    hide_from_capture(h, true);
    keep_awake(settings.keep_awake);
    let (id, repeat) = (m.id.clone(), m.repeat);
    let steps = player::lead(&m).map_or(0, |t| m.tracks[t].steps.len());
    let p = Player::start(m, store, settings, link);
    with(|w| {
        w.app.count(&id, Default::default(), 0, 1);
        w.counted = Instant::now();
        if !w.chained {
            w.reported = Instant::now();
        }
        w.app.mode = Mode::Play(Playing { id, repeat, steps, since: p.started, limit: p.limit, progress: p.progress() });
        w.player = Some(p);
    });
    sound(w!("DeviceConnect"));
    refresh(h);
}

/// Zehnmal pro Sekunde während Aufnahme und Wiedergabe, und sofort, wenn die Wiedergabe etwas meldet.
fn live(h: HWND, draw: bool) {
    enum Do {
        Launch,
        Finish(Option<Player>, Done, u32),
        Nothing,
    }
    let what = with(|w| {
        w.news.store(false, Ordering::Release);
        match &mut w.app.mode {
            Mode::Record { count, .. } => *count = Recorder::count(),
            Mode::Wait { until, .. } if Instant::now() >= *until => return Do::Launch,
            Mode::Play(p) => {
                let Some(player) = &w.player else { return Do::Finish(None, Done::Stopped, 0) };
                p.progress = player.progress();
                if let Some(d) = p.progress.done.clone() {
                    let rounds = p.progress.round;
                    w.count();
                    return Do::Finish(w.player.take(), d, rounds);
                }
            }
            _ => {}
        }
        Do::Nothing
    });
    match what {
        Some(Do::Launch) => launch(h),
        Some(Do::Finish(p, d, rounds)) => {
            drop(p);
            finish(h, d, rounds);
        }
        _ => {}
    }
    // Bei jedem Schritt eines schnellen Makros zu zeichnen, kostet das Spiel Bilder.
    if draw && visible(h) {
        refresh(h);
    }
}

fn finish(h: HWND, d: Done, rounds: u32) {
    unsafe {
        let _ = KillTimer(h, T_LIVE);
    }
    hide_from_capture(h, false);
    keep_awake(false);
    let Some((own, then, (shape, show), touched)) = with(|w| {
        let was = match std::mem::replace(&mut w.app.mode, Mode::Idle) {
            Mode::Play(p) => w.app.doc.find(&p.id).and_then(|m| m.next.clone()),
            _ => None,
        };
        w.app.finished(&d, rounds);
        // Ein eigener Befehl geht vor, danach kommt, was im Makro eingestellt ist.
        let then = was.filter(|id| matches!(d, Done::Finished | Done::TimeUp) && w.app.doc.find(id).is_some_and(|m| m.runs()));
        (w.next.take(), then, w.back, w.touched)
    }) else {
        return;
    };
    let chained = own.is_none();
    let next = own.or(then);
    badge();
    if next.is_none() {
        sound(if matches!(d, Done::Failed(_)) { w!("SystemHand") } else { w!("DeviceDisconnect") });
    }
    if let Some(id) = next {
        return start_play(h, Some(id), Some((shape, show)), chained);
    }
    if !touched {
        // Wer selbst gestoppt hat, landet wieder da, wo er war. Sonst nie dazwischendrängen.
        let show = match show {
            Show::Front if d != Done::Stopped => Show::Quiet,
            s if shape != Shape::Main && s != Show::Hidden => Show::Quiet,
            s => s,
        };
        reshape(h, shape, show);
    }
    tell(h);
}

/// Die Pille liegt im Weg: ans andere Ende des Bildschirms. Das große Fenster wird zur Pille.
fn make_room(h: HWND, x: i32, y: i32) {
    let r = rect(h);
    if !visible(h) || !inside(&r, x, y) {
        return;
    }
    if SHAPE.get() == Shape::Main {
        // Nach dem Ende kommt das Fenster dann wieder dahin, wo es vor dem Start war.
        let small = with(|w| {
            w.touched = false;
            w.app.settings.overlay == Overlay::Small
        }) == Some(true);
        return reshape(h, if small { Shape::Small } else { Shape::Pill }, Show::Quiet);
    }
    let (work, k) = monitor(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY) });
    let bottom = (r.top + r.bottom) / 2 < (work.top + work.bottom) / 2;
    place_window(h, None, &seat(SHAPE.get(), &work, k, corner().0, bottom), SET_WINDOW_POS_FLAGS(0));
}

// Zeitplan, Statistik und Zwischenstand

/// So viele Minuten später startet ein verpasstes Makro noch, zum Beispiel nach dem Aufwachen des PCs.
const LATE: u32 = 15;

/// Alle paar Sekunden, die Arbeit fällt einmal je Minute an.
fn clock(h: HWND) {
    let due = with(|w| {
        let due = w.app.settings.update && Instant::now() >= w.look_at;
        if due {
            w.look_at = Instant::now() + LOOK_EVERY;
        }
        due
    });
    if due == Some(true) {
        look(h);
    }
    let now = stats::week_minute();
    if BUSY.get() || with(|w| w.minute == now) != Some(false) {
        return;
    }
    let start = with(|w| {
        let from = std::mem::replace(&mut w.minute, now);
        w.tick(from, now)
    });
    if let Some(id) = start.flatten() {
        play_now(h, id, true);
    }
    if !visible(h) {
        // Sonst speichert es erst das nächste Bild.
        wake(h);
    }
}

/// Sucht im Hintergrund nach einer neuen Version und legt sie bereit.
fn look(h: HWND) {
    let free = with(|w| {
        let free = !w.app.update.busy() && !matches!(w.app.update, Update::Ready(_));
        if free {
            w.app.update = Update::Search;
        }
        free
    });
    if free != Some(true) || cfg!(test) {
        return;
    }
    let to = h.0 as isize;
    let tell = move |u| {
        *NEWS.lock().unwrap_or_else(|e| e.into_inner()) = Some(u);
        post(hwnd(to), WM_UPDATE);
    };
    if std::thread::Builder::new().name("update".into()).spawn(move || update::run(tell)).is_err() {
        with(|w| w.app.update = Update::Unknown);
    }
}

/// Beendet LazyLoop und startet es gleich wieder, dann mit der neuen Version.
fn restart(h: HWND) {
    let idle = with(|w| {
        let idle = matches!(w.app.mode, Mode::Idle);
        if !idle {
            w.app.say(Tone::Info, tr("Das geht erst, wenn gerade nichts läuft."));
        }
        idle
    });
    if idle == Some(true) {
        AGAIN.set(Some(visible(h)));
        quit(h);
    }
}

impl Win {
    /// Geht die Minuten der Woche nach `from` bis `now` durch und liefert das Makro, das laut Zeitplan
    /// jetzt startet.
    fn tick(&mut self, from: u32, now: u32) -> Option<String> {
        self.count();
        let s = &self.app.settings.phone;
        if let (Mode::Play(p), true) = (&self.app.mode, s.every_h > 0 && !s.url.is_empty()) {
            if self.reported.elapsed() >= Duration::from_secs(s.every_h as u64 * 3600) {
                self.reported = Instant::now();
                let name = self.app.doc.find(&p.id).map_or("", |m| m.name.as_str());
                let text = format!("{name}: {}", self.app.report(&p.id));
                send(&self.phone, &s.url, &self.app.log, text, None);
            }
        }
        let mut start: Option<&Macro> = None;
        for t in stats::minutes(from, now) {
            for m in self.app.doc.macros.iter().filter(|m| m.plan.due(t / stats::DAY, t % stats::DAY)) {
                // Am Ende der Sommerzeit gibt es eine Stunde zweimal.
                let key = (m.id.clone(), m.plan.minute);
                if self.planned.get(&key).is_some_and(|p| p.elapsed() < Duration::from_secs(3 * 3600)) {
                    continue;
                }
                self.planned.insert(key, Instant::now());
                let line = match (&self.app.mode, start) {
                    _ if stats::minutes(t, now).len() as u32 > LATE => tf!("Zeitplan: „{}“ wurde verpasst", m.name),
                    (Mode::Record { .. }, _) => tf!("Zeitplan: „{}“ fällt aus, weil gerade aufgenommen wird", m.name),
                    (Mode::Play(p), _) if p.id == m.id => tf!("Zeitplan: „{}“ läuft schon", m.name),
                    _ if !m.runs() => tf!("Zeitplan: „{}“ hat keine Schritte", m.name),
                    (_, Some(s)) => tf!("Zeitplan: „{}“ fällt aus, weil zur selben Zeit „{}“ startet", m.name, s.name),
                    _ => {
                        start = Some(m);
                        tf!("Zeitplan startet „{}“", m.name)
                    }
                };
                self.app.log.line(&line);
            }
        }
        start.map(|m| m.id.clone())
    }
}

// Befehle aus der Oberfläche

fn work(h: HWND) {
    while !BUSY.get() {
        let c = with(|w| if w.app.cmds.is_empty() { None } else { Some(w.app.cmds.remove(0)) });
        let Some(c) = c.flatten() else { break };
        run(h, c);
    }
    while !BUSY.get() {
        let o = with(|w| if w.orders.is_empty() { None } else { Some(w.orders.remove(0)) });
        let Some(o) = o.flatten() else { break };
        obey(h, o);
    }
    refresh(h);
}

fn run(h: HWND, c: Cmd) {
    match c {
        Cmd::Close => close(h),
        Cmd::Minimize => show_window(h, SW_MINIMIZE),
        Cmd::Pill(true) => reshape(h, Shape::Pill, Show::Quiet),
        Cmd::Pill(false) => reshape(h, Shape::Main, Show::Front),
        Cmd::Record => toggle_record(h),
        Cmd::Play => toggle_play(h, None),
        Cmd::Stop => stop(h),
        Cmd::Pick(p) => pick(h, p),
        Cmd::Test(i) => test(h, i),
        Cmd::Folder => {
            if let Some(root) = with(|w| w.app.store.root.clone()) {
                unsafe {
                    ShellExecuteW(h, w!("open"), &HSTRING::from(root.as_path()), None, None, SW_SHOWNORMAL);
                }
            }
        }
        Cmd::Export(i) => {
            let Some(name) = with(|w| w.app.export_name(i)) else { return };
            if let Some(p) = modal(|| ask_save(h, &name)) {
                with(|w| w.app.export_macro(i, &p));
            }
        }
        Cmd::ExportAll => {
            if let Some(dir) = modal(|| ask_folder(h, tr("Ordner für alle Makros wählen"))) {
                with(|w| w.app.export_all(&dir));
            }
        }
        Cmd::Update => look(h),
        Cmd::Restart => restart(h),
        Cmd::ImportMacro => {
            let list = modal(|| ask_open(h, tr("Makro importieren"), tr("LazyLoop-Makro"), "*.lazyloop", true));
            with(|w| w.app.import_macros(&list));
        }
        Cmd::ImportPics => {
            let list = modal(|| ask_open(h, tr("Bilder importieren"), tr("PNG-Bild"), "*.png", true));
            with(|w| w.app.import_pics(&list));
        }
        Cmd::Trash(file) => {
            let Some(path) = with(|w| w.app.store.image(&file)) else { return };
            let ok = modal(|| to_trash(h, &path)) && !path.exists();
            with(|w| w.app.trashed(&file, ok));
        }
        Cmd::AddConfigs => {
            let list = modal(|| ask_open(h, tr("Configs hinzufügen"), tr("LazyLoop-Makro"), "*.lazyloop", true));
            with(|w| w.app.add_configs(&list));
        }
        Cmd::TrashConfig(file) => {
            let Some(path) = with(|w| w.app.store.config(&file)) else { return };
            let ok = modal(|| to_trash(h, &path)) && !path.exists();
            with(|w| w.app.config_trashed(&file, ok));
        }
        Cmd::Reveal(path) => {
            let args = HSTRING::from(format!("/select,\"{}\"", path.display()));
            unsafe {
                ShellExecuteW(h, w!("open"), w!("explorer.exe"), &args, None, SW_SHOWNORMAL);
            }
        }
        Cmd::PhoneTest => {
            let to = h.0 as isize;
            let done = move |r| {
                *TESTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                post(hwnd(to), WM_PHONE);
            };
            with(|w| {
                w.app.testing = true;
                let text = tr("Das ist eine Probe von LazyLoop. Ab jetzt hörst du von deinen Makros.").to_string();
                w.phone.send(Note { url: w.app.settings.phone.url.clone(), text, photo: None, retry: false, done: Some(Box::new(done)) });
            });
        }
        Cmd::Autostart(on) => {
            let ok = cfg!(test) || set_autostart(on);
            with(|w| {
                if ok {
                    w.app.autostart = on;
                } else {
                    w.app.say(Tone::Bad, tr("Windows hat das nicht erlaubt. Vielleicht verbietet es eine Richtlinie."));
                }
            });
        }
    }
}

/// Führt etwas mit eigener Nachrichtenschleife aus, ohne dass Befehle dazwischenkommen.
fn modal<T>(f: impl FnOnce() -> T) -> T {
    BUSY.set(true);
    let r = f();
    BUSY.set(false);
    r
}

fn focus_target(t: &Target) {
    if window::focus(t) {
        // Dem Fenster Zeit geben, sich neu zu zeichnen.
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Blendet LazyLoop aus, damit der Bildschirm frei ist, und holt es danach zurück.
/// None: Das gebundene Fenster ist nicht da, die Meldung dazu steht schon.
fn aside<T>(h: HWND, f: impl FnOnce() -> T) -> Option<T> {
    if with(|w| matches!(w.app.mode, Mode::Idle)) != Some(true) {
        with(|w| w.app.say(Tone::Info, tr("Stopp zuerst die Wiedergabe, dann geht es hier weiter.")));
        return None;
    }
    let target = with(|w| w.app.doc.mac().target.clone()).flatten();
    BUSY.set(true);
    if let Some(t) = &target {
        focus_target(t);
    }
    let out = match with(|w| w.app.place().err()).flatten() {
        Some(e) => {
            with(|w| w.app.say(Tone::Bad, e));
            None
        }
        None => {
            show_window(h, SW_HIDE);
            unsafe {
                let _ = DwmFlush();
                let _ = DwmFlush();
            }
            std::thread::sleep(Duration::from_millis(40));
            Some(f())
        }
    };
    BUSY.set(false);
    appear(h, if SHAPE.get() == Shape::Main { Show::Front } else { Show::Quiet });
    out
}

fn pick(h: HWND, p: Pick) {
    enum Got {
        Point((i32, i32)),
        Drag((i32, i32), (i32, i32)),
        Rect(Area, Frame),
        Color((i32, i32), [u8; 3]),
    }
    let point = |s: &str| snip::pick_point(s).map(Got::Point);
    let area = |s: &str| snip::pick_rect(s).map(|(a, f)| Got::Rect(a, f));
    let color = || snip::pick_color(tr("Klick auf die Farbe, die erkannt werden soll")).map(|(p, c)| Got::Color(p, c));
    let got = aside(h, || match p {
        Pick::NewClick => point(tr("Klick auf die Stelle, die angeklickt werden soll")),
        Pick::Point(_) => point(tr("Klick auf die neue Stelle")),
        Pick::NewDrag => {
            let a = snip::pick_point(tr("Klick auf den Punkt, an dem das Ziehen beginnt"))?;
            let b = snip::pick_point(tr("Klick auf den Punkt, an dem losgelassen wird"))?;
            Some(Got::Drag(a, b))
        }
        Pick::DragFrom(_) => point(tr("Klick auf den Punkt, an dem das Ziehen beginnt")),
        Pick::DragTo(_) => point(tr("Klick auf den Punkt, an dem losgelassen wird")),
        Pick::Area(_) | Pick::CaseArea(..) => area(tr("Zieh einen Rahmen um den Bereich, in dem gesucht werden soll")),
        Pick::NewNumber | Pick::CaseNumber(..) => area(tr("Zieh einen Rahmen eng um die Zahl")),
        Pick::NewColor | Pick::Color(_) | Pick::CaseColor(..) => color(),
        _ => area(tr("Zieh einen Rahmen um das Bild, das erkannt werden soll")),
    });
    if let Some(Some(got)) = got {
        with(|w| match got {
            Got::Point(at) => w.app.picked_point(p, at),
            Got::Drag(a, b) => w.app.picked_drag(a, b),
            Got::Rect(a, f) => w.app.picked_rect(p, a, &f),
            Got::Color(at, c) => w.app.picked_color(p, at, c),
        });
    }
}

fn test(h: HWND, i: usize) {
    let Some(Some((tone, text, marks))) = aside(h, || with(|w| w.app.test(i))) else { return };
    with(|w| w.app.say(tone, text));
    for (a, label) in marks {
        snip::flash(a, &label);
    }
}

/// Auftrag von der Befehlszeile, auch von einer zweiten Instanz.
fn obey(h: HWND, o: Order) {
    let mut last = None;
    for p in &o.import {
        last = with(|w| w.app.import_macro(p)).flatten().or(last);
    }
    let Some(name) = o.start else {
        if !o.quiet {
            open_window(h);
        }
        return;
    };
    let id = with(|w| {
        // Gleicher Name wie das eben importierte Makro: Dann ist dieses gemeint.
        let fresh = last.filter(|id| *id == name || w.app.doc.find(id).is_some_and(|m| m.name == name));
        let id = fresh.or_else(|| w.app.doc.lookup(&name).map(|m| m.id.clone()));
        if id.is_none() {
            w.app.log.line(&tf!("Start nicht möglich, es gibt kein Makro „{}“", name));
            w.app.say(Tone::Bad, tf!("Ein Makro namens „{}“ gibt es nicht.", name));
        }
        id
    });
    match id.flatten() {
        Some(id) => play_now(h, id, o.quiet),
        None => open_window(h),
    }
}

// Dialoge

fn path_of(i: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let p: PWSTR = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

fn ask_open(h: HWND, title: &str, kind: &str, spec: &str, many: bool) -> Vec<PathBuf> {
    let ask = || -> Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let (kind, spec) = (HSTRING::from(kind), HSTRING::from(spec));
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(kind.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }])?;
            d.SetTitle(&HSTRING::from(title))?;
            let more = if many { FOS_ALLOWMULTISELECT } else { FILEOPENDIALOGOPTIONS(0) };
            d.SetOptions(d.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | more)?;
            d.Show(h)?;
            let r = d.GetResults()?;
            Ok((0..r.GetCount()?).filter_map(|i| path_of(&r.GetItemAt(i).ok()?)).collect())
        }
    };
    ask().unwrap_or_default()
}

fn ask_folder(h: HWND, title: &str) -> Option<PathBuf> {
    let ask = || -> Result<IShellItem> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetTitle(&HSTRING::from(title))?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            d.Show(h)?;
            d.GetResult()
        }
    };
    ask().ok().and_then(|i| path_of(&i))
}

fn ask_save(h: HWND, name: &str) -> Option<PathBuf> {
    let ask = || -> Result<IShellItem> {
        unsafe {
            let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            let kind = HSTRING::from(tr("LazyLoop-Makro"));
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(kind.as_ptr()), pszSpec: w!("*.lazyloop") }])?;
            d.SetDefaultExtension(w!("lazyloop"))?;
            d.SetTitle(&HSTRING::from(tr("Makro exportieren")))?;
            d.SetFileName(&HSTRING::from(name))?;
            d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
            d.Show(h)?;
            d.GetResult()
        }
    };
    ask().ok().and_then(|i| path_of(&i))
}

/// In den Papierkorb. Ginge das nicht, fragt Windows nach, statt endgültig zu löschen.
fn to_trash(h: HWND, path: &Path) -> bool {
    let mut from: Vec<u16> = HSTRING::from(path).as_wide().to_vec();
    from.extend([0, 0]);
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW {
        hwnd: h,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 }
}

fn dropped(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..n)
            .map(|i| {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let len = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                PathBuf::from(String::from_utf16_lossy(&buf[..len]))
            })
            .collect();
        DragFinish(drop);
        files
    }
}

fn tray_menu(h: HWND, x: i32, y: i32) {
    if BUSY.get() {
        return;
    }
    let Some((idle, recording, can, name, new)) = with(|w| {
        let m = w.app.doc.mac();
        let (idle, rec) = (matches!(w.app.mode, Mode::Idle), matches!(w.app.mode, Mode::Record { .. }));
        let new = if let Update::Ready(v) = &w.app.update { Some(v.clone()) } else { None };
        (idle, rec, m.runs(), m.name.replace('&', "&&"), new)
    }) else {
        return;
    };
    let on = |yes: bool| if yes { MF_STRING } else { MF_STRING | MF_GRAYED };
    let play = if idle || recording { tf!("„{}“ abspielen", name) } else { tr("Stoppen").into() };
    let record = if recording { tr("Aufnahme beenden") } else { tr("Aufnehmen") };
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, on: MENU_ITEM_FLAGS, s: &str| {
            let _ = AppendMenuW(menu, on, id, &HSTRING::from(s));
        };
        add(1, on(!recording), tr("Öffnen"));
        add(2, on(!recording && (can || !idle)), &play);
        add(3, on(idle || recording), record);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        if let Some(v) = &new {
            add(5, on(idle), &tf!("Auf {} aktualisieren", v));
        }
        add(4, MF_STRING, tr("Beenden"));
        let _ = SetMenuDefaultItem(menu, 1, 0);
        // Ohne Vordergrund ginge das Menü bei einem Klick daneben nicht zu.
        let _ = SetForegroundWindow(h);
        let cmd = modal(|| TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, x, y, 0, h, None).0);
        // Weckt auch, was während des Menüs liegen geblieben ist.
        post(h, WM_WORK);
        let _ = DestroyMenu(menu);
        cmd
    };
    match cmd {
        1 => open_window(h),
        2 => toggle_play(h, None),
        3 => toggle_record(h),
        4 => quit(h),
        5 => restart(h),
        _ => {}
    }
}

// Nachrichten

/// None: Windows soll die Nachricht selbst behandeln.
fn handle(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let done = Some(LRESULT(0));
    let at = || {
        let k = scale(h);
        (low(lp.0) as f32 / k, high(lp.0) as f32 / k)
    };
    let input = |e: Ev| {
        with(|w| w.event(e));
        refresh(h);
    };
    match msg {
        // Der ganze Rahmen gehört uns.
        WM_NCCALCSIZE if wp.0 != 0 => done,
        WM_NCPAINT => done,
        WM_NCACTIVATE => Some(unsafe { DefWindowProcW(h, msg, wp, LPARAM(-1)) }),
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_PAINT => {
            // Nicht ValidateRect: Das lässt bei einem versteckten Fenster manchmal alles ungültig, und es malt endlos.
            unsafe {
                let mut p = PAINTSTRUCT::default();
                BeginPaint(h, &mut p);
                let _ = EndPaint(h, &p);
            }
            paint(h);
            done
        }
        WM_SIZE => {
            if wp.0 as u32 != SIZE_MINIMIZED && visible(h) {
                paint(h);
            }
            done
        }
        WM_WINDOWPOSCHANGED => {
            follow_shadow(h);
            None
        }
        WM_GETMINMAXINFO => {
            let i = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            let k = scale(h);
            let (w, he) = if SHAPE.get() == Shape::Main { (MIN_W, MIN_H) } else { (80.0, 24.0) };
            i.ptMinTrackSize = POINT { x: (w * k) as i32, y: (he * k) as i32 };
            done
        }
        WM_DPICHANGED => {
            let r = unsafe { *(lp.0 as *const RECT) };
            place_window(h, None, &r, SWP_NOCOPYBITS);
            refresh(h);
            done
        }
        WM_DISPLAYCHANGE => {
            if SHAPE.get() != Shape::Main {
                let (work, k) = monitor(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY) });
                let (at, bottom) = corner();
                place_window(h, None, &seat(SHAPE.get(), &work, k, at, bottom), SET_WINDOW_POS_FLAGS(0));
            }
            None
        }
        WM_NCHITTEST => Some(LRESULT(hit_test(h, low(lp.0), high(lp.0)) as isize)),
        WM_NCLBUTTONDOWN if wp.0 == HTCAPTION as usize => {
            // Ein Klick ins Leere beendet Eingaben, auch wenn er das Fenster bewegt.
            input(Ev::Down(-1.0e4, -1.0e4));
            input(Ev::Up(-1.0e4, -1.0e4));
            None
        }
        WM_NCLBUTTONDBLCLK | WM_NCRBUTTONDOWN | WM_NCRBUTTONUP => done,
        WM_MOUSEACTIVATE if SHAPE.get() != Shape::Main => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_ACTIVATE => {
            let on = wp.0 & 0xFFFF != 0 && visible(h);
            with(|w| {
                w.app.activate(on);
                if !on && w.ui.as_ref().is_some_and(|u| u.capturing().is_some()) {
                    w.event(Ev::Down(-1.0e4, -1.0e4));
                    w.event(Ev::Up(-1.0e4, -1.0e4));
                }
                if on && !w.app.hot_failed.is_empty() {
                    // Vielleicht ist die Taste inzwischen frei.
                    w.drop_keys();
                }
            });
            refresh(h);
            None
        }
        WM_SETCURSOR if lp.0 as u32 & 0xFFFF == HTCLIENT => {
            let c = with(|w| w.ui.as_ref().map(|u| u.cursor())).flatten().unwrap_or(IDC_ARROW);
            unsafe {
                if let Ok(c) = LoadCursorW(None, c) {
                    SetCursor(c);
                }
            }
            Some(LRESULT(1))
        }
        WM_MOUSEMOVE => {
            if with(|w| !std::mem::replace(&mut w.tracking, true)) == Some(true) {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
            }
            let (x, y) = at();
            input(Ev::Move(x, y));
            done
        }
        WM_MOUSELEAVE => {
            with(|w| w.tracking = false);
            input(Ev::Leave);
            done
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            unsafe {
                SetCapture(h);
            }
            with(|w| w.down = true);
            let (x, y) = at();
            input(if msg == WM_LBUTTONDOWN { Ev::Down(x, y) } else { Ev::Double(x, y) });
            done
        }
        WM_LBUTTONUP => {
            with(|w| w.down = false);
            let (x, y) = at();
            input(Ev::Up(x, y));
            unsafe {
                let _ = ReleaseCapture();
            }
            done
        }
        WM_CAPTURECHANGED => {
            // Ein anderes Fenster hat sich die Maus geholt, das Loslassen kommt nie an.
            if with(|w| std::mem::take(&mut w.down)) == Some(true) {
                input(Ev::Up(-1.0e4, -1.0e4));
            }
            done
        }
        WM_RBUTTONDOWN => {
            let (x, y) = at();
            input(Ev::RightDown(x, y));
            done
        }
        WM_MOUSEWHEEL => {
            input(Ev::Wheel(high(wp.0 as isize) as f32 / 120.0));
            done
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let vk = wp.0 as u16;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let sys = msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP;
            let caught = with(|w| w.ui.as_ref().is_some_and(|u| u.capturing().is_some())) == Some(true);
            input(Ev::Key { vk, scan: (lp.0 >> 16 & 0xFF) as u16, ext: lp.0 & 1 << 24 != 0, down, mods: mods() });
            // F10 würde sonst das Fenstermenü ansteuern.
            if sys && !caught && vk != VK_F10.0 { None } else { done }
        }
        WM_CHAR => {
            let u = wp.0 as u16;
            let c = with(|w| match (w.high.take(), u) {
                (_, 0xD800..=0xDBFF) => {
                    w.high = Some(u);
                    None
                }
                (Some(a), _) => char::decode_utf16([a, u]).next().and_then(|c| c.ok()),
                _ => char::from_u32(u as u32),
            });
            if let Some(c) = c.flatten() {
                input(Ev::Char(c));
            }
            done
        }
        WM_SYSCHAR if wp.0 != b' ' as usize => done,
        // Alt allein soll nicht in ein unsichtbares Menü führen.
        WM_SYSCOMMAND if wp.0 as u32 & 0xFFF0 == SC_KEYMENU && lp.0 == 0 => done,
        WM_HOTKEY => {
            if !BUSY.get() {
                match with(|w| w.keys.get(wp.0).map(|k| k.1.clone())).flatten() {
                    Some(Hot::Record) => toggle_record(h),
                    Some(Hot::Play) => toggle_play(h, None),
                    Some(Hot::Macro(id)) => toggle_play(h, Some(id)),
                    None => {}
                }
            }
            done
        }
        WM_TIMER => {
            match wp.0 {
                T_WAKE => wake(h),
                T_LIVE => live(h, true),
                T_TRAY => add_tray(h),
                T_CLOCK => clock(h),
                _ => return None,
            }
            done
        }
        WM_PLAYER => {
            live(h, false);
            done
        }
        WM_WORK => {
            work(h);
            done
        }
        WM_ROOM => {
            make_room(h, wp.0 as u32 as i32, lp.0 as i32);
            done
        }
        WM_PHONE => {
            let r = TESTED.lock().unwrap_or_else(|e| e.into_inner()).take();
            with(|w| {
                w.app.testing = false;
                match r {
                    Some(Ok(())) => w.app.say(Tone::Good, tr("Verschickt. Schau auf dein Handy.")),
                    Some(Err(e)) => w.app.say(Tone::Bad, e),
                    None => {}
                }
            });
            refresh(h);
            done
        }
        WM_UPDATE => {
            if let Some(u) = NEWS.lock().unwrap_or_else(|e| e.into_inner()).take() {
                with(|w| {
                    if matches!(u, Update::Failed(_)) {
                        w.look_at = Instant::now() + LOOK_AGAIN;
                    }
                    w.app.updated(u);
                });
            }
            refresh(h);
            done
        }
        WM_TRAY => {
            match lp.0 as u32 & 0xFFFF {
                WM_CONTEXTMENU => tray_menu(h, low(wp.0 as isize), high(wp.0 as isize)),
                NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK if !BUSY.get() => open_window(h),
                _ => {}
            }
            done
        }
        WM_COPYDATA => {
            let d = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            if d.dwData != ORDER || d.cbData > 1 << 20 || (d.lpData.is_null() && d.cbData > 0) {
                return done;
            }
            let bytes = if d.cbData == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) } };
            let o = Order::decode(&String::from_utf8_lossy(bytes));
            // Erst antworten, dann ausführen.
            let ok = with(|w| w.orders.push(o)).is_some();
            post(h, WM_WORK);
            Some(LRESULT(ok as isize))
        }
        WM_DROPFILES => {
            let files = dropped(HDROP(wp.0 as *mut c_void));
            with(|w| w.app.dropped(files));
            refresh(h);
            done
        }
        WM_SETTINGCHANGE => {
            let dark = system_dark();
            with(|w| {
                w.system_dark = dark;
                if let Some(ui) = &mut w.ui {
                    ui.settings_changed();
                }
            });
            refresh(h);
            None
        }
        WM_CLOSE => {
            // Pille und Anzeige haben keinen Schließen-Knopf, hier will also jemand das Programm beenden.
            if BUSY.get() {
                return done;
            }
            if SHAPE.get() == Shape::Main { close(h) } else { quit(h) }
            done
        }
        WM_ENDSESSION => {
            if wp.0 != 0 {
                quit(h);
            }
            done
        }
        WM_DESTROY => {
            // Erst herausnehmen, dann freigeben: Beim Aufräumen kommen noch Nachrichten an.
            let shadow = SHADOW.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.take()));
            let win = WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.take()));
            drop((shadow, win));
            unsafe { PostQuitMessage(0) };
            done
        }
        m if m != 0 && m == TASKBAR.get() => {
            add_tray(h);
            done
        }
        _ => None,
    }
}

fn hit_test(h: HWND, sx: i32, sy: i32) -> u32 {
    if SHAPE.get() == Shape::Small {
        return HTTRANSPARENT as u32;
    }
    let (r, k) = (rect(h), scale(h));
    let (x, y) = (sx - r.left, sy - r.top);
    if SHAPE.get() == Shape::Main {
        if let Some(e) = edge_at(x, y, r.right - r.left, r.bottom - r.top, (EDGE * k) as i32) {
            return e;
        }
    }
    let drag = with(|w| {
        let menu = w.ui.as_ref().is_some_and(|u| u.menu_open());
        !menu && w.app.drag_at(x as f32 / k, y as f32 / k)
    });
    if drag == Some(true) { HTCAPTION } else { HTCLIENT }
}

/// Symbol anmelden. Beim Hochfahren ist die Taskleiste manchmal noch nicht so weit.
fn add_tray(h: HWND) {
    unsafe {
        if with(|w| w.tray.add()) == Some(true) {
            let _ = KillTimer(h, T_TRAY);
        } else {
            SetTimer(h, T_TRAY, 3000, None);
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| handle(h, msg, wp, lp))) {
        Ok(Some(r)) => r,
        Ok(None) => DefWindowProcW(h, msg, wp, lp),
        Err(_) => {
            // Was passiert ist, steht schon im Protokoll. Mit frischer Zeichenfläche weiter.
            BUSY.set(false);
            with(|w| w.ui = None);
            DefWindowProcW(h, msg, wp, lp)
        }
    }
}

// Start

fn create(home: &RECT) -> Result<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let h = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW,
            CLASS,
            w!("LazyLoop"),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_SYSMENU,
            home.left,
            home.top,
            home.right - home.left,
            home.bottom - home.top,
            None,
            None,
            inst,
            None,
        )?;
        // Ecken, Rand und Übergänge zeichnen wir selbst.
        let set = |what: DWMWINDOWATTRIBUTE, v: u32| {
            let _ = DwmSetWindowAttribute(h, what, &v as *const u32 as _, 4);
        };
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
        set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        Ok(h)
    }
}

/// Läuft LazyLoop schon, bekommt die laufende Instanz den Auftrag.
fn hand_over(o: &Order) {
    unsafe {
        let mut h = HWND::default();
        for _ in 0..50 {
            h = FindWindowW(CLASS, None).unwrap_or_default();
            if !h.is_invalid() {
                break;
            }
            // Die andere Instanz startet vielleicht gerade erst.
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let data = o.encode();
        let d = COPYDATASTRUCT { dwData: ORDER, cbData: data.len() as u32, lpData: data.as_ptr() as *mut c_void };
        let mut answer = 0usize;
        if !h.is_invalid() {
            SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer));
        }
        if answer != 1 {
            message(HWND::default(), tr("LazyLoop läuft schon, reagiert aber nicht. Beende es über das Symbol neben der Uhr oder im Task-Manager und starte es dann neu."));
        }
    }
}

fn start(o: Order) -> Result<()> {
    unsafe {
        OleInitialize(None)?;
        TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let home = home();
        let h = create(&home)?;
        let win = Win::new(h, Store::open(), home);
        let log = win.app.log.clone();
        std::panic::set_hook(Box::new(move |p| log.line(&tf!("Interner Fehler: {}", p))));
        win.app.log.line(&tf!("LazyLoop {} gestartet", env!("CARGO_PKG_VERSION")));
        let hidden = win.app.settings.start_hidden;
        WIN.with(|w| *w.borrow_mut() = Some(win));
        with(|w| w.app.autostart = autostart());
        SetTimer(h, T_CLOCK, 15_000, None);
        std::thread::spawn(update::tidy);
        if let Ok(s) = Shadow::new() {
            SHADOW.with(|w| *w.borrow_mut() = Some(s));
        }
        for (kind, side) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let icon = tray::app_icon(GetSystemMetricsForDpi(side, GetDpiForWindow(h)).max(16) as u32);
            SendMessageW(h, WM_SETICON, WPARAM(kind as usize), LPARAM(icon.0 as isize));
        }
        // Läuft LazyLoop als Administrator, käme die Nachricht des Explorers sonst nicht durch.
        let _ = ChangeWindowMessageFilterEx(h, TASKBAR.get(), MSGFLT_ALLOW, None);
        DragAcceptFiles(h, true);
        add_tray(h);
        paint(h);
        if o == Order::default() {
            if !hidden {
                appear(h, Show::Front);
            }
        } else {
            with(|w| w.orders.push(o));
            post(h, WM_WORK);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Ok(())
    }
}

fn main() {
    let order = Order::parse(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()));
    let only = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        lang::set(None);
        // Bleibt bis zum Ende offen, Windows gibt ihn mit dem Prozess frei.
        match CreateMutexW(None, false, w!("LazyLoop-Instanz")) {
            Ok(m) if GetLastError() != ERROR_ALREADY_EXISTS => m,
            _ => return hand_over(&order),
        }
    };
    if let Err(e) = start(order) {
        message(HWND::default(), &tf!("LazyLoop konnte nicht starten: {}", e.message()));
    }
    if let Some(shown) = AGAIN.take() {
        // Erst den Platz räumen, sonst hielte sich die neue Instanz für die zweite.
        unsafe {
            let _ = CloseHandle(only);
        }
        if !update::relaunch(&[if shown { "--show" } else { "--tray" }]) {
            message(HWND::default(), tr("Der Neustart hat nicht geklappt. Starte LazyLoop bitte selbst wieder."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners() {
        let e = |x, y| edge_at(x, y, 1000, 600, 7);
        assert_eq!((e(3, 300), e(996, 300), e(500, 2), e(500, 596)), (Some(HTLEFT), Some(HTRIGHT), Some(HTTOP), Some(HTBOTTOM)));
        assert_eq!((e(2, 12), e(12, 2), e(990, 1)), (Some(HTTOPLEFT), Some(HTTOPLEFT), Some(HTTOPRIGHT)));
        assert_eq!((e(1, 590), e(999, 599)), (Some(HTBOTTOMLEFT), Some(HTBOTTOMRIGHT)));
        assert_eq!((e(7, 7), e(500, 300)), (None, None));
    }

    #[test]
    fn overlays_have_their_seats() {
        let work = RECT { left: 100, top: 50, right: 2020, bottom: 1090 };
        let top = seat(Shape::Pill, &work, 1.0, Corner::Top, false);
        assert_eq!((top.left, top.top, top.right, top.bottom), (870, 62, 1250, 118));
        assert_eq!(seat(Shape::Pill, &work, 1.0, Corner::Top, true).bottom, 1078);
        let small = seat(Shape::Small, &work, 1.5, Corner::TopRight, false);
        assert_eq!((small.right, small.top, small.right - small.left), (2002, 68, 420));
        assert_eq!(seat(Shape::Small, &work, 1.0, Corner::BottomLeft, true).left, 112);
    }

    /// Nachrichten von Hand abarbeiten, bis nichts mehr ansteht oder die Bedingung erfüllt ist.
    fn pump(until: impl Fn() -> bool) -> bool {
        let t = Instant::now();
        let mut m = MSG::default();
        while t.elapsed() < Duration::from_secs(8) {
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&m) };
            }
            if until() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn new_version_waits_for_a_quiet_moment() {
        let dir = std::env::temp_dir().join(format!("lazyloop-neustart-{}", new_id()));
        let h = create(&RECT { left: 0, top: 0, right: 1000, bottom: 660 }).unwrap();
        let store = Store::at(&dir);
        let mut long = Macro::new("Lange");
        long.tracks[0].steps = vec![Step::new(Action::Wait { ms: 60_000, random_ms: 0 }, 0)];
        store.save(&long).unwrap();
        store.save_settings(&Settings { pause_on_user: false, corner_stop: false, ..Settings::default() }).unwrap();
        let home = rect(h);
        WIN.with(|w| *w.borrow_mut() = Some(Win::new(h, store, home)));
        let update = || with(|w| w.app.update.clone()).unwrap();

        // Ausgeschaltet sucht es nie von allein, eingeschaltet gleich beim ersten Mal und dann erst später wieder.
        with(|w| w.app.settings.update = false);
        clock(h);
        assert_eq!(update(), Update::Unknown);
        with(|w| w.app.settings.update = true);
        clock(h);
        assert_eq!(update(), Update::Search);
        assert!(with(|w| w.look_at > Instant::now() + LOOK_AGAIN).unwrap());
        let news = |u: Update| {
            *NEWS.lock().unwrap() = Some(u);
            unsafe { SendMessageW(h, WM_UPDATE, WPARAM(0), LPARAM(0)) };
        };
        news(Update::Failed("Keine Verbindung.".into()));
        assert!(with(|w| w.look_at <= Instant::now() + LOOK_AGAIN).unwrap());

        toggle_play(h, Some(long.id.clone()));
        news(Update::Ready("9.0.0".into()));
        assert!(with(|w| w.app.toast.is_none()).unwrap(), "stört beim Abspielen");
        run(h, Cmd::Update);
        assert_eq!(update(), Update::Ready("9.0.0".into()));
        run(h, Cmd::Restart);
        assert!(with(|w| matches!(w.app.mode, Mode::Play(_))).unwrap() && AGAIN.get().is_none());
        toggle_play(h, None);
        assert!(pump(|| with(|w| matches!(w.app.mode, Mode::Idle)).unwrap()));
        run(h, Cmd::Restart);
        assert_eq!(AGAIN.take(), Some(false));
        assert!(WIN.with(|w| w.borrow().is_none()) && !unsafe { IsWindow(h) }.as_bool());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Ganzer Durchlauf mit einem Fenster, das nie sichtbar wird, und Makros, die nur warten.
    #[test]
    fn window_life_without_showing_anything() {
        let dir = std::env::temp_dir().join(format!("lazyloop-fenster-{}", new_id()));
        let h = create(&RECT { left: 0, top: 0, right: 1000, bottom: 660 }).unwrap();
        let store = Store::at(&dir);
        let mut wait = Macro::new("Warten");
        wait.tracks[0].steps = vec![Step::new(Action::Wait { ms: 30, random_ms: 0 }, 0)];
        wait.repeat.count = 2;
        let mut long = Macro::new("Lange");
        long.tracks[0].steps = vec![Step::new(Action::Wait { ms: 60_000, random_ms: 0 }, 0)];
        store.save(&wait).unwrap();
        let file = dir.join("lange.lazyloop");
        store.export(&long, &file).unwrap();
        store.save_settings(&Settings { pause_on_user: false, corner_stop: false, ..Settings::default() }).unwrap();
        let home = rect(h);
        WIN.with(|w| *w.borrow_mut() = Some(Win::new(h, store, home)));
        let mode = || {
            with(|w| match &w.app.mode {
                Mode::Idle => "ruhe",
                Mode::Record { .. } => "aufnahme",
                Mode::Wait { .. } => "vorlauf",
                Mode::Play(_) => "spielt",
            })
            .unwrap()
        };
        let toast = || with(|w| w.app.toast.as_ref().map(|t| t.text.clone())).flatten().unwrap_or_default();

        // Zeichnen und Treffer in der Kopfzeile
        paint(h);
        assert!(with(|w| w.ui.is_some()).unwrap());
        assert_eq!(hit_test(h, home.left + 500, home.top + 40), HTCAPTION);
        assert_eq!(hit_test(h, home.left + 24, home.top + 30), HTCLIENT);
        assert_eq!(hit_test(h, home.left + 500, home.top + 400), HTCLIENT);

        // Abspielen bis zum Ende
        run(h, Cmd::Play);
        assert_eq!((mode(), SHAPE.get()), ("spielt", Shape::Pill));
        assert!(pump(|| mode() == "ruhe"));
        assert_eq!((SHAPE.get(), toast().as_str()), (Shape::Main, "Fertig nach 2 Runden."));
        assert_eq!(rect(h), home);

        // Zweite Instanz: importieren und starten, dann ein anderes Makro per Taste dazwischen
        let o = Order { import: vec![file], start: Some("Lange".into()), ..Order::default() };
        let data = o.encode();
        let d = COPYDATASTRUCT { dwData: ORDER, cbData: data.len() as u32, lpData: data.as_ptr() as *mut c_void };
        assert_eq!(unsafe { SendMessageW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize)) }, LRESULT(1));
        assert!(pump(|| mode() == "spielt"));
        assert_eq!(with(|w| w.app.doc.macros.len()), Some(2));
        toggle_play(h, Some(wait.id.clone()));
        assert!(pump(|| mode() == "ruhe" && toast().starts_with("Fertig")));
        with(|w| {
            let d = w.app.stats.day(&wait.id, &stats::today()).cloned().unwrap();
            assert_eq!((d.starts, d.rounds), (2, 4));
        });

        // Ein Makro startet das nächste.
        with(|w| {
            let i = w.app.doc.macros.iter().position(|m| m.id == wait.id).unwrap();
            w.app.doc.macros[i].next = Some(long.id.clone());
        });
        toggle_play(h, Some(wait.id.clone()));
        let running = || with(|w| matches!(&w.app.mode, Mode::Play(p) if p.id == long.id)) == Some(true);
        assert!(pump(running));
        toggle_play(h, None);
        assert!(pump(|| mode() == "ruhe"));
        with(|w| w.app.doc.macros.iter_mut().for_each(|m| m.next = None));

        // Zeitplan
        with(|w| {
            let m = w.app.doc.macros.iter_mut().find(|m| m.id == long.id).unwrap();
            m.plan = Plan { on: true, minute: 90, days: 0b10 };
            let at = |day: u32, minute: u32| day * stats::DAY + minute;
            assert_eq!((w.tick(at(1, 88), at(1, 89)), w.tick(at(0, 89), at(0, 90))), (None, None));
            // Zu spät: verpasst. Ein wenig zu spät: läuft noch an, aber dieselbe Minute nur einmal.
            assert_eq!(w.tick(at(1, 80), at(1, 200)), None);
            w.planned.clear();
            assert_eq!(w.tick(at(1, 85), at(1, 95)), Some(long.id.clone()));
            assert_eq!(w.tick(at(1, 89), at(1, 90)), None);
            // Zwei zur selben Zeit: Das erste startet, das andere steht im Protokoll.
            w.planned.clear();
            w.app.doc.macros.iter_mut().for_each(|m| m.plan = Plan { on: true, minute: 90, days: 0b10 });
            let first = w.app.doc.macros.iter().find(|m| m.runs()).unwrap().id.clone();
            assert_eq!(w.tick(at(1, 89), at(1, 90)), Some(first));
            assert!(w.app.log.tail(3).iter().any(|l| l.contains("zur selben Zeit")));
            w.app.doc.macros.iter_mut().for_each(|m| m.plan.on = false);
        });

        // Vorlauf abbrechen, dann mitten im langen Makro stoppen
        with(|w| w.app.settings.countdown_s = 30);
        toggle_play(h, Some(long.id.clone()));
        assert_eq!(mode(), "vorlauf");
        toggle_play(h, None);
        assert_eq!((mode(), toast().as_str()), ("ruhe", "Gestoppt."));
        with(|w| (w.app.settings.countdown_s, w.app.settings.overlay) = (0, Overlay::Small));
        toggle_play(h, Some(long.id.clone()));
        assert_eq!((mode(), SHAPE.get(), hit_test(h, 0, 0)), ("spielt", Shape::Small, HTTRANSPARENT as u32));
        toggle_play(h, Some(long.id.clone()));
        assert!(pump(|| mode() == "ruhe"));

        // Still gestartet bleibt das Fenster danach versteckt, sonst liegt es hinter den anderen.
        for (quiet, after) in [(true, Show::Hidden), (false, Show::Behind)] {
            obey(h, Order { start: Some("Warten".into()), quiet, ..Order::default() });
            assert_eq!(with(|w| w.back), Some((Shape::Main, after)));
            assert!(pump(|| mode() == "ruhe"));
        }

        // Unbekanntes Makro, dann alles beenden, während etwas läuft
        obey(h, Order { start: Some("Gibt es nicht".into()), ..Order::default() });
        assert!(toast().contains("Gibt es nicht"));
        toggle_play(h, Some(long.id.clone()));
        assert_eq!(mode(), "spielt");
        quit(h);
        assert!(WIN.with(|w| w.borrow().is_none()) && !unsafe { IsWindow(h) }.as_bool());
        assert_eq!(Store::at(&dir).load_all().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
