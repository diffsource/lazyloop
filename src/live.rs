//! Live-Ansicht: Rahmen um alles, was die Wiedergabe sucht und erkennt. Jeder Rahmen ist ein
//! eigenes kleines Fenster. Klicks gehen hindurch, und auf Bildschirmfotos fehlt es, damit sich
//! die Erkennung nicht selbst stört.

use crate::gfx::{Gfx, C, R};
use crate::lang::tr;
use crate::log::Log;
use crate::model::Area;
use crate::player::Sighting;
use crate::shadow::{layered_window, paint_layered};
use crate::snip::{draw_frame, monitors, Dpi, FRAME_WIDTH};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Gilt für alle Wiedergaben und lässt sich mittendrin umschalten.
static ON: AtomicBool = AtomicBool::new(false);

pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Erst seit Windows 10 Version 2004 lassen sich Fenster aus Bildschirmfotos heraushalten.
/// Vorher wären sie dort schwarze Flecken.
pub fn possible() -> bool {
    static NEW: OnceLock<bool> = OnceLock::new();
    *NEW.get_or_init(|| {
        let (mut text, mut size) = ([0u16; 16], 32u32);
        let path = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                path,
                w!("CurrentBuildNumber"),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr() as _),
                Some(&mut size),
            )
        };
        let n = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        r.is_ok() && String::from_utf16_lossy(&text[..n]).parse::<u32>().is_ok_and(|b| b >= 19041)
    })
}

/// So lange bleibt ein Rahmen nach dem letzten Blick stehen.
const STAY: Duration = Duration::from_millis(1200);
/// Schritte, die seltener als so hinsehen, laufen nicht am Stück.
const SLOW: Duration = Duration::from_secs(3);
/// Öfter als so wird nicht neu gezeichnet.
const REST: Duration = Duration::from_millis(50);
const MOST: usize = 24;

struct Entry {
    s: Sighting,
    at: Instant,
    /// Abstand der letzten beiden Blicke.
    gap: Duration,
}

impl Entry {
    fn until(&self) -> Instant {
        self.at + if self.gap < SLOW { STAY.max(self.gap * 5 / 2) } else { STAY }
    }
}

#[derive(Default)]
struct Inner {
    /// Neuester Stand je Schritt oder Fall.
    seen: Mutex<BTreeMap<usize, Entry>>,
    thread: AtomicU32,
    news: AtomicBool,
    quit: AtomicBool,
}

impl Inner {
    fn seen(&self) -> MutexGuard<'_, BTreeMap<usize, Entry>> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake(&self) {
        if !self.news.swap(true, Ordering::AcqRel) {
            let t = self.thread.load(Ordering::Acquire);
            if t != 0 {
                unsafe {
                    let _ = PostThreadMessageW(t, WM_APP, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

/// Die Rahmen einer Wiedergabe. Verschwinden mit ihr.
pub struct Frames {
    inner: Arc<Inner>,
    started: Once,
    log: Log,
}

impl Frames {
    pub fn new(log: Log) -> Frames {
        Frames { inner: Arc::default(), started: Once::new(), log }
    }

    /// Neuer Stand eines Schritts, None: alles wie eben.
    pub fn saw(&self, key: usize, s: Option<Sighting>) {
        let now = Instant::now();
        {
            let mut seen = self.inner.seen();
            match (seen.get_mut(&key), s) {
                (Some(e), s) => {
                    (e.gap, e.at) = (now.saturating_duration_since(e.at), now);
                    e.s = s.unwrap_or_else(|| e.s.clone());
                }
                (None, Some(s)) => {
                    seen.insert(key, Entry { s, at: now, gap: Duration::ZERO });
                }
                (None, None) => return,
            }
        }
        self.started.call_once(|| {
            let (inner, log) = (self.inner.clone(), self.log.clone());
            let _ = std::thread::Builder::new().name("rahmen".into()).spawn(move || {
                if !possible() || run(&inner).is_none() {
                    log.line(tr("Die Live-Ansicht geht hier nicht, Windows kann ihre Rahmen nicht aus der Erkennung heraushalten"));
                }
            });
        });
        self.inner.wake();
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.inner.quit.store(true, Ordering::Release);
        self.inner.news.store(false, Ordering::Release);
        self.inner.wake();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Durchsuchter Bereich
    Area,
    /// Ähnlich, aber nicht gut genug
    Near,
    Hit,
}

impl Kind {
    fn color(self) -> C {
        C::hex(match self {
            Kind::Area => 0x0A84FF,
            Kind::Near => 0xFF9F0A,
            Kind::Hit => 0x30D158,
        })
    }
}

/// Aussehen eines Rahmens ohne seine Lage. Bleibt es gleich, wird das Fenster nur verschoben.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    w: i32,
    h: i32,
    frame: Area,
    pill: Area,
    label: String,
    kind: Kind,
    k: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    x: i32,
    y: i32,
    look: Look,
}

fn right(a: &Area) -> i32 {
    a.x.saturating_add(a.w)
}

fn bottom(a: &Area) -> i32 {
    a.y.saturating_add(a.h)
}

/// Der Teil von `a`, der auf irgendeinem Bildschirm liegen kann.
fn clip(a: Area, screens: &[(Area, f32)]) -> Area {
    let edge = |f: fn(&Area) -> i32, g: fn(i32, i32) -> i32| screens.iter().map(|s| f(&s.0)).reduce(g).unwrap_or(0);
    let (x, y) = (a.x.max(edge(|s| s.x, i32::min)), a.y.max(edge(|s| s.y, i32::min)));
    let (x1, y1) = (right(&a).min(edge(right, i32::max)), bottom(&a).min(edge(bottom, i32::max)));
    Area { x, y, w: x1.saturating_sub(x).max(0), h: y1.saturating_sub(y).max(0) }
}

fn touch(a: &Area, b: &Area) -> bool {
    a.x < right(b) && b.x < right(a) && a.y < bottom(b) && b.y < bottom(a)
}

/// Platz der Beschriftung: über dem Rahmen, sonst darunter, nie aus dem Bildschirm und möglichst
/// nie auf einer anderen.
fn seat(a: Area, (w, h): (i32, i32), gap: i32, screen: Area, taken: &[Area]) -> Area {
    let x = a.x.min(right(&screen) - w).max(screen.x);
    let at = |y: i32| Area { x, y, w, h };
    let free = |p: &Area| p.y >= screen.y && bottom(p) <= bottom(&screen) && !taken.iter().any(|t| touch(p, t));
    let rows = (0..8).flat_map(|n| {
        let far = gap + n * (h + 2);
        [a.y.saturating_sub(far + h), bottom(&a).saturating_add(far)]
    });
    // Füllt der Rahmen den Bildschirm, bleibt nur innen Platz.
    rows.map(at).find(free).unwrap_or_else(|| at(a.y.max(screen.y).saturating_add(gap).min(bottom(&screen) - h)))
}

/// Ordnet alles an: durchsuchte Bereiche, dann was darin gefunden wurde. `measure` liefert die
/// Breite einer Schrift in dieser Größe.
fn arrange(seen: &[Sighting], screens: &[(Area, f32)], measure: &mut dyn FnMut(&str, f32) -> f32) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    let mut taken: Vec<Area> = vec![];
    let screen = |a: &Area| {
        let mid = (a.x as i64 + a.w as i64 / 2, a.y as i64 + a.h as i64 / 2);
        let holds = |s: &Area| (s.x as i64..right(s) as i64).contains(&mid.0) && (s.y as i64..bottom(s) as i64).contains(&mid.1);
        screens.iter().find(|s| holds(&s.0)).or_else(|| screens.iter().find(|s| touch(&s.0, a))).copied()
    };
    let mut put = |a: Area, label: &str, kind: Kind| {
        let Some((screen, k)) = screen(&a).filter(|_| a.w > 0 && a.h > 0 && out.len() < MOST) else { return };
        let mut whole = a;
        let mut pill = Area { x: a.x, y: a.y, w: 0, h: 0 };
        if !label.is_empty() {
            let w = (measure(label, 12.0 * k).min(420.0 * k) + 32.0 * k).ceil() as i32;
            pill = seat(a, (w, (24.0 * k).round() as i32), (6.0 * k).round() as i32, screen, &taken);
            taken.push(pill);
            let (x, y) = (a.x.min(pill.x), a.y.min(pill.y));
            whole = Area { x, y, w: right(&a).max(right(&pill)) - x, h: bottom(&a).max(bottom(&pill)) - y };
        }
        // Platz für Rahmen und Schatten
        let m = (8.0 * k).ceil() as i32;
        let (x, y) = (whole.x.saturating_sub(m), whole.y.saturating_sub(m));
        let inside = |r: Area| Area { x: r.x - x, y: r.y - y, ..r };
        let look = Look { w: whole.w + 2 * m, h: whole.h + 2 * m, frame: inside(a), pill: inside(pill), label: label.into(), kind, k };
        let item = Item { x, y, look };
        if !out.contains(&item) {
            out.push(item);
        }
    };
    // Ein Bereich aus einer fremden Datei kann riesig sein, seine Rahmen brauchen Speicher.
    seen.iter().filter_map(|s| s.area).for_each(|a| put(clip(a, screens), "", Kind::Area));
    for m in seen.iter().flat_map(|s| &s.marks) {
        put(clip(m.area, screens), &m.label, if m.ok { Kind::Hit } else { Kind::Near });
    }
    out
}

/// Zeichenfläche, die mit dem größten Rahmen mitwächst.
#[derive(Default)]
struct Canvas(Option<(Gfx, i32, i32)>);

impl Canvas {
    fn of(&mut self, w: i32, h: i32) -> Option<&mut Gfx> {
        if !self.0.as_ref().is_some_and(|c| c.1 >= w && c.2 >= h) {
            let (ow, oh) = self.0.as_ref().map_or((512, 128), |c| (c.1, c.2));
            let (w, h) = (ow.max(w), oh.max(h));
            self.0 = Some((Gfx::offscreen(w as u32, h as u32, 1.0).ok()?, w, h));
        }
        self.0.as_mut().map(|c| &mut c.0)
    }

    fn measure(&mut self, s: &str, size: f32) -> f32 {
        self.of(1, 1).map_or(0.0, |g| g.measure(s, size, 600))
    }

    /// Fertiges Bild eines Rahmens, vormultipliziertes BGRA.
    fn paint(&mut self, l: &Look) -> Option<Vec<u8>> {
        if l.kind == Kind::Area {
            return Some(outline(l));
        }
        let r = |a: Area| R::new(a.x as f32, a.y as f32, a.w as f32, a.h as f32);
        let g = self.of(l.w, l.h)?;
        g.begin();
        draw_frame(g, r(l.frame), Some(r(l.pill)).filter(|p| p.w > 0.0), &l.label, 12.0, l.kind.color(), l.k);
        let px = g.end().and_then(|_| g.pixels());
        if px.is_err() {
            // Die Grafikkarte hat neu gestartet, beim nächsten Mal mit einer frischen Fläche.
            self.0 = None;
        }
        let px = px.ok()?;
        let all = self.0.as_ref()?.1 as usize * 4;
        let row = l.w as usize * 4;
        Some(px.chunks_exact(all).take(l.h as usize).flat_map(|line| &line[..row]).copied().collect())
    }
}

/// Malt die Rahmen in ein fertiges Bild, für die Projektseite.
#[cfg(test)]
pub fn draw(g: &mut Gfx, seen: &[Sighting], screen: Area) {
    for i in arrange(seen, &[(screen, 1.0)], &mut |s, size| g.measure(s, size, 600)) {
        let r = |a: Area| R::new((i.x + a.x) as f32, (i.y + a.y) as f32, a.w as f32, a.h as f32);
        match i.look.kind {
            Kind::Area => g.stroke(r(i.look.frame).inset(-1.5), 0.0, 1.5, Kind::Area.color().a(0.8)),
            k => draw_frame(g, r(i.look.frame), Some(r(i.look.pill)), &i.look.label, 12.0, k.color(), 1.0),
        }
    }
}

/// Dünner blauer Strich außen um einen durchsuchten Bereich. Der kann groß sein, deshalb von Hand.
fn outline(l: &Look) -> Vec<u8> {
    let mut px = vec![0u8; l.w as usize * l.h as usize * 4];
    let t = (FRAME_WIDTH * 0.6 * l.k).round().max(1.0) as i32;
    let f = l.frame;
    let mut fill = |x0: i32, y0: i32, x1: i32, y1: i32| {
        for y in y0.max(0)..y1.min(l.h) {
            for x in x0.max(0)..x1.min(l.w) {
                // 0A84FF bei 80 % Deckkraft
                px[(y as usize * l.w as usize + x as usize) * 4..][..4].copy_from_slice(&[204, 106, 8, 204]);
            }
        }
    };
    fill(f.x - t, f.y - t, right(&f) + t, f.y);
    fill(f.x - t, bottom(&f), right(&f) + t, bottom(&f) + t);
    fill(f.x - t, f.y, f.x, bottom(&f));
    fill(right(&f), f.y, right(&f) + t, bottom(&f));
    px
}

/// Ein Fenster aus dem Vorrat.
struct Pane {
    hwnd: HWND,
    drawn: Option<Item>,
    shown: bool,
}

impl Pane {
    fn new() -> Option<Pane> {
        let hwnd = layered_window(w!("LazyLoopLive"), WS_EX_TOPMOST).ok()?;
        let p = Pane { hwnd, drawn: None, shown: false };
        // Ohne diesen Schutz würde die Erkennung den Rahmen für einen Teil des Spiels halten.
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_ok().then_some(p)
    }

    fn set(&mut self, canvas: &mut Canvas, i: Item) {
        if self.drawn.as_ref() != Some(&i) {
            let same = self.drawn.as_ref().is_some_and(|d| d.look == i.look);
            if !same {
                let done = canvas.paint(&i.look).is_some_and(|px| paint_layered(self.hwnd, i.x, i.y, i.look.w, i.look.h, &px, 255));
                if !done {
                    self.drawn = None;
                    return self.hide();
                }
            }
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, i.x, i.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
            self.drawn = Some(i);
        }
        if !std::mem::replace(&mut self.shown, true) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Verteilt alles auf die Fenster. Was schon so dasteht, behält seins. None: Windows macht nicht mit.
fn show(panes: &mut Vec<Pane>, canvas: &mut Canvas, mut items: Vec<Item>) -> Option<()> {
    let mut free: Vec<usize> = (0..panes.len()).collect();
    for alike in [|d: &Item, i: &Item| d == i, |d: &Item, i: &Item| d.look == i.look] {
        items.retain(|i| {
            let Some(at) = free.iter().position(|p| panes[*p].drawn.as_ref().is_some_and(|d| alike(d, i))) else { return true };
            panes[free.remove(at)].set(canvas, i.clone());
            false
        });
    }
    for i in items {
        if free.is_empty() {
            panes.push(Pane::new()?);
            free.push(panes.len() - 1);
        }
        panes[free.remove(0)].set(canvas, i);
    }
    free.iter().for_each(|p| panes[*p].hide());
    Some(())
}

fn run(inner: &Inner) -> Option<()> {
    let _dpi = Dpi::physical();
    let mut msg = MSG::default();
    unsafe {
        // Legt die Warteschlange an, erst danach kommen Nachrichten an.
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
        inner.thread.store(GetCurrentThreadId(), Ordering::Release);
    }
    let (mut panes, mut canvas) = (vec![], Canvas::default());
    while !inner.quit.load(Ordering::Acquire) {
        inner.news.store(false, Ordering::Release);
        let now = Instant::now();
        let seen: Vec<Sighting> = if on() {
            inner.seen().values().filter(|e| e.until() > now).map(|e| e.s.clone()).collect()
        } else {
            vec![]
        };
        let screens: Vec<(Area, f32)> = if seen.is_empty() { vec![] } else { screens() };
        let items = arrange(&seen, &screens, &mut |s, size| canvas.measure(s, size));
        show(&mut panes, &mut canvas, items)?;
        std::thread::sleep(REST);
        // Solange etwas zu sehen ist, auch auf Ablauf und Abschalten achten.
        let wait = if seen.is_empty() { INFINITE } else { 100 };
        unsafe {
            MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }
    Some(())
}

fn screens() -> Vec<(Area, f32)> {
    let area = |r: R| Area { x: r.x as i32, y: r.y as i32, w: r.w as i32, h: r.h as i32 };
    monitors((0, 0)).into_iter().map(|m| (area(m.r), m.scale)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Mark;
    use crate::vision;

    const SCREEN: Area = Area { x: 0, y: 0, w: 1920, h: 1080 };

    fn at(x: i32, y: i32, w: i32, h: i32) -> Area {
        Area { x, y, w, h }
    }

    fn mark(area: Area, label: &str, ok: bool) -> Mark {
        Mark { area, label: label.into(), ok }
    }

    #[test]
    fn labels_stay_on_the_screen_and_apart() {
        let size = (160, 24);
        assert_eq!(seat(at(500, 500, 80, 40), size, 6, SCREEN, &[]), at(500, 470, 160, 24));
        assert_eq!(seat(at(500, 4, 80, 40), size, 6, SCREEN, &[]), at(500, 50, 160, 24), "oben kein Platz");
        assert_eq!(seat(at(1890, 500, 80, 40), size, 6, SCREEN, &[]).x, 1760, "rechts nicht hinaus");
        assert_eq!(seat(SCREEN, size, 6, SCREEN, &[]), at(0, 6, 160, 24), "sonst innen");
        // Zehn Treffer an derselben Stelle: Keine Beschriftung liegt auf einer anderen.
        let mut taken = vec![];
        for _ in 0..10 {
            let p = seat(at(500, 500, 80, 40), size, 6, SCREEN, &taken);
            assert!(!taken.iter().any(|t| touch(&p, t)), "{taken:?} {p:?}");
            taken.push(p);
        }
    }

    #[test]
    fn frames_leave_the_found_spot_alone() {
        let seen = [
            Sighting { area: Some(at(100, 100, 600, 400)), marks: vec![mark(at(300, 300, 50, 20), "Start 97 %", true)] },
            Sighting { area: Some(at(100, 100, 600, 400)), marks: vec![mark(at(400, 200, 50, 20), "Ende 60 %, nötig 90 %", false)] },
        ];
        let items = arrange(&seen, &[(SCREEN, 1.0)], &mut |s, size| s.len() as f32 * size / 2.0);
        let kinds: Vec<Kind> = items.iter().map(|i| i.look.kind).collect();
        assert_eq!(kinds, [Kind::Area, Kind::Hit, Kind::Near], "derselbe Bereich nur einmal");
        let mut canvas = Canvas::default();
        for i in &items {
            let px = canvas.paint(&i.look).unwrap();
            let (l, f) = (&i.look, i.look.frame);
            assert_eq!(px.len(), (l.w * l.h * 4) as usize);
            let alpha = |x: i32, y: i32| px[((y * l.w + x) * 4 + 3) as usize];
            assert_eq!(alpha(f.x + f.w / 2, f.y + f.h / 2), 0, "innen frei");
            assert!(alpha(f.x - 1, f.y + f.h / 2) > 150 && alpha(f.x + f.w, f.y + f.h / 2) > 150, "Rahmen außen: {l:?}");
            assert_eq!((i.x + f.x, i.y + f.y), [(100, 100), (300, 300), (400, 200)][items.iter().position(|x| x == i).unwrap()]);
        }
        // Unsinnige Größen und viel zu viele Treffer.
        let many = Sighting { area: Some(at(0, 0, 0, 5)), marks: (0..90).map(|n| mark(at(n * 9, n, 5, 5), "x", true)).collect() };
        assert_eq!(arrange(&[many], &[(SCREEN, 1.5)], &mut |_, _| 10.0).len(), MOST);
        let odd = Sighting { area: None, marks: vec![mark(at(i32::MAX - 3, i32::MIN + 3, 9, 9), "x", true)] };
        arrange(&[odd], &[(SCREEN, 1.0)], &mut |_, _| 10.0);
        let huge = Sighting { area: Some(at(-90_000, -90_000, i32::MAX, i32::MAX)), marks: vec![] };
        let i = arrange(&[huge], &[(SCREEN, 1.0), (at(1920, 0, 1000, 500), 1.0)], &mut |_, _| 10.0);
        assert_eq!((i.len(), i[0].look.frame.w, i[0].look.frame.h), (1, 2920, 1080));
        assert!(arrange(&seen, &[], &mut |_, _| 10.0).is_empty());
    }

    #[test]
    fn frames_fade_after_the_last_look() {
        let e = |gap| Entry { s: Sighting { area: None, marks: vec![] }, at: Instant::now(), gap: Duration::from_millis(gap) };
        let stay = |e: Entry| (e.until() - e.at).as_millis();
        assert_eq!((stay(e(20)), stay(e(1000)), stay(e(60_000))), (1200, 2500, 1200));
    }

    /// Zeigt kurz echte Rahmen in der Ecke unten rechts, deshalb nur auf Wunsch.
    #[test]
    #[ignore]
    fn stays_out_of_screenshots() {
        let _dpi = Dpi::physical();
        let (s, _) = screens()[0];
        let spot = at(right(&s) - 260, bottom(&s) - 200, 120, 60);
        let around = at(spot.x - 80, spot.y - 60, 300, 160);
        // Das Grün des Rahmens. Was sonst auf dem Schreibtisch passiert, spielt keine Rolle.
        let green = || {
            std::thread::sleep(Duration::from_millis(500));
            let f = vision::capture(around).unwrap();
            f.px.chunks(4).filter(|p| p.iter().zip([0x58u8, 0xD1, 0x30]).all(|(a, b)| a.abs_diff(b) < 6)).count()
        };
        let find = || unsafe { FindWindowW(w!("LazyLoopLive"), None) }.ok();
        let shown = || find().is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool());
        let f = Frames::new(Log::new(&std::env::temp_dir()));
        let before = green();
        set(true);
        let look = || f.saw(1, Some(Sighting { area: None, marks: vec![mark(spot, "Test 97 %", true)] }));
        look();
        let (hidden, there) = (green(), shown());
        // Gegenprobe ohne den Schutz: Dann muss er auf dem Foto sein.
        unsafe { SetWindowDisplayAffinity(find().unwrap(), WDA_NONE) }.unwrap();
        look();
        let open = green();
        set(false);
        std::thread::sleep(Duration::from_millis(400));
        let off = !shown();
        drop(f);
        std::thread::sleep(Duration::from_millis(400));
        println!("grüne Punkte: vorher {before}, mit Rahmen {hidden}, ohne Schutz {open}");
        assert!(there && off && find().is_none(), "zu sehen {there}, aus {off}");
        assert!(hidden <= before + 20 && open > before + 300);
    }
}
