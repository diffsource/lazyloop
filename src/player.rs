//! Wiedergabe: ein Thread je Ablauf, ein Schiedsrichter für Maus, Tastatur und Bildsuche,
//! dazu ein Tor, das alles anhält, solange das Zielfenster fehlt oder jemand selbst am PC ist.

use crate::describe;
use crate::input::{self, CharKey};
use crate::lang::{self, tr};
use crate::model::*;
use crate::ocr::{self, Reading};
use crate::recorder::{self, Real, Watch};
use crate::text::{self, Page};
use crate::vision::{self, Frame, Hit, Template};
use crate::window::{self, Win};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub round: u32,
    /// Schritt im bestimmenden Ablauf, siehe `lead`.
    pub step: usize,
    /// Text zum laufenden Schritt.
    pub label: String,
    /// Durchgang der innersten Schleife und wie viele es werden, None: endlos.
    pub lap: Option<(u32, Option<u32>)>,
    /// Laufende Nebenabläufe.
    pub side: usize,
    /// Bediente Bild- und Farbtreffer.
    pub hits: u32,
    /// Grund, warum gerade nichts passiert.
    pub paused: Option<String>,
    /// Gesetzt, sobald alle Abläufe beendet sind und nichts mehr gedrückt ist.
    pub done: Option<Done>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    Finished,
    TimeUp,
    Stopped,
    Failed(String),
}

/// Was seit dem letzten Abholen passiert ist, für die Statistik.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub rounds: u32,
    pub hits: u32,
    /// Bediente Treffer je Bilddatei.
    pub pics: BTreeMap<String, u32>,
    /// Ganz durchgelaufene Aufrufe je Ablauf-Id.
    pub runs: BTreeMap<String, u32>,
    pub stuck: u32,
}

/// Eine einzelne Eingabe, Positionen in Bildschirmkoordinaten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Move(i32, i32),
    /// Relative Bewegung in rohen Mauszählern.
    Look(i32, i32),
    Button(Button, bool),
    Key(Key, bool),
    /// Raste, waagerecht
    Wheel(i32, bool),
    Char(char),
}

/// Eine Stelle, die ein Blick gefunden hat oder die am ähnlichsten war.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub area: Area,
    pub label: String,
    pub ok: bool,
}

/// Was ein Schritt gerade gesucht und gesehen hat, für die Live-Ansicht. Alles in Bildschirmkoordinaten.
#[derive(Clone, Debug, PartialEq)]
pub struct Sighting {
    /// Durchsuchter Bereich, falls eingeschränkt.
    pub area: Option<Area>,
    pub marks: Vec<Mark>,
}

/// Verbindung nach außen. Die Methoden kommen aus mehreren Threads und dürfen nie auf den
/// Oberflächen-Thread warten, denn der wartet beim Beenden auf die Wiedergabe.
pub trait Host: Send + Sync + 'static {
    /// Der Fortschritt hat sich geändert.
    fn changed(&self) {}
    /// Gleich passiert an dieser Stelle ein Klick, eigene Fenster müssen weg sein.
    fn make_room(&self, _x: i32, _y: i32) {}
    fn send(&self, e: Out) {
        match e {
            Out::Move(x, y) => input::move_to(x, y),
            Out::Look(dx, dy) => input::look(dx, dy),
            Out::Button(b, down) => input::button(b, down),
            Out::Key(k, down) => input::key(k, down),
            Out::Wheel(n, horizontal) => input::wheel(n, horizontal),
            Out::Char(c) => input::unicode(c),
        }
    }
    fn look(&self, a: Area) -> Option<Frame> {
        vision::capture(a)
    }
    fn cursor(&self) -> (i32, i32) {
        input::cursor()
    }
    fn log(&self, _line: &str) {}
    fn window(&self, t: &Target) -> Option<Win> {
        window::find(t)
    }
    fn focus(&self, t: &Target) -> bool {
        window::focus(t)
    }
    /// Verdeckt ein anderes Programm diesen Punkt des Fensters?
    fn covered(&self, w: &Win, x: i32, y: i32) -> bool {
        window::covered(w, x, y)
    }
    fn user_idle_ms(&self) -> u64 {
        recorder::user_idle_ms()
    }
    /// Bringt die Innenfläche des Fensters auf diese Größe.
    fn resize(&self, t: &Target, w: i32, h: i32) -> bool {
        window::resize(t, w, h)
    }
    fn number(&self, f: &Frame) -> Option<Reading> {
        ocr::read(f)
    }
    /// Sucht einen Text. `first` merkt sich, welche Fassung zuletzt geholfen hat, `go` bricht ab.
    fn text(&self, p: &mut Page, want: &str, all: bool, first: &mut usize, go: &dyn Fn() -> bool) -> text::Seen {
        p.find(want, all, first, go)
    }
    /// Ist die Live-Ansicht an? Nur dann kommen Meldungen über `saw`.
    fn live(&self) -> bool {
        false
    }
    /// Neuer Stand eines Schritts oder Falls, er ersetzt den alten. None: Es ist alles wie eben.
    fn saw(&self, _key: usize, _s: Option<Sighting>) {}
    /// Nachricht aufs Handy, das Foto ist ein fertiges PNG.
    fn message(&self, _text: String, _photo: Option<Vec<u8>>) {}
}

/// Dieser Ablauf bestimmt Runden und Ende: der Hauptablauf oder, wenn der leer ist, der erste
/// aktive Nebenablauf.
pub fn lead(m: &Macro) -> Option<usize> {
    m.tracks.iter().enumerate().position(|(i, t)| (i == 0 || t.mode == TrackMode::Side) && t.runs())
}

/// Sekunden bis zur nächsten Uhrzeit (Minuten seit Mitternacht).
pub fn until_clock(now_s: u64, clock_min: u32) -> u64 {
    let target = clock_min as u64 * 60;
    if target > now_s { target - now_s } else { target + 86_400 - now_s }
}

pub fn seconds_today() -> u64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    t.wHour as u64 * 3600 + t.wMinute as u64 * 60 + t.wSecond as u64
}

pub struct Player {
    sh: Arc<Shared>,
    join: Option<JoinHandle<()>>,
    pub started: Instant,
    pub limit: Option<Duration>,
}

impl Player {
    pub fn start(m: Macro, store: Store, settings: Settings, host: impl Host) -> Player {
        let started = Instant::now();
        let limit = match m.repeat.mode {
            RepeatMode::Duration => Some(Duration::from_secs(m.repeat.duration_s)),
            RepeatMode::Clock => Some(Duration::from_secs(until_clock(seconds_today(), m.repeat.clock_min))),
            _ => None,
        };
        let sh = Arc::new(Shared {
            guarded: m.target.is_some() || settings.pause_on_user,
            deadline: limit.and_then(|l| started.checked_add(l)),
            started,
            m,
            store,
            settings,
            host: Box::new(host),
            stop: AtomicBool::new(false),
            over: AtomicBool::new(false),
            verdict: Mutex::new(None),
            progress: Mutex::new(Progress::default()),
            tally: Mutex::new(Tally::default()),
            arb: Arbiter::default(),
            held: Mutex::new(Held::default()),
            counts: Mutex::new(HashMap::new()),
            gate: Mutex::new(Gate::default()),
            blocked: AtomicBool::new(false),
            pauses: AtomicU32::new(0),
            notes: Mutex::new(HashMap::new()),
            real: Arc::new(Real::new()),
        });
        let s = sh.clone();
        let join = std::thread::Builder::new().name("wiedergabe".into()).spawn(move || s.conduct()).ok();
        if join.is_none() {
            lock(&sh.progress).done = Some(Done::Failed(tr(NO_THREAD).into()));
        }
        Player { sh, join, started, limit }
    }

    pub fn stop(&self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        self.sh.arb.cv.notify_all();
    }

    pub fn progress(&self) -> Progress {
        lock(&self.sh.progress).clone()
    }

    /// Alles seit dem letzten Aufruf.
    pub fn take_tally(&self) -> Tally {
        std::mem::take(&mut lock(&self.sh.tally))
    }

    pub fn join(&mut self) {
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
        self.join();
    }
}

const NO_THREAD: &str = key!("Windows konnte einen Ablauf nicht starten.");
const USER: &str = key!("Du bist dran");
const MISSING: &str = key!("Fenster fehlt");
const BEHIND: &str = key!("Fenster ist nicht vorn");

/// So tief dürfen sich Abläufe gegenseitig aufrufen.
const MAX_CALLS: u32 = 16;
/// Kürzeste Haltezeit für Tasten und Maustasten: zwei Bilder bei 60 pro Sekunde, sonst
/// übersehen Spiele den Druck.
const MIN_HOLD: Duration = Duration::from_millis(33);
/// So lange steht die Maus vor dem Klick mindestens und höchstens still, damit das Spiel sie
/// über dem Knopf bemerkt. Dazwischen gilt die eingestellte Klickdauer.
const HOVER_MS: (u64, u64) = (25, 100);
/// Abstand zum Ziel auf den letzten Punkten des Wegs. Ein Sprung oder ein Pixel hin und zurück
/// innerhalb eines Bilds ist für viele Spiele keine Bewegung, der Knopf reagiert dann nicht.
const APPROACH: [i32; 5] = [32, 20, 11, 5, 2];
/// Nach dieser Zeit fährt die Maus auch dann neu an, wenn sie schon richtig steht: Der Knopf kann
/// erst seitdem unter ihr aufgetaucht sein.
const STALE: Duration = Duration::from_millis(500);
/// Bis zu dieser Haltezeit bleibt die Tastatur für andere Abläufe gesperrt.
const SHORT_HOLD: Duration = Duration::from_millis(60);
/// So lange braucht ein Programm, um nach einem fremden Klick das neue Bild zu zeigen.
const SETTLE_MS: u64 = 40;
/// Nach einem eigenen Klick nicht sofort dasselbe, noch nicht verschwundene Bild erneut treffen.
const AFTER_CLICK: Duration = Duration::from_millis(80);
const COLOR_REST: Duration = Duration::from_millis(30);
/// Texterkennung kostet mehr als ein Bildvergleich.
const READ_REST: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 250 });
/// Ab dieser Ähnlichkeit zeigt die Live-Ansicht, wo ein gesuchtes Bild am ehesten sein könnte.
const ALMOST: f32 = 0.5;
const SIZES: [f32; 4] = [0.9, 1.1, 0.8, 1.25];
/// Ein Bild in anderer Größe sieht nie genau gleich aus, dafür gibt es etwas Nachsicht.
pub const FIT_SLACK: f32 = 0.07;
/// Ab hier gilt das Fenster als weg und nicht nur kurz neu gestartet.
const GONE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// So nah beieinander gelten zwei Klicks als dieselbe Stelle.
const SAME_SPOT: i32 = 12;
/// War ein Bild so lange weg, hat der letzte Klick gewirkt.
const AWAY: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 2_000 });
/// Länger darf der Ablauf der Hilfe nicht brauchen.
const RESCUE: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 300_000 });

/// Ein Panic in einem Ablauf vergiftet Mutexe, die Daten darin bleiben brauchbar.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

const MOUSE: usize = 0;
const KEYS: usize = 1;
/// Bildsuche: nutzt selbst mehrere Kerne, deshalb immer nur eine gleichzeitig.
const LOOK: usize = 2;

#[derive(Default)]
struct Slot {
    owner: Option<usize>,
    /// Wer zuerst wartet, kommt zuerst dran.
    queue: VecDeque<usize>,
    /// Zählt jedes Nehmen und Freigeben.
    epoch: u64,
}

/// Vergibt Maus, Tastatur und Bildsuche an die Abläufe. Reihenfolge immer Maus, Tastatur,
/// Bildsuche, deshalb kann nichts verklemmen.
#[derive(Default)]
struct Arbiter {
    slots: Mutex<[Slot; 3]>,
    cv: Condvar,
}

impl Arbiter {
    fn take(&self, what: usize, me: usize, mut check: impl FnMut() -> Result<(), End>) -> Result<(), End> {
        let mut g = lock(&self.slots);
        g[what].queue.push_back(me);
        loop {
            let s = &mut g[what];
            if s.owner.is_none() && s.queue.front() == Some(&me) {
                s.queue.pop_front();
                s.owner = Some(me);
                s.epoch += 1;
                return Ok(());
            }
            g = self.cv.wait_timeout(g, Duration::from_millis(10)).unwrap_or_else(|e| e.into_inner()).0;
            drop(g);
            let r = check();
            g = lock(&self.slots);
            if r.is_err() {
                g[what].queue.retain(|x| *x != me);
                self.cv.notify_all();
                return r;
            }
        }
    }

    /// Nimmt die Sperre nur, wenn sie sofort frei ist.
    fn grab(&self, what: usize, me: usize) -> bool {
        let s = &mut lock(&self.slots)[what];
        let free = s.owner.is_none() && s.queue.is_empty();
        if free {
            s.owner = Some(me);
            s.epoch += 1;
        }
        free
    }

    fn give(&self, what: usize, me: usize) {
        let s = &mut lock(&self.slots)[what];
        if s.owner == Some(me) {
            s.owner = None;
            s.epoch += 1;
            self.cv.notify_all();
        }
    }

    fn leave(&self, me: usize) {
        (0..3).for_each(|w| self.give(w, me));
        lock(&self.slots).iter_mut().for_each(|s| s.queue.retain(|x| *x != me));
    }

    fn wanted(&self, what: usize) -> bool {
        !lock(&self.slots)[what].queue.is_empty()
    }

    fn epoch(&self, what: usize) -> u64 {
        lock(&self.slots)[what].epoch
    }
}

/// Alles, was gerade gedrückt ist, mit dem Ablauf, der es drückt.
#[derive(Default)]
struct Held {
    keys: Vec<(usize, Key)>,
    buttons: Vec<(usize, Button)>,
    /// Letzte selbst angefahrene Position in Makro-Koordinaten.
    pos: Option<(i32, i32)>,
    /// Während einer Pause ist nichts davon wirklich gedrückt.
    off: bool,
}

/// Lage des gebundenen Fensters und wie viel breiter und höher es jetzt ist als beim Einrichten.
/// Ohne Bindung sind Makro- und Bildschirmkoordinaten gleich.
#[derive(Clone, Copy)]
struct Room(Option<Win>, (f32, f32));

impl Default for Room {
    fn default() -> Self {
        Room(None, (1.0, 1.0))
    }
}

impl Room {
    /// Punkt aus dem Makro im Fenster, wie es jetzt ist.
    fn fit(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let k = |v: i32, k: f32| if k == 1.0 { v } else { (v as f64 * k as f64).round() as i32 };
        (k(x, self.1 .0), k(y, self.1 .1))
    }
    /// Bereich aus dem Makro. Wächst er mit, bekommt er Luft, weil nicht jedes Spiel genau mitwächst.
    fn fit_area(&self, a: Area) -> Area {
        if self.1 == (1.0, 1.0) {
            return a;
        }
        let ((x, y), (x2, y2)) = (self.fit((a.x, a.y)), self.fit((a.x.saturating_add(a.w), a.y.saturating_add(a.h))));
        let pad = |k: f32| 4 + ((k - 1.0).abs().min(1.0) * 40.0) as i32;
        let (px, py) = (pad(self.1 .0), pad(self.1 .1));
        Area { x: x - px, y: y - py, w: x2 - x + 2 * px, h: y2 - y + 2 * py }
    }
    fn abs(&self, x: i32, y: i32) -> (i32, i32) {
        self.0.map_or((x, y), |w| (x.saturating_add(w.area.x), y.saturating_add(w.area.y)))
    }
    fn rel(&self, x: i32, y: i32) -> (i32, i32) {
        self.0.map_or((x, y), |w| (x.saturating_sub(w.area.x), y.saturating_sub(w.area.y)))
    }
    fn holds(&self, x: i32, y: i32) -> bool {
        self.0.map_or(true, |w| (0..w.area.w).contains(&x) && (0..w.area.h).contains(&y))
    }
    fn clamp(&self, x: i32, y: i32) -> (i32, i32) {
        self.0.map_or((x, y), |w| (x.clamp(0, (w.area.w - 1).max(0)), y.clamp(0, (w.area.h - 1).max(0))))
    }
}

/// Zustand des Tors, durch das jede Eingabe muss.
#[derive(Default)]
struct Gate {
    next: Option<Instant>,
    why: Option<&'static str>,
    since: Option<Instant>,
    focus_at: Option<Instant>,
    /// Seit wann das Fenster fehlt und ob das schon gemeldet ist.
    gone: Option<(Instant, bool)>,
    room: Room,
}

enum End {
    /// Das ganze Makro ist vorbei, der Grund steht in `Shared::verdict`.
    Over,
    /// Eine Pause hat eine zusammenhängende Geste unterbrochen.
    Broken,
    NextRound,
    /// Hinter der innersten Schleife weitermachen.
    Leave,
    /// Ein aufgerufener Ablauf will, dass der Aufrufer von vorn beginnt.
    Again,
    /// Es hing fest: alles von vorn, auch die Aufrufer.
    Fresh,
    Fail(String),
}

struct Shared {
    m: Macro,
    store: Store,
    settings: Settings,
    host: Box<dyn Host>,
    started: Instant,
    deadline: Option<Instant>,
    stop: AtomicBool,
    over: AtomicBool,
    verdict: Mutex<Option<Done>>,
    progress: Mutex<Progress>,
    tally: Mutex<Tally>,
    arb: Arbiter,
    held: Mutex<Held>,
    /// Stand der Zähler je Name.
    counts: Mutex<HashMap<String, u32>>,
    gate: Mutex<Gate>,
    /// Gibt es überhaupt etwas, das eine Pause auslösen kann?
    guarded: bool,
    /// Kopie von "Tor zu" ohne Sperre.
    blocked: AtomicBool,
    pauses: AtomicU32,
    /// Letzte Meldung je Thema, für höchstens eine Zeile pro Minute.
    notes: Mutex<HashMap<String, Instant>>,
    real: Arc<Real>,
}

impl Shared {
    fn conduct(&self) {
        unsafe {
            timeBeginPeriod(1);
        }
        let set = &self.settings;
        let watch = (set.pause_on_user || set.corner_stop).then(|| {
            let own = [Some(set.record_vk), Some(set.play_vk), self.m.hotkey];
            Watch::start(self.real.clone(), own.into_iter().flatten().collect())
        });
        let tracks = self.m.tracks.iter().enumerate();
        let side = |i: usize, t: &Track| i > 0 && t.mode == TrackMode::Side && t.runs();
        lock(&self.progress).side = tracks.clone().filter(|(i, t)| side(*i, t)).count();
        self.log(|| self.opening());
        if let (Some(t), Some(f)) = (&self.m.target, self.m.fit.filter(|f| f.mode == FitMode::Resize)) {
            let now = self.host.window(t).filter(|w| !w.minimized && (w.area.w, w.area.h) != (f.w, f.h));
            if now.is_some() && !self.host.resize(t, f.w, f.h) {
                self.log(|| tf!("Das Fenster ließ sich nicht auf {} × {} bringen, Positionen und Bilder wachsen stattdessen mit", f.w, f.h));
            }
        }
        if watch.as_ref().is_some_and(|w| !w.active()) {
            self.log(|| tr("Windows lässt keine Überwachung zu: automatische Pause und Bildschirmecke wirken gerade nicht.").into());
        }
        if let Some(lead) = lead(&self.m) {
            let r = catch_unwind(AssertUnwindSafe(|| {
                std::thread::scope(|sc| {
                    for (i, _) in tracks.filter(|(i, t)| *i != lead && side(*i, t)) {
                        let b = std::thread::Builder::new().name(format!("ablauf-{i}"));
                        if b.spawn_scoped(sc, move || self.play(i, false)).is_err() {
                            self.finish(Done::Failed(tr(NO_THREAD).into()));
                        }
                    }
                    self.play(lead, true);
                })
            }));
            if let Err(p) = r {
                self.finish(Done::Failed(crash(&*p)));
            }
        }
        // Sicherheitsnetz: hier darf nichts mehr gedrückt sein.
        self.release(|_| true, |_| true);
        drop(watch);
        unsafe {
            timeEndPeriod(1);
        }
        let done = lock(&self.verdict).take().unwrap_or(Done::Finished);
        self.log(|| self.closing(&done));
        // Wer selbst stoppt, sitzt davor und braucht keine Nachricht. In einer Kette meldet sich erst das letzte Makro.
        let goes_on = self.m.next.is_some() && matches!(done, Done::Finished | Done::TimeUp);
        if done != Done::Stopped && !goes_on {
            self.alert(self.settings.phone.ended, || self.closing(&done));
        }
        {
            let mut p = lock(&self.progress);
            p.side = 0;
            p.paused = None;
            p.done = Some(done);
        }
        self.changed();
    }

    /// Ein ganzer Ablauf samt Aufräumen. Hier endet jeder Panic.
    fn play(&self, me: usize, lead: bool) {
        let speed = self.m.repeat.speed;
        let mut r = Run {
            sh: self,
            me,
            lead,
            speed: if speed.is_finite() { speed.clamp(0.1, 100.0) } else { 1.0 },
            mine: [false; 3],
            depth: [0; 3],
            strict: None,
            lag: Duration::ZERO,
            level: 0,
            loops: 0,
            sheens: HashMap::new(),
            proof: vec![],
            blind: false,
            shown: None,
            pics: HashMap::new(),
            rest: HashMap::new(),
            seed: (self.started.elapsed().as_nanos() as u64 ^ (me as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1,
            dirty: false,
            told: None,
            clicked: None,
            view: Room::default(),
            streak: Streak::default(),
            stuck: None,
            rescue: None,
            last_hit: Instant::now(),
            hits: 0,
            idles: 0,
        };
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| r.run(&self.m.tracks[me]))) {
            self.finish(Done::Failed(crash(&*p)));
        }
        self.release(|o| o == me, |o| o == me);
        self.arb.leave(me);
    }

    /// Der erste Grund zählt.
    fn finish(&self, d: Done) {
        lock(&self.verdict).get_or_insert(d);
        self.over.store(true, Ordering::Release);
        self.arb.cv.notify_all();
    }

    fn check(&self) -> Result<(), End> {
        if !self.over.load(Ordering::Acquire) {
            if self.stop.load(Ordering::Relaxed) || (self.settings.corner_stop && self.real.corner.load(Ordering::Relaxed)) {
                self.finish(Done::Stopped);
            } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
                self.finish(Done::TimeUp);
            } else {
                return Ok(());
            }
        }
        Err(End::Over)
    }

    fn changed(&self) {
        let _ = catch_unwind(AssertUnwindSafe(|| self.host.changed()));
    }

    fn log(&self, line: impl FnOnce() -> String) {
        if self.settings.log {
            let _ = catch_unwind(AssertUnwindSafe(|| self.host.log(&line())));
        }
    }

    /// Wie `log`, aber je Thema höchstens einmal pro Minute.
    fn note(&self, topic: &str, line: impl FnOnce() -> String) {
        if !self.settings.log {
            return;
        }
        {
            let mut n = lock(&self.notes);
            if n.get(topic).is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                return;
            }
            n.insert(topic.into(), Instant::now());
        }
        self.log(line);
    }

    fn opening(&self) -> String {
        let r = &self.m.repeat;
        let how = match r.mode {
            RepeatMode::Count if r.count <= 1 => tr("eine Runde").into(),
            RepeatMode::Count => tf!("{} Runden", r.count),
            RepeatMode::Duration => tf!("für {}", describe::secs(r.duration_s.saturating_mul(1000))),
            RepeatMode::Clock => tf!("bis {} Uhr", format!("{}:{:02}", r.clock_min / 60, r.clock_min % 60)),
            RepeatMode::Endless => tr("endlos").into(),
        };
        let side = match lock(&self.progress).side {
            0 => String::new(),
            1 => tr(", 1 Nebenablauf").into(),
            n => tf!(", {} Nebenabläufe", n),
        };
        tf!("Start: {} ({}{})", self.m.name, how, side)
    }

    fn closing(&self, done: &Done) -> String {
        let why = match done {
            Done::Finished => tr("alles erledigt"),
            Done::TimeUp => tr("Zeit ist um"),
            Done::Stopped if self.real.corner.load(Ordering::Relaxed) => tr("über die Bildschirmecke gestoppt"),
            Done::Stopped => tr("gestoppt"),
            Done::Failed(s) => s,
        };
        let p = lock(&self.progress);
        let time = describe::clock(self.started.elapsed().as_secs());
        tf!("Ende: {} (Runde {}, {} Treffer, Laufzeit {})", why, p.round, p.hits, time)
    }

    fn hit(&self, n: u32) {
        {
            let mut p = lock(&self.progress);
            p.hits = p.hits.saturating_add(n);
        }
        let mut t = lock(&self.tally);
        t.hits = t.hits.saturating_add(n);
    }

    // ---- Nachrichten aufs Handy

    /// Schickt etwas, das dieses Makro selbst bemerkt hat.
    fn alert(&self, on: bool, text: impl FnOnce() -> String) {
        if on && !self.settings.phone.url.is_empty() {
            self.message(&text(), self.settings.phone.shot);
        }
    }

    fn message(&self, text: &str, shot: bool) {
        let photo = if shot { self.photo() } else { None };
        let _ = catch_unwind(AssertUnwindSafe(|| self.host.message(format!("{}: {text}", self.m.name), photo)));
    }

    /// Foto des gebundenen Fensters, und nur davon. Liegt etwas davor, gibt es keins.
    fn photo(&self) -> Option<Vec<u8>> {
        let w = self.host.window(self.m.target.as_ref()?).filter(|w| w.active && !w.minimized)?;
        let f = self.host.look(w.area).filter(|f| !f.is_black())?;
        let f = if f.w > 1280 { f.resized(1280, (f.h * 1280 / f.w).max(1)) } else { f };
        f.png(None).ok()
    }

    // ---- Tor: Pausen und Fensterlage

    /// Schneller Blick, höchstens alle 15 ms wird wirklich nachgesehen.
    fn clear(&self) -> bool {
        if !self.guarded {
            return true;
        }
        let mut g = match self.gate.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return !self.blocked.load(Ordering::Relaxed),
        };
        if !g.next.is_some_and(|t| Instant::now() < t) {
            self.judge(&mut g);
        }
        g.why.is_none()
    }

    /// Sieht garantiert frisch nach. None: gerade darf nichts gesendet werden.
    fn room(&self) -> Option<Room> {
        if !self.guarded {
            return Some(Room::default());
        }
        let mut g = lock(&self.gate);
        if g.why.is_none() || !g.next.is_some_and(|t| Instant::now() < t) {
            self.judge(&mut g);
        }
        g.why.is_none().then_some(g.room)
    }

    fn judge(&self, g: &mut Gate) {
        let now = Instant::now();
        let mut why = self.trouble(&mut g.room);
        if why.is_some() {
            // Erst loslassen, dann alles andere: im fremden Fenster darf nichts gedrückt bleiben.
            self.blocked.store(true, Ordering::Relaxed);
            self.suspend();
        }
        if why == Some(BEHIND) && !g.focus_at.is_some_and(|t| now < t) {
            g.focus_at = Some(now + Duration::from_secs(1));
            if self.m.target.as_ref().is_some_and(|t| self.host.focus(t)) {
                why = self.trouble(&mut g.room);
            }
        }
        if why.is_none() {
            self.resume(&g.room);
            self.blocked.store(false, Ordering::Relaxed);
        }
        self.watch_gone(g, why == Some(MISSING));
        if why != g.why {
            match (g.why, why) {
                (None, Some(w)) => {
                    g.since = Some(now);
                    self.log(|| tf!("Pause: {}", tr(w)));
                }
                (_, Some(w)) => self.log(|| tf!("Weiter in Pause: {}", tr(w))),
                (_, None) => {
                    let s = g.since.take().map_or(0, |t| t.elapsed().as_secs());
                    self.log(|| tf!("Es geht weiter nach {} Pause", describe::secs(s * 1000)));
                }
            }
            g.why = why;
            lock(&self.progress).paused = why.map(|w| tr(w).into());
            self.changed();
        }
        let ms = match why {
            None => 15,
            Some(MISSING) => 250,
            Some(_) => 50,
        };
        g.next = Some(Instant::now() + Duration::from_millis(ms));
    }

    /// Meldet ein Fenster, das länger fehlt, und seine Rückkehr.
    fn watch_gone(&self, g: &mut Gate, missing: bool) {
        let Some(t) = &self.m.target else { return };
        match g.gone {
            None if missing => g.gone = Some((Instant::now(), false)),
            Some((since, false)) if missing && since.elapsed() >= GONE => {
                g.gone = Some((since, true));
                self.alert(self.settings.phone.gone, || tf!("„{}“ ist nicht mehr offen, das Makro wartet.", t.title));
            }
            Some((_, told)) if !missing => {
                g.gone = None;
                if told {
                    self.alert(self.settings.phone.gone, || tf!("„{}“ ist wieder da, es geht weiter.", t.title));
                }
            }
            _ => {}
        }
    }

    /// Sagt einmal, wenn das Fenster eine andere Größe hat als beim Einrichten.
    fn sized(&self, w: &Win) {
        let Some(f) = self.m.fit.filter(|f| (f.w, f.h) != (w.area.w, w.area.h)) else { return };
        let topic = format!("groesse {} {}", w.area.w, w.area.h);
        let (now, then) = (format!("{} × {}", w.area.w, w.area.h), format!("{} × {}", f.w, f.h));
        self.note(&topic, || match f.mode {
            FitMode::Off => tf!("Das Fenster ist gerade {} groß, eingerichtet wurde das Makro bei {}", now, then),
            _ => tf!("Das Fenster ist gerade {} groß statt {}, Positionen und Bilder wachsen mit", now, then),
        });
    }

    /// Spricht gerade etwas gegen Eingaben?
    fn trouble(&self, room: &mut Room) -> Option<&'static str> {
        if self.settings.pause_on_user && self.host.user_idle_ms() < self.settings.resume_after_s.max(1) as u64 * 1000 {
            return Some(USER);
        }
        let Some(t) = &self.m.target else { return None };
        match self.host.window(t) {
            None => Some(MISSING),
            Some(w) if !w.active || w.minimized || w.area.w <= 0 || w.area.h <= 0 => Some(BEHIND),
            Some(w) => {
                let size = |w: Win| (w.area.w, w.area.h);
                if room.0.map(size) != Some(size(w)) {
                    self.sized(&w);
                }
                *room = Room(Some(w), self.m.fit.map_or((1.0, 1.0), |f| f.factor(w.area.w, w.area.h)));
                None
            }
        }
    }

    /// Lässt alles los, merkt sich aber, was gedrückt war.
    fn suspend(&self) {
        let mut h = lock(&self.held);
        if h.off {
            return;
        }
        h.off = true;
        self.pauses.fetch_add(1, Ordering::AcqRel);
        self.lift(h.buttons.iter().map(|b| Out::Button(b.1, false)));
        self.lift(h.keys.iter().rev().map(|k| Out::Key(k.1, false)));
    }

    /// Drückt nach der Pause wieder, was die Abläufe noch halten.
    fn resume(&self, room: &Room) {
        let mut h = lock(&self.held);
        if !h.off {
            return;
        }
        h.off = false;
        for k in &h.keys {
            self.host.send(Out::Key(k.1, true));
        }
        if let (Some(p), false) = (h.pos, h.buttons.is_empty()) {
            let (x, y) = room.clamp(p.0, p.1);
            let (x, y) = room.abs(x, y);
            self.host.send(Out::Move(x, y));
        }
        for b in &h.buttons {
            self.host.send(Out::Button(b.1, true));
        }
    }

    /// Loslassen darf an nichts scheitern, auch nicht an einem Panic im Host.
    fn lift(&self, ups: impl Iterator<Item = Out>) {
        for e in ups {
            let once = || catch_unwind(AssertUnwindSafe(|| self.host.send(e))).is_ok();
            let _ = once() || once();
        }
    }

    /// Lässt Tasten und Maustasten der passenden Abläufe los, außer jemand anders hält sie noch.
    fn release(&self, keys: impl Fn(usize) -> bool, buttons: impl Fn(usize) -> bool) {
        let mut h = lock(&self.held);
        let (gone_b, b): (Vec<_>, Vec<_>) = h.buttons.drain(..).partition(|x| buttons(x.0));
        let (gone_k, k): (Vec<_>, Vec<_>) = h.keys.drain(..).partition(|x| keys(x.0));
        if !h.off {
            self.lift(gone_b.iter().filter(|g| !b.iter().any(|x| x.1 == g.1)).map(|g| Out::Button(g.1, false)));
            self.lift(gone_k.iter().rev().filter(|g| !k.iter().any(|x| x.1.vk == g.1.vk)).map(|g| Out::Key(g.1, false)));
        }
        h.buttons = b;
        h.keys = k;
    }
}

fn crash(p: &(dyn std::any::Any + Send)) -> String {
    let s = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned());
    tf!("Unerwarteter Fehler, alles wurde sauber angehalten. ({})", s.unwrap_or_default())
}

struct Picture {
    /// Vorlagen in mehreren Größen: das Original, dann passend zur Fenstergröße, dann "jede Größe".
    sizes: Vec<Template>,
    /// Zuletzt gefundene Größe.
    last: usize,
    /// Faktoren zur jetzigen Fenstergröße und wie viele Vorlagen es dafür gibt.
    fits: (Vec<f32>, usize),
    wide: bool,
}

/// Wie oft hintereinander dasselbe Bild an derselben Stelle angeklickt wurde.
#[derive(Default)]
struct Streak {
    file: String,
    at: (i32, i32),
    n: u32,
    /// So oft hat die Hilfe schon eingegriffen, ohne dass es weiterging.
    strikes: u32,
    /// Seit wann das Bild dort nicht mehr zu sehen ist.
    gone: Option<Instant>,
}

/// Stand der Dinge bei einem Blick auf den Bildschirm: Mausvergabe und Pausen.
type Seen = (u64, u32);

/// Treffer und ohne Treffer die ähnlichste Stelle samt dem, was dort steht.
type Spots = (Vec<Hit>, Option<(Hit, String)>);

fn spot_of(h: &Hit) -> Area {
    Area { x: h.x, y: h.y, w: h.w, h: h.h }
}

/// Sieht die Stelle noch aus wie eben? Ein paar flackernde Punkte zählen nicht.
fn calm(a: &Frame, b: &Frame) -> bool {
    let other = a.px.chunks_exact(4).zip(b.px.chunks_exact(4)).filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > 32)).count();
    (a.w, a.h) == (b.w, b.h) && other * 20 <= a.w * a.h
}

/// Wonach gesucht wird.
#[derive(Clone, Copy)]
enum What<'a> {
    Image { file: &'a str, accuracy: f32, any_size: bool },
    Text(&'a str),
}

impl<'a> What<'a> {
    fn name(self) -> &'a str {
        match self {
            What::Image { file, .. } => file,
            What::Text(t) => t,
        }
    }
    /// Für Protokoll und Live-Ansicht.
    fn shown(self) -> String {
        match self {
            What::Image { file, .. } => file.trim_end_matches(".png").into(),
            What::Text(t) => tf!("„{}“", t),
        }
    }
}

/// Ein Schritt, der etwas sucht und dann damit umgeht, egal ob Bild oder Text.
#[derive(Clone, Copy)]
struct Hunt<'a> {
    what: What<'a>,
    area: Option<Area>,
    wait_for: WaitFor,
    found: Found,
    offset: (i32, i32),
    all: bool,
    timeout_ms: Option<u64>,
    missing: Missing,
    /// Adresse des Schritts.
    key: usize,
}

/// Eine laufende Schleife.
struct Lap {
    start: usize,
    end: usize,
    /// Der wievielte Durchgang das ist.
    n: u32,
    of: Option<u32>,
}

struct Run<'a> {
    sh: &'a Shared,
    me: usize,
    lead: bool,
    speed: f32,
    mine: [bool; 3],
    depth: [u32; 3],
    /// In einer zusammenhängenden Geste: Pausenzähler zu deren Beginn.
    strict: Option<u32>,
    /// Summe aller Pausen. Die eigene Uhr steht währenddessen still.
    lag: Duration,
    level: u32,
    /// Offene Schleifen, auch die der Aufrufer.
    loops: usize,
    /// Je Text die Fassung, in der er zuletzt zu lesen war.
    sheens: HashMap<String, usize>,
    /// Ausschnitte zu den letzten Texttreffern, für den Vergleich kurz vor dem Klick.
    proof: Vec<Option<Frame>>,
    /// Beim letzten Lesen gab es gar keine Texterkennung.
    blind: bool,
    /// Schritt, dessen letzter Blick in der Live-Ansicht steht.
    shown: Option<usize>,
    pics: HashMap<String, Picture>,
    /// Frühester nächster Blick je Schritt.
    rest: HashMap<usize, Instant>,
    seed: u64,
    dirty: bool,
    told: Option<Instant>,
    /// Ende des letzten eigenen Klicks.
    clicked: Option<Instant>,
    /// Fensterlage beim letzten Foto.
    view: Room,
    streak: Streak,
    /// Woran es gerade hängt, als fertiger Satz, und zum wievielten Mal in Folge.
    stuck: Option<(String, u32)>,
    /// Seit wann die Hilfe läuft. Sie löst nicht noch einmal aus.
    rescue: Option<Instant>,
    /// Letzter Treffer irgendeines Ablaufs nach der eigenen Uhr, die in Pausen steht.
    last_hit: Instant,
    /// Trefferzahl des Makros beim letzten Nachsehen.
    hits: u32,
    /// So oft hintereinander kam zu lange kein Treffer.
    idles: u32,
}

impl<'a> Run<'a> {
    fn run(&mut self, t: &'a Track) {
        let rounds = (self.sh.m.repeat.mode == RepeatMode::Count).then_some(self.sh.m.repeat.count.max(1));
        let mut round = 0u32;
        loop {
            round = round.saturating_add(1);
            if self.lead {
                {
                    let mut p = lock(&self.sh.progress);
                    p.round = round;
                    p.step = 0;
                }
                self.dirty = true;
                if round > 1 {
                    self.sh.note("runde", || tf!("Runde {}", round));
                }
            }
            let r = self.round(t);
            self.end_round();
            if self.lead {
                lock(&self.sh.tally).rounds += 1;
            }
            match r {
                Ok(()) | Err(End::NextRound | End::Leave | End::Again | End::Broken | End::Fresh) => {}
                Err(End::Over) => return,
                Err(End::Fail(s)) => {
                    let s = if self.me > 0 && !t.name.is_empty() { format!("{}: {s}", t.name) } else { s };
                    return self.sh.finish(Done::Failed(s));
                }
            }
            if self.lead && rounds.is_some_and(|n| round >= n) {
                return self.sh.finish(Done::Finished);
            }
            // Mindestens 1 ms, damit ein Ablauf ohne Pausen den PC nicht flutet. Ohne das genaue
            // Warten aus sleep_until, das hier nur Rechenzeit kosten würde.
            std::thread::sleep(Duration::from_millis(1));
            if self.check().is_err() {
                return;
            }
        }
    }

    /// Der Hauptablauf beginnt jede Runde mit losgelassenen Tasten. In Nebenabläufen heißt "halten"
    /// ohne "loslassen" dagegen: die ganze Zeit. Die Maus gibt auch er ab, wenn ein anderer wartet.
    fn end_round(&mut self) {
        let me = self.me;
        let main = me == 0;
        if main || self.sh.arb.wanted(MOUSE) {
            self.sh.release(|o| main && o == me, |o| o == me);
        }
        (0..3).for_each(|w| self.let_go(w));
    }

    fn round(&mut self, t: &'a Track) -> Result<(), End> {
        let outer = self.loops;
        let r = self.steps(t);
        self.loops = outer;
        if self.lead && self.level == 0 {
            lock(&self.sh.progress).lap = None;
        }
        r
    }

    fn steps(&mut self, t: &'a Track) -> Result<(), End> {
        let (blocks, outer) = (loops(&t.steps), self.loops);
        let mut open: Vec<Lap> = vec![];
        let mut i = 0usize;
        loop {
            // Am Ende einer Schleife zurück an ihren Anfang, bis sie oft genug lief.
            while let Some(l) = open.last_mut().filter(|l| i >= l.end) {
                if l.of.is_some_and(|n| l.n >= n) {
                    open.pop();
                    continue;
                }
                l.n = l.n.saturating_add(1);
                if self.lead && self.level == 0 {
                    lock(&self.sh.progress).lap = Some((l.n, l.of));
                    self.dirty = true;
                }
                let (back, end) = (l.start + 1, l.end);
                let delay = t.steps.get(end).filter(|s| s.enabled).map_or(0, |s| s.delay_ms);
                self.pause(delay)?;
                // Eine Schleife ohne Pausen soll den PC nicht fluten. In einer leeren achtet sonst niemand aufs Festhängen.
                self.sleep(1)?;
                self.idle()?;
                i = back;
            }
            self.loops = outer + open.len();
            let Some(s) = t.steps.get(i) else { return Ok(()) };
            let mut skip = 0;
            if s.enabled {
                if self.lead {
                    let mut p = lock(&self.sh.progress);
                    if !s.is_loop() {
                        p.label = describe::title(&s.action);
                    }
                    if self.level == 0 {
                        p.step = i;
                        p.lap = open.last().map(|l| (l.n, l.of));
                    }
                    self.dirty = true;
                }
                self.pause(s.delay_ms)?;
                match self.step(&s.action) {
                    // Gehört die Schleife dem Aufrufer, geht es dort weiter.
                    Err(End::Leave) => match open.pop() {
                        Some(l) => {
                            i = l.end.saturating_add(1);
                            continue;
                        }
                        None => return Err(End::Leave),
                    },
                    r => skip = r?,
                }
                if let Action::Loop { times } = s.action {
                    if let Some(b) = blocks.iter().find(|b| b.0 == i) {
                        open.push(Lap { start: i, end: b.1, n: 1, of: times.map(|n| n.max(1)) });
                    }
                }
            }
            // Überspringen führt nie in eine Schleife hinein, sie zählt als ein Schritt, und aus der eigenen nicht hinaus.
            let stop = open.last().map_or(t.steps.len(), |l| l.end);
            i += 1;
            for _ in 0..skip {
                if i >= stop {
                    break;
                }
                i = blocks.iter().find(|b| b.0 == i && t.steps[i].enabled).map_or(i, |b| b.1).saturating_add(1);
            }
            i = i.min(stop);
        }
    }

    // ---- Zeit und Pausen

    /// Eigene Uhr, die in Pausen steht.
    fn now(&self) -> Instant {
        let n = Instant::now();
        n.checked_sub(self.lag).unwrap_or(n)
    }

    /// Muss in jeder Warteschleife stehen: bemerkt Stopp, Zeitlimit und Pausen.
    fn check(&mut self) -> Result<(), End> {
        self.sh.check()?;
        self.tell();
        if let Some(n) = self.strict {
            let calm = self.sh.clear() && self.sh.pauses.load(Ordering::Acquire) == n;
            return if calm { Ok(()) } else { Err(End::Broken) };
        }
        if self.sh.clear() {
            return Ok(());
        }
        let t = Instant::now();
        while !self.sh.clear() {
            std::thread::sleep(Duration::from_millis(10));
            self.sh.check()?;
            self.tell();
        }
        self.lag += t.elapsed();
        Ok(())
    }

    /// Meldet Fortschritt höchstens alle 15 ms, verschluckt aber nie den letzten Stand.
    fn tell(&mut self) {
        if self.dirty && !self.told.is_some_and(|t| t.elapsed() < Duration::from_millis(15)) {
            self.dirty = false;
            self.told = Some(Instant::now());
            self.sh.host.changed();
        }
    }

    fn sleep_until(&mut self, t: Instant) -> Result<(), End> {
        loop {
            self.check()?;
            let left = t.saturating_duration_since(self.now());
            if left.is_zero() {
                return Ok(());
            }
            if left > Duration::from_micros(300) {
                std::thread::sleep((left - Duration::from_micros(200)).min(Duration::from_millis(10)));
            } else {
                std::thread::yield_now();
            }
        }
    }

    fn sleep_for(&mut self, d: Duration) -> Result<(), End> {
        let n = self.now();
        self.sleep_until(n.checked_add(d).unwrap_or(n + Duration::from_secs(1 << 32)))
    }

    fn sleep(&mut self, ms: u64) -> Result<(), End> {
        self.sleep_for(Duration::from_millis(ms))
    }

    fn scaled(&self, ms: u64) -> Duration {
        Duration::from_secs_f64(ms as f64 / 1000.0 / self.speed as f64)
    }

    /// Pause, die mit dem Tempo skaliert. Gewolltes Warten zählt nicht als Festhängen.
    fn pause(&mut self, ms: u64) -> Result<(), End> {
        let t = self.now();
        self.sleep_for(self.scaled(ms))?;
        self.last_hit += self.now().saturating_duration_since(t);
        Ok(())
    }

    fn random(&mut self, max: u64) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        max.checked_add(1).map_or(self.seed, |n| self.seed % n)
    }

    // ---- Sperren

    fn with<T>(&mut self, what: usize, f: impl FnOnce(&mut Self) -> Result<T, End>) -> Result<T, End> {
        if !self.mine[what] {
            self.check()?;
            let (sh, me) = (self.sh, self.me);
            sh.arb.take(what, me, || self.check())?;
            self.mine[what] = true;
        }
        self.depth[what] += 1;
        let r = f(self);
        self.depth[what] -= 1;
        self.let_go(what);
        r
    }

    fn grab(&mut self, what: usize) -> bool {
        if !self.mine[what] {
            self.mine[what] = self.sh.arb.grab(what, self.me);
        }
        self.mine[what]
    }

    /// Die Maus bleibt gesperrt, solange dieser Ablauf eine Maustaste hält.
    fn let_go(&mut self, what: usize) {
        let me = self.me;
        let busy = self.depth[what] > 0 || (what == MOUSE && lock(&self.sh.held).buttons.iter().any(|b| b.0 == me));
        if self.mine[what] && !busy {
            self.mine[what] = false;
            self.sh.arb.give(what, me);
        }
    }

    // ---- Eingaben

    fn room(&mut self) -> Result<Room, End> {
        loop {
            self.check()?;
            if let Some(r) = self.sh.room() {
                return Ok(r);
            }
        }
    }

    /// Sendet, sobald das Tor offen ist. Alles, was bewegt oder drückt, geht hier durch.
    fn send(&mut self, e: Out) -> Result<(), End> {
        loop {
            let room = self.room()?;
            let mut h = lock(&self.sh.held);
            if h.off {
                continue;
            }
            let me = self.me;
            let mut e = e;
            // Vor dem Senden eintragen: selbst nach einem Panic mittendrin wird losgelassen.
            match &mut e {
                Out::Move(x, y) => {
                    let p = room.clamp(*x, *y);
                    h.pos = Some(p);
                    (*x, *y) = room.abs(p.0, p.1);
                }
                Out::Look(..) => h.pos = None,
                Out::Key(k, true) if !h.keys.iter().any(|x| x.0 == me && x.1.vk == k.vk) => h.keys.push((me, *k)),
                Out::Button(b, true) if !h.buttons.iter().any(|x| *x == (me, *b)) => h.buttons.push((me, *b)),
                _ => {}
            }
            self.sh.host.send(e);
            return Ok(());
        }
    }

    /// Loslassen wartet nie. Hält ein anderer Ablauf dieselbe Taste, bleibt sie unten.
    fn key_up(&mut self, k: Key) {
        let mut h = lock(&self.sh.held);
        let me = self.me;
        if !h.off && !h.keys.iter().any(|x| x.0 != me && x.1.vk == k.vk) {
            self.sh.host.send(Out::Key(k, false));
        }
        h.keys.retain(|x| x.0 != me || x.1.vk != k.vk);
    }

    fn button_up(&mut self, b: Button) {
        let mut h = lock(&self.sh.held);
        let me = self.me;
        if !h.off {
            self.sh.host.send(Out::Button(b, false));
        }
        h.buttons.retain(|x| *x != (me, b));
    }

    fn holds_key(&self, k: Key) -> bool {
        lock(&self.sh.held).keys.iter().any(|x| x.0 == self.me && x.1.vk == k.vk)
    }
    fn holds_button(&self, b: Button) -> bool {
        lock(&self.sh.held).buttons.contains(&(self.me, b))
    }

    /// Darf hier geklickt werden? Nie außerhalb des Fensters und nie auf ein anderes Programm darüber.
    fn reachable(&mut self, at: Option<(i32, i32)>) -> Result<bool, End> {
        let t0 = self.now();
        loop {
            let room = self.room()?;
            let (x, y) = at.unwrap_or_else(|| {
                let c = self.sh.host.cursor();
                room.rel(c.0, c.1)
            });
            if !room.holds(x, y) {
                self.sh.note("ausserhalb", || tf!("Klick ausgelassen, {}, {} liegt außerhalb des Fensters", x, y));
                return Ok(false);
            }
            let (ax, ay) = room.abs(x, y);
            self.sh.host.make_room(ax, ay);
            if !room.0.is_some_and(|w| self.sh.host.covered(&w, ax, ay)) {
                return Ok(true);
            }
            // Benachrichtigungen verschwinden nach wenigen Sekunden von selbst.
            if self.now().saturating_duration_since(t0) >= Duration::from_secs(8) {
                self.sh.note("verdeckt", || tf!("Klick ausgelassen, bei {}, {} liegt ein anderes Fenster darüber", x, y));
                return Ok(false);
            }
            self.sleep(50)?;
        }
    }

    /// Hinbewegen und handeln als eine Einheit. Kommt eine Pause dazwischen, ist das Ergebnis
    /// `Broken` und nichts davon bleibt gedrückt. false: der Punkt ist nicht erreichbar.
    fn attempt(&mut self, at: Option<(i32, i32)>, act: &mut dyn FnMut(&mut Self) -> Result<(), End>) -> Result<bool, End> {
        self.check()?;
        let before: Vec<Button> = self.own_buttons();
        let outer = self.strict.replace(self.sh.pauses.load(Ordering::Acquire));
        let r = (|| {
            if !self.reachable(at)? {
                return Ok(false);
            }
            match at {
                Some((x, y)) => {
                    let there = self.room()?.abs(x, y);
                    if self.sh.host.cursor() != there || !self.clicked.is_some_and(|t| t.elapsed() < STALE) {
                        let step = (self.sh.settings.click_ms as u64 / 6).clamp(5, 10);
                        // Vom linken und oberen Rand her bliebe kein Platz, dort von der anderen Seite.
                        let from = |v: i32, d: i32| if v > 40 { v - d } else { v.saturating_add(d) };
                        for d in APPROACH {
                            self.send(Out::Move(from(x, d), from(y, d / 2)))?;
                            self.sleep(step)?;
                        }
                        self.send(Out::Move(x, y))?;
                        self.sleep((self.sh.settings.click_ms as u64).clamp(HOVER_MS.0, HOVER_MS.1))?;
                    }
                }
                None => lock(&self.sh.held).pos = None,
            }
            act(self)?;
            Ok(true)
        })();
        self.strict = outer;
        if matches!(r, Err(End::Broken)) {
            for b in self.own_buttons() {
                if !before.contains(&b) {
                    self.button_up(b);
                }
            }
        }
        r
    }

    fn own_buttons(&self) -> Vec<Button> {
        lock(&self.sh.held).buttons.iter().filter(|b| b.0 == self.me).map(|b| b.1).collect()
    }

    /// Wie `attempt`, beginnt nach einer Pause aber von vorn. `at` ist ein Punkt aus dem Makro.
    fn gesture(&mut self, at: Option<(i32, i32)>, act: &mut dyn FnMut(&mut Self) -> Result<(), End>) -> Result<bool, End> {
        loop {
            let spot = match at {
                Some(p) => Some(self.room()?.fit(p)),
                None => None,
            };
            match self.attempt(spot, act) {
                Err(End::Broken) if self.strict.is_none() => {}
                r => return r,
            }
        }
    }

    fn click(&mut self, b: Button, double: bool) -> Result<(), End> {
        let hold = Duration::from_millis(self.sh.settings.click_ms.min(1000) as u64).max(MIN_HOLD);
        for n in 0..if double { 2 } else { 1 } {
            if n > 0 {
                self.sleep(40)?;
            }
            self.send(Out::Button(b, true))?;
            self.sleep_for(hold)?;
            self.button_up(b);
        }
        self.clicked = Some(Instant::now());
        Ok(())
    }

    /// Führt einen Schritt aus. Ergebnis: Anzahl danach zu überspringender Schritte.
    fn step(&mut self, a: &'a Action) -> Result<u32, End> {
        self.check()?;
        self.idle()?;
        match a {
            Action::Click { button, press, double, x, y, at_cursor } => {
                let at = (!at_cursor).then_some((*x, *y));
                let b = *button;
                match press {
                    Press::Tap => {
                        self.with(MOUSE, |r| r.gesture(at, &mut |r| r.click(b, *double)))?;
                    }
                    Press::Down if self.holds_button(b) => {}
                    Press::Down => {
                        self.with(MOUSE, |r| r.gesture(at, &mut |r| r.send(Out::Button(b, true))))?;
                    }
                    Press::Up => self.with(MOUSE, |r| {
                        if let Some(p) = at {
                            let (x, y) = r.room()?.fit(p);
                            r.send(Out::Move(x, y))?;
                            r.sleep(8)?;
                        }
                        r.button_up(b);
                        Ok(())
                    })?,
                }
            }
            Action::Drag { button, x1, y1, x2, y2, ms } => {
                let b = *button;
                let dur = self.scaled((*ms).max(30));
                self.with(MOUSE, |r| {
                    let room = r.room()?;
                    let end = room.fit((*x2, *y2));
                    if !room.holds(end.0, end.1) {
                        r.sh.note("ausserhalb", || tf!("Ziehen ausgelassen, {}, {} liegt außerhalb des Fensters", x2, y2));
                        return Ok(false);
                    }
                    r.gesture(Some((*x1, *y1)), &mut |r| {
                        let room = r.room()?;
                        let (from, to) = (room.fit((*x1, *y1)), room.fit((*x2, *y2)));
                        r.send(Out::Button(b, true))?;
                        r.sleep(15)?;
                        let t0 = r.now();
                        loop {
                            let f = (r.now().saturating_duration_since(t0).as_secs_f64() / dur.as_secs_f64()).min(1.0);
                            let e = f * f * (3.0 - 2.0 * f);
                            let at = |a: i32, b: i32| (a as f64 + (b as f64 - a as f64) * e).round() as i32;
                            r.send(Out::Move(at(from.0, to.0), at(from.1, to.1)))?;
                            if f >= 1.0 {
                                break;
                            }
                            r.sleep(8)?;
                        }
                        r.sleep(15)?;
                        r.button_up(b);
                        Ok(())
                    })
                })?;
            }
            Action::Path { points } => self.with(MOUSE, |r| {
                let room = r.room()?;
                let t0 = r.now();
                for &(t, x, y) in points {
                    r.sleep_until(t0 + r.scaled(t as u64))?;
                    let (x, y) = room.fit((x, y));
                    r.send(Out::Move(x, y))?;
                }
                Ok(())
            })?,
            // Nur die Zeiten folgen dem Tempo, die Zählerwerte bleiben exakt.
            Action::Look { moves } => self.with(MOUSE, |r| {
                let t0 = r.now();
                for &(t, dx, dy) in moves {
                    r.sleep_until(t0 + r.scaled(t as u64))?;
                    r.send(Out::Look(dx, dy))?;
                }
                Ok(())
            })?,
            Action::Scroll { notches, horizontal, at } => {
                let mut left = notches.unsigned_abs();
                self.with(MOUSE, |r| {
                    // Nach einer Pause neu hinfahren und nur den Rest scrollen.
                    r.gesture(*at, &mut |r| {
                        while left > 0 {
                            r.send(Out::Wheel(notches.signum(), *horizontal))?;
                            left -= 1;
                            r.pause(15)?;
                        }
                        Ok(())
                    })
                })?;
            }
            Action::Key { key, press: Press::Up, .. } => self.key_up(*key),
            Action::Key { key, press: Press::Down, .. } => {
                if !self.holds_key(*key) {
                    self.with(KEYS, |r| r.send(Out::Key(*key, true)))?;
                }
            }
            Action::Key { key, mods, press: Press::Tap, hold_ms } => self.tap(*key, *mods, *hold_ms)?,
            Action::Text { text, per_char_ms } => self.with(KEYS, |r| r.type_text(text, *per_char_ms))?,
            Action::Wait { ms, random_ms } => {
                let extra = self.random(*random_ms);
                self.pause(ms.saturating_add(extra))?;
            }
            Action::Image(s) => {
                self.load(&s.file)?;
                return self.hunt(&Hunt {
                    what: What::Image { file: &s.file, accuracy: s.accuracy, any_size: s.any_size },
                    area: s.area,
                    wait_for: s.wait_for,
                    found: s.found,
                    offset: s.offset,
                    all: s.all,
                    timeout_ms: s.timeout_ms,
                    missing: s.missing,
                    key: address(s),
                });
            }
            Action::Find(s) => {
                return self.hunt(&Hunt {
                    what: What::Text(&s.text),
                    area: s.area,
                    wait_for: s.wait_for,
                    found: s.found,
                    offset: (0, 0),
                    all: s.all,
                    timeout_ms: s.timeout_ms,
                    missing: s.missing,
                    key: address(s),
                });
            }
            Action::Color(s) => return self.color(s),
            Action::Branch(s) => return self.branch(s),
            Action::Count(s) => return self.count_up(s),
            // Darum kümmert sich `steps`.
            Action::Loop { .. } | Action::LoopEnd => {}
            Action::Notify { text, shot } => {
                if self.sh.settings.phone.url.is_empty() {
                    self.sh.note("nachricht", || tr("Nachricht nicht geschickt, in den Einstellungen fehlt die Adresse").into());
                } else {
                    self.sh.message(text, *shot);
                }
            }
        }
        Ok(0)
    }

    fn tap(&mut self, key: Key, mods: Mods, hold_ms: u64) -> Result<(), End> {
        let hold = self.scaled(hold_ms).max(MIN_HOLD);
        if mods != Mods::default() {
            // Ein fremder Klick während Strg wäre ein Strg-Klick, deshalb auch die Maus sperren.
            return self.with(MOUSE, |r| {
                r.with(KEYS, |r| {
                    let own: Vec<Key> = input::mod_keys(mods).into_iter().filter(|k| !r.holds_key(*k)).collect();
                    for m in &own {
                        r.send(Out::Key(*m, true))?;
                        r.sleep(8)?;
                    }
                    r.send(Out::Key(key, true))?;
                    r.hold(key, hold)?;
                    r.key_up(key);
                    for m in own.iter().rev() {
                        r.sleep(5)?;
                        r.key_up(*m);
                    }
                    Ok(())
                })
            });
        }
        if hold <= SHORT_HOLD {
            return self.with(KEYS, |r| {
                r.send(Out::Key(key, true))?;
                r.hold(key, hold)?;
                r.key_up(key);
                Ok(())
            });
        }
        // Langes Halten ohne Sperre, damit andere Abläufe weiter tippen können.
        self.with(KEYS, |r| r.send(Out::Key(key, true)))?;
        self.hold(key, hold)?;
        self.key_up(key);
        Ok(())
    }

    /// Hält eine Taste und wiederholt sie wie eine echte Tastatur, aber nie mitten in die
    /// Kombination eines anderen Ablaufs.
    fn hold(&mut self, k: Key, total: Duration) -> Result<(), End> {
        let t0 = self.now();
        let mut next = Duration::from_millis(500);
        while next < total {
            self.sleep_until(t0 + next)?;
            if self.grab(KEYS) {
                self.send(Out::Key(k, true))?;
                self.let_go(KEYS);
            }
            next += Duration::from_millis(33);
        }
        self.sleep_until(t0.checked_add(total).unwrap_or(t0))
    }

    fn type_text(&mut self, text: &str, per_char_ms: u64) -> Result<(), End> {
        let per = self.scaled(per_char_ms);
        // Halb halten, halb warten: kurze 2-ms-Tipper übersehen viele Spiele.
        let hold = (per / 2).clamp(Duration::from_millis(2), MIN_HOLD);
        for c in text.chars() {
            let t0 = self.now();
            let shifted = |m: Mods| m != Mods::default();
            match input::char_key(c) {
                // Umschalt würde den gleichzeitigen Klick eines anderen Ablaufs verfälschen.
                CharKey::Key(k, m) if !shifted(m) || self.grab(MOUSE) => {
                    let own: Vec<Key> = input::mod_keys(m).into_iter().filter(|k| !self.holds_key(*k)).collect();
                    for m in &own {
                        self.send(Out::Key(*m, true))?;
                    }
                    self.send(Out::Key(k, true))?;
                    self.sleep_for(hold)?;
                    self.key_up(k);
                    for m in &own {
                        self.key_up(*m);
                    }
                    self.let_go(MOUSE);
                }
                _ => self.send(Out::Char(c))?,
            }
            self.sleep_until(t0.checked_add(per).unwrap_or(t0))?;
        }
        Ok(())
    }

    // ---- Sehen

    fn wait_rest(&mut self, key: usize) -> Result<(), End> {
        let left = self.rest.get(&key).map(|t| t.saturating_duration_since(Instant::now()));
        left.map_or(Ok(()), |d| self.sleep_for(d))
    }

    /// Bildsuchen halten Abstand, teure mindestens so lange, wie sie selbst dauern.
    fn set_rest(&mut self, key: usize, began: Instant, least: Duration) {
        self.rest.insert(key, Instant::now() + began.elapsed().max(least));
    }

    fn interval(&self) -> Duration {
        Duration::from_millis(self.sh.settings.image_interval_ms.clamp(10, 60_000))
    }

    fn timed_out(&self, t0: Instant, timeout_ms: Option<u64>) -> bool {
        timeout_ms.is_some_and(|ms| self.now().saturating_duration_since(t0) >= Duration::from_millis(ms))
    }

    fn seen(&self) -> Seen {
        (self.sh.arb.epoch(MOUSE), self.sh.pauses.load(Ordering::Acquire))
    }

    /// Hat seit dem Blick jemand anders die Maus gehabt oder gab es eine Pause? Das eigene Nehmen
    /// der Sperre zählt einmal.
    fn stale(&self, seen: Seen) -> bool {
        let now = self.seen();
        now.0 > seen.0 + 1 || now.1 != seen.1
    }

    /// Bildschirmfoto relativ zum Fenster, `area` ist ein Bereich aus dem Makro. None: kein Bild
    /// bekommen oder Bereich außerhalb. `self.view` ist danach die Fensterlage dazu.
    fn shoot(&mut self, area: Option<Area>) -> Result<Option<Frame>, End> {
        let room = self.room()?;
        self.view = room;
        let a = match (room.0, area.map(|a| room.fit_area(a))) {
            (None, a) => a.unwrap_or_else(input::virtual_screen),
            (Some(w), None) => w.area,
            (Some(w), Some(a)) => {
                let Some(a) = overlap(a, w.area.w, w.area.h) else { return Ok(None) };
                let (x, y) = room.abs(a.x, a.y);
                Area { x, y, ..a }
            }
        };
        let f = self.snap(a);
        if f.as_ref().is_some_and(|f| f.w * f.h >= 10_000 && f.is_black()) {
            self.sh.note("schwarz", || tr("Der Bildschirm ist komplett schwarz. Stell das Spiel auf randloses Fenster statt Vollbild.").into());
        }
        Ok(f)
    }

    /// Foto von `a` auf dem Bildschirm, danach relativ zum Fenster in `self.view`.
    fn snap(&self, a: Area) -> Option<Frame> {
        let mut f = self.sh.host.look(a)?;
        (f.x, f.y) = self.view.rel(f.x, f.y);
        Some(f)
    }

    /// Text zu lesen dauert, bis zum Klick kann alles anders aussehen. Deshalb vorher ein frischer Blick
    /// auf die Fundstellen: Hat sich dort etwas geändert, wird nur diese Stelle neu gelesen.
    /// Übrig bleibt, was noch da ist.
    fn still_there(&mut self, what: What, hits: Vec<Hit>) -> Result<Vec<Hit>, End> {
        let What::Text(want) = what else { return Ok(hits) };
        let proof = std::mem::take(&mut self.proof);
        self.with(LOOK, |r| {
            let mut out: Vec<Hit> = vec![];
            for (n, h) in hits.into_iter().enumerate() {
                let Some(Some(was)) = proof.get(n) else {
                    out.push(h);
                    continue;
                };
                // Ringsum etwas Luft, falls der Text ein Stück gewandert ist.
                let d = h.h.clamp(8, 60);
                let around = Area { x: h.x.saturating_sub(d), y: h.y.saturating_sub(d), w: h.w.saturating_add(2 * d), h: h.h.saturating_add(2 * d) };
                r.view = r.room()?;
                let around = match r.view.0 {
                    Some(w) => overlap(around, w.area.w, w.area.h),
                    None => Some(around),
                };
                let (x, y) = around.map_or((0, 0), |a| r.view.abs(a.x, a.y));
                let Some(now) = around.and_then(|a| r.snap(Area { x, y, ..a })) else { continue };
                if now.crop(spot_of(&h)).is_some_and(|n| calm(was, &n)) {
                    out.push(h);
                    continue;
                }
                let new = r.read(&mut Page::new(Cow::Owned(now)), want, false)?.and_then(|s| s.0.into_iter().next());
                let known = |h: &Hit| out.iter().any(|o| (o.x - h.x).abs() < o.w && (o.y - h.y).abs() < o.h);
                out.extend(new.filter(|h| !known(h)));
            }
            Ok(out)
        })
    }

    fn load(&mut self, file: &str) -> Result<(), End> {
        if !self.pics.contains_key(file) {
            let t = Template::load(&self.sh.store.image(file))
                .map_err(|_| End::Fail(tf!("Das Bild {} fehlt. Nimm es im Schritt neu auf.", file)))?;
            self.pics.insert(file.into(), Picture { sizes: vec![t], last: 0, fits: (vec![], 0), wide: false });
        }
        Ok(())
    }

    /// Alle Treffer auf diesem Foto und ohne Treffer die ähnlichste Stelle samt dem, was dort steht.
    /// None: Windows hat den Text nicht gelesen, das heißt weder ja noch nein.
    fn spot(&mut self, page: &mut Page, what: What, all: bool) -> Result<Option<Spots>, End> {
        match what {
            What::Image { file, accuracy, any_size } => {
                let (hits, near) = self.seek(page.frame(), file, accuracy, any_size)?;
                Ok(Some((hits, near.map(|h| (h, String::new())))))
            }
            What::Text(want) => self.read(page, want, all),
        }
    }

    fn read(&mut self, page: &mut Page, want: &str, all: bool) -> Result<Option<Spots>, End> {
        let sh = self.sh;
        let first = self.sheens.entry(want.into()).or_default();
        let s = sh.host.text(page, want, all, first, &|| sh.check().is_ok());
        sh.check()?;
        self.blind = s.blind;
        if s.unsure {
            let why = if s.blind { text::NO_READER } else { text::SILENT };
            sh.note(why, || tr(why).into());
            return Ok(None);
        }
        if s.hits.is_empty() {
            sh.note(&format!("fehlt text {want}"), || match &s.near {
                Some((_, there)) => tf!("Nicht gefunden: „{}“, am ähnlichsten „{}“", want, there),
                None => tf!("Nicht gefunden: „{}“", want),
            });
        }
        self.proof = s.hits.iter().map(|h| page.frame().crop(spot_of(h))).collect();
        Ok(Some((s.hits, s.near)))
    }

    /// Alle Treffer eines geladenen Bilds, auf Wunsch auch in anderen Größen, sonst die ähnlichste Stelle.
    fn seek(&mut self, f: &Frame, file: &str, accuracy: f32, any_size: bool) -> Result<(Vec<Hit>, Option<Hit>), End> {
        let Some(p) = self.pics.get_mut(file) else { return Ok((vec![], None)) };
        let fits = match (self.sh.m.fit, self.view.0) {
            (Some(x), Some(w)) => x.sizes(p.sizes[0].made, w.area.w, w.area.h),
            _ => vec![],
        };
        let grow = |p: &mut Picture, k: &[f32]| {
            let more: Vec<Template> = k.iter().filter_map(|k| p.sizes[0].scaled(*k)).collect();
            p.sizes.extend(more);
        };
        if p.fits.0 != fits {
            p.sizes.truncate(1);
            grow(p, &fits);
            (p.last, p.wide) = (0, false);
            p.fits = (fits, p.sizes.len() - 1);
        }
        if any_size && !p.wide {
            p.wide = true;
            let k = p.fits.0.first().copied().unwrap_or(1.0);
            grow(p, &SIZES.map(|s| s * k));
        }
        let n = if any_size { p.sizes.len() } else { 1 + p.fits.1 };
        let first = if p.last < n { p.last } else { 0 };
        let mut near: Option<Hit> = None;
        for i in std::iter::once(first).chain((0..n).filter(|i| *i != first)) {
            self.sh.check()?;
            let slack = if i > 0 && p.fits.1 > 0 { FIT_SLACK } else { 0.0 };
            let (hits, best) = vision::find_or_best(f, &p.sizes[i], (accuracy - slack).max(accuracy.min(0.5)));
            if !hits.is_empty() {
                p.last = i;
                return Ok((hits, None));
            }
            near = near.into_iter().chain(best).max_by(|a, b| a.score.total_cmp(&b.score));
        }
        self.sh.note(&format!("fehlt {file}"), || match near {
            Some(b) => tf!("Nicht gefunden: {}, am ähnlichsten {} (nötig {})", file, grade(b.score), grade(accuracy)),
            None => tf!("Nicht gefunden: {}", file),
        });
        Ok((vec![], near))
    }

    /// Zeigt in der Live-Ansicht, was dieser Blick gesehen hat.
    fn show(&mut self, key: usize, what: What, area: Option<Area>, hits: &[Hit], near: &Option<(Hit, String)>) {
        self.shown = self.sh.host.live().then_some(key);
        if self.shown.is_none() {
            return;
        }
        let place = |h: &Hit| {
            let (x, y) = self.view.abs(h.x, h.y);
            Area { x, y, w: h.w, h: h.h }
        };
        let pct = |v: f32| lang::percent(v.clamp(0.0, 1.0));
        let name = what.shown();
        let mut marks: Vec<Mark> =
            hits.iter().map(|h| Mark { area: place(h), label: format!("{name} {}", pct(h.score)), ok: true }).collect();
        if let Some((h, there)) = near.as_ref().filter(|n| hits.is_empty() && n.0.score >= ALMOST) {
            let label = match what {
                What::Image { accuracy, .. } => tf!("{} {}, nötig {}", name, pct(h.score), pct(accuracy)),
                What::Text(_) => tf!("{} gesucht, hier steht „{}“", name, there),
            };
            marks.push(Mark { area: place(h), label, ok: false });
        }
        self.report(key, area, marks);
    }

    /// `area` ist ein Bereich aus dem Makro.
    fn report(&self, key: usize, area: Option<Area>, marks: Vec<Mark>) {
        let area = area.and_then(|a| match self.view.0 {
            Some(w) => overlap(self.view.fit_area(a), w.area.w, w.area.h),
            None => Some(a),
        });
        let area = area.map(|a| {
            let (x, y) = self.view.abs(a.x, a.y);
            Area { x, y, ..a }
        });
        let _ = catch_unwind(AssertUnwindSafe(|| self.sh.host.saw(key, Some(Sighting { area, marks }))));
    }

    /// Klickt die Treffer der Reihe nach an, die Maussperre muss gehalten sein. Ergebnis: die
    /// wirklich bedienten, ohne verdeckte und unerreichbare. None: eine Pause kam dazwischen, neu suchen.
    fn serve(&mut self, file: &str, hits: &[Hit], found: Found, offset: (i32, i32)) -> Result<Option<Vec<Hit>>, End> {
        let base = self.pics.get(file).map_or(1, |p| p.sizes[0].width()).max(1);
        let mut served = vec![];
        for h in hits {
            let k = h.w as f32 / base as f32;
            let (cx, cy) = h.center();
            let off = |v: i32| (v as f32 * k).round() as i32;
            let at = (cx.saturating_add(off(offset.0)), cy.saturating_add(off(offset.1)));
            let r = self.attempt(Some(at), &mut |r| match found {
                Found::Click => r.click(Button::Left, false),
                Found::DoubleClick => r.click(Button::Left, true),
                Found::RightClick => r.click(Button::Right, false),
                Found::Move | Found::Nothing => Ok(()),
            });
            match r {
                Err(End::Broken) => return Ok(None),
                r => {
                    if r? {
                        served.push(*h);
                    }
                }
            }
        }
        Ok(Some(served))
    }

    /// Zählt und protokolliert bediente Treffer.
    fn count(&mut self, what: What, hits: &[Hit], found: Found) {
        self.sh.hit(hits.len() as u32);
        if let Some(h) = hits.first() {
            if let What::Image { file, .. } = what {
                *lock(&self.sh.tally).pics.entry(file.into()).or_default() += hits.len() as u32;
            }
            self.same_again(what.name(), h.center(), matches!(found, Found::Click | Found::DoubleClick | Found::RightClick));
            let (x, y) = h.center();
            let more = if hits.len() > 1 { tf!(" und {} weitere", hits.len() - 1) } else { String::new() };
            let name = if let What::Text(_) = what { what.shown() } else { what.name().into() };
            self.sh.log(|| tf!("Treffer: {}, Güte {}, bei {}, {}{}", name, grade(h.score), x, y, more));
        }
    }

    /// Ein Blick für einen Such-Schritt. None: kein Foto bekommen oder unverändert seit `last`.
    fn look(&mut self, s: &Hunt, last: &mut Option<Frame>) -> Result<Option<Vec<Hit>>, End> {
        self.with(LOOK, |r| {
            let began = Instant::now();
            let f = r.shoot(s.area)?;
            // Wird die Live-Ansicht mittendrin eingeschaltet, sollen ihre Rahmen sofort kommen.
            let live = r.sh.host.live();
            let news = live && r.shown != Some(s.key);
            let same = |f: &Frame| !news && last.as_ref().is_some_and(|l| (l.x, l.y, l.w, l.h) == (f.x, f.y, f.w, f.h) && l.px == f.px);
            let hits = match f {
                // Gleiches Bild, gleiches Ergebnis: das spart beim langen Warten fast die ganze Rechenzeit.
                Some(f) if !same(&f) => {
                    let mut page = Page::new(Cow::Owned(f));
                    let found = r.spot(&mut page, s.what, s.all)?;
                    // Was nicht gelesen wurde, muss auch auf demselben Bild noch einmal versucht werden.
                    *last = found.is_some().then(|| page.into_frame());
                    found.map(|(mut hits, near)| {
                        if hits.is_empty() {
                            r.gone(s.what.name(), s.area);
                        }
                        if !s.all {
                            hits.truncate(1);
                        }
                        r.show(s.key, s.what, s.area, &hits, &near);
                        hits
                    })
                }
                Some(_) => {
                    if live {
                        r.sh.host.saw(s.key, None);
                    }
                    None
                }
                None => None,
            };
            let least = if let What::Text(_) = s.what { r.interval().max(READ_REST) } else { r.interval() };
            r.set_rest(s.key, began, least);
            Ok(hits)
        })
    }

    fn hunt(&mut self, s: &Hunt) -> Result<u32, End> {
        let t0 = self.now();
        let (mut last, mut blank) = (None, false);
        loop {
            self.wait_rest(s.key)?;
            let seen = self.seen();
            let done = match self.look(s, &mut last)? {
                None if self.blind && matches!(s.what, What::Text(_)) => return Err(End::Fail(tr(text::NO_READER).into())),
                None => false,
                // Die Texterkennung übersieht auch mal ein Wort, deshalb zählt erst der zweite leere Blick.
                Some(h) if s.wait_for == WaitFor::Vanish && h.is_empty() && matches!(s.what, What::Text(_)) && !blank => {
                    (last, blank) = (None, true);
                    continue;
                }
                Some(h) if s.wait_for == WaitFor::Vanish => {
                    blank = false;
                    h.is_empty()
                }
                Some(h) if h.is_empty() => false,
                Some(h) => {
                    let ok = self.react(s, h, seen)?;
                    last = None;
                    ok
                }
            };
            if done {
                self.unstick()?;
                return Ok(0);
            }
            if self.timed_out(t0, s.timeout_ms) {
                break;
            }
            self.idle()?;
        }
        self.missing(s.missing, match (s.what, s.wait_for) {
            (What::Image { .. }, WaitFor::Appear) => tr("Bild nicht gefunden, Makro gestoppt."),
            (What::Image { .. }, WaitFor::Vanish) => tr("Bild ist nicht verschwunden, Makro gestoppt."),
            (What::Text(_), WaitFor::Appear) => tr("Text nicht gefunden, Makro gestoppt."),
            (What::Text(_), WaitFor::Vanish) => tr("Text ist nicht verschwunden, Makro gestoppt."),
        })
    }

    /// false: das Gesuchte ist inzwischen weg.
    fn react(&mut self, s: &Hunt, hits: Vec<Hit>, seen: Seen) -> Result<bool, End> {
        if s.found == Found::Nothing {
            self.count(s.what, &hits, s.found);
            return Ok(true);
        }
        self.with(MOUSE, |r| {
            // Der Klick eines anderen Ablaufs kann den Bildschirm verändert haben.
            let hits = if r.stale(seen) {
                r.sleep(SETTLE_MS)?;
                r.look(s, &mut None)?.unwrap_or_default()
            } else {
                hits
            };
            let hits = r.still_there(s.what, hits)?;
            let served = if hits.is_empty() { None } else { r.serve(s.what.name(), &hits, s.found, s.offset)? };
            if let Some(served) = &served {
                r.count(s.what, served, s.found);
                r.set_rest(s.key, Instant::now(), AFTER_CLICK);
            }
            Ok(served.is_some())
        })
    }

    fn color(&mut self, s: &ColorStep) -> Result<u32, End> {
        let t0 = self.now();
        loop {
            self.wait_rest(address(s))?;
            let began = Instant::now();
            let f = self.shoot(Some(around(s.x, s.y)))?;
            let there = f.is_some_and(|f| self.tint(address(s), &f, (s.x, s.y), s.rgb, s.tolerance));
            self.set_rest(address(s), began, COLOR_REST);
            if there == (s.wait_for == WaitFor::Appear) {
                if there {
                    self.count_color(s.x, s.y, s.rgb);
                }
                return Ok(0);
            }
            if self.timed_out(t0, s.timeout_ms) {
                break;
            }
            self.idle()?;
        }
        self.missing(s.missing, match s.wait_for {
            WaitFor::Appear => tr("Farbe nicht gefunden, Makro gestoppt."),
            WaitFor::Vanish => tr("Farbe ist nicht verschwunden, Makro gestoppt."),
        })
    }

    /// Hat der Punkt aus dem Makro auf diesem Foto die gesuchte Farbe?
    fn tint(&self, key: usize, f: &Frame, at: (i32, i32), rgb: [u8; 3], tolerance: u8) -> bool {
        let (x, y) = self.view.fit(at);
        let Some(c) = f.mean3(x, y) else { return false };
        let ok = vision::color_near(c, rgb, tolerance);
        if self.sh.host.live() {
            let hex = |[r, g, b]: [u8; 3]| format!("#{r:02X}{g:02X}{b:02X}");
            let label = if ok { hex(c) } else { tf!("{} statt {}", hex(c), hex(rgb)) };
            let (x, y) = self.view.abs(x, y);
            let area = Area { x: x.saturating_sub(6), y: y.saturating_sub(6), w: 13, h: 13 };
            self.report(key, None, vec![Mark { area, label, ok }]);
        }
        ok
    }

    fn count_color(&self, x: i32, y: i32, [r, g, b]: [u8; 3]) {
        self.sh.hit(1);
        self.sh.note(&format!("farbe {x} {y}"), || tf!("Farbe {} bei {}, {} erkannt", format!("#{r:02X}{g:02X}{b:02X}"), x, y));
    }

    // ---- Hilfe beim Festhängen

    /// Merkt sich, ob immer wieder dasselbe angeklickt wird. Jedes andere Bild heißt: Es geht voran.
    /// Ebenso, wenn das Bild zwischendurch weg war.
    fn same_again(&mut self, file: &str, at: (i32, i32), click: bool) {
        let g = &self.sh.m.guard;
        if !g.on || self.rescue.is_some() {
            return;
        }
        let now = self.now();
        let s = &mut self.streak;
        let near = |a: i32, b: i32| (a as i64 - b as i64).abs() <= SAME_SPOT as i64;
        let back = s.gone.take().is_some_and(|t| now.saturating_duration_since(t) >= AWAY);
        if back || s.file != file || !near(s.at.0, at.0) || !near(s.at.1, at.1) {
            *s = Streak { file: file.into(), at, ..Streak::default() };
        }
        if !click {
            return;
        }
        s.n += 1;
        if s.n >= g.tries.max(2) {
            let name = file.trim_end_matches(".png");
            s.strikes += 1;
            self.stuck = Some((tf!("Hängt fest: „{}“ wurde {}-mal angeklickt, ohne dass sich etwas getan hat", name, s.n), s.strikes));
            s.n = 0;
        }
    }

    /// Das Bild ist in diesem Bereich gerade nicht zu sehen.
    fn gone(&mut self, file: &str, area: Option<Area>) {
        let s = &self.streak;
        if s.file != file || s.gone.is_some() {
            return;
        }
        let ((x, y), view) = (s.at, self.view);
        let inside = |a: Area| x >= a.x && y >= a.y && x < a.x.saturating_add(a.w) && y < a.y.saturating_add(a.h);
        if area.is_none_or(|a| inside(view.fit_area(a))) {
            self.streak.gone = Some(self.now());
        }
    }

    /// Zu lange gar kein Treffer? Und bricht die Hilfe ab, wenn sie selbst nicht zum Ende kommt.
    fn idle(&mut self) -> Result<(), End> {
        if let Some(t) = self.rescue {
            if self.now().saturating_duration_since(t) < RESCUE {
                return Ok(());
            }
            self.sh.log(|| tr("Die Hilfe kam nicht zum Ende, das Makro beginnt von vorn").into());
            return Err(End::Fresh);
        }
        let g = &self.sh.m.guard;
        if !g.on || g.idle_min == 0 || !self.lead {
            return Ok(());
        }
        let hits = lock(&self.sh.progress).hits;
        if hits != self.hits {
            (self.hits, self.idles, self.last_hit) = (hits, 0, self.now());
        }
        let quiet = self.now().saturating_duration_since(self.last_hit);
        if quiet < idle_limit(g.idle_min) {
            return Ok(());
        }
        self.last_hit = self.now();
        self.idles += 1;
        self.stuck = Some((tf!("Hängt fest: seit {} kein Treffer", describe::secs(g.idle_min as u64 * 60_000)), self.idles));
        self.unstick()
    }

    /// Hängt es fest, läuft der gewählte Ablauf und danach beginnt alles von vorn. Hilft das nicht,
    /// werden die Abstände immer länger. Aufs Handy geht nur die erste Meldung.
    fn unstick(&mut self) -> Result<(), End> {
        let Some((what, strikes)) = self.stuck.take() else { return Ok(()) };
        let sh = self.sh;
        sh.log(|| what.clone());
        lock(&sh.tally).stuck += 1;
        if strikes == 1 {
            sh.alert(sh.settings.phone.stuck, || what);
        }
        self.sleep(strikes.saturating_sub(1).min(6) as u64 * 10_000)?;
        if let Some(id) = sh.m.guard.run.as_deref().filter(|id| sh.m.track(id).is_some()) {
            // Die Hilfe soll nicht mit Tasten arbeiten, die der hängende Ablauf noch hält.
            let me = self.me;
            sh.release(|o| o == me, |o| o == me);
            self.rescue = Some(self.now());
            let r = self.call(id);
            self.rescue = None;
            if let Err(e @ (End::Over | End::Fail(_))) = r {
                return Err(e);
            }
        }
        Err(End::Fresh)
    }

    fn missing(&self, m: Missing, text: &str) -> Result<u32, End> {
        match m {
            Missing::Continue => Ok(0),
            Missing::Skip(n) => Ok(n),
            Missing::NextRound => Err(End::NextRound),
            Missing::LeaveLoop if self.loops > 0 => Err(End::Leave),
            Missing::LeaveLoop => {
                self.sh.note("keine schleife", || tr("Hier läuft keine Schleife, die man verlassen könnte, es geht einfach weiter").into());
                Ok(0)
            }
            Missing::Stop => Err(End::Fail(text.into())),
        }
    }

    // ---- Zähler

    fn count_up(&mut self, s: &'a CountStep) -> Result<u32, End> {
        let sh = self.sh;
        // Ohne Namen zählt jeder Schritt für sich.
        let name = s.name.trim();
        let key = if name.is_empty() { format!("#{}", address(s)) } else { name.to_lowercase() };
        let every = s.every.max(1);
        {
            let mut c = lock(&sh.counts);
            let n = c.entry(key).or_default();
            *n += 1;
            if *n < every {
                return Ok(0);
            }
            *n = 0;
        }
        sh.log(|| tf!("Zähler „{}“ ist bei {}", name, every));
        if let Some(id) = &s.run {
            self.call(id)?;
        }
        if s.then == Missing::Stop {
            sh.finish(Done::Finished);
            return Err(End::Over);
        }
        self.missing(s.then, "")
    }

    // ---- Wenn-dann

    fn branch(&mut self, b: &'a BranchStep) -> Result<u32, End> {
        for c in &b.cases {
            if let Sight::Image { file, .. } = &c.sight {
                self.load(file)?;
            }
        }
        let t0 = self.now();
        // Ohne Fälle kann nie etwas zutreffen, dann nicht erst warten.
        while !b.cases.is_empty() {
            self.wait_rest(address(b))?;
            let seen = self.seen();
            if let Some((n, hits)) = self.glance(b)? {
                if let Some(c) = self.decide(b, n, hits, seen)? {
                    self.unstick()?;
                    if let Some(id) = &c.run {
                        self.call(id)?;
                    }
                    return Ok(0);
                }
            }
            if self.timed_out(t0, b.timeout_ms) {
                break;
            }
            self.idle()?;
        }
        self.missing(b.missing, tr("Kein Wenn-dann-Fall ist eingetreten, Makro gestoppt."))
    }

    /// Prüft alle Fälle auf demselben Bildschirmfoto, der oberste zutreffende gewinnt.
    fn glance(&mut self, b: &BranchStep) -> Result<Option<(usize, Vec<Hit>)>, End> {
        // Kleinstes Rechteck, das alle Fälle abdeckt. Ohne Bereich zählt alles.
        let mut area = b.cases.first().and_then(|c| sight_area(&c.sight));
        for c in &b.cases {
            area = area.zip(sight_area(&c.sight)).map(|(a, b)| union(a, b));
        }
        let images = b.cases.iter().any(|c| matches!(c.sight, Sight::Image { .. }));
        let reads = b.cases.iter().any(|c| matches!(c.sight, Sight::Number { .. } | Sight::Text { .. }));
        let job = |r: &mut Self| {
            let began = Instant::now();
            let mut out = None;
            if let Some(f) = r.shoot(area)? {
                let view = r.view;
                // Fälle mit demselben Bereich teilen sich, was schon gelesen ist.
                let mut pages: Vec<(Option<Area>, Page)> = vec![];
                for (n, c) in b.cases.iter().enumerate() {
                    let hits = match &c.sight {
                        Sight::Color { x, y, rgb, tolerance } => {
                            r.tint(address(c), &f, (*x, *y), *rgb, *tolerance).then(Vec::new)
                        }
                        // Erst ein zweiter Blick mit demselben Ergebnis zählt, eine laufende Animation liest sich leicht falsch.
                        Sight::Number { area, above, value } => {
                            let key = address(c);
                            let first = f.crop(view.fit_area(*area)).is_some_and(|p| r.compares(key, &p, *area, *above, value));
                            (first && r.shoot(Some(*area))?.is_some_and(|p| r.compares(key, &p, *area, *above, value))).then(Vec::new)
                        }
                        Sight::Image { .. } | Sight::Text { .. } => {
                            let (what, area) = prey(&c.sight);
                            if !pages.iter().any(|p| p.0 == area) {
                                let part = match area {
                                    None => Some(Cow::Borrowed(&f)),
                                    Some(a) => f.crop(view.fit_area(a)).map(Cow::Owned),
                                };
                                pages.extend(part.map(|p| (area, Page::new(p))));
                            }
                            let found = match pages.iter_mut().find(|p| p.0 == area) {
                                Some((_, page)) => r.spot(page, what, false)?,
                                None => Some((vec![], None)),
                            };
                            found.and_then(|(mut hits, near)| {
                                if hits.is_empty() {
                                    r.gone(what.name(), area);
                                }
                                hits.truncate(1);
                                r.show(address(c), what, area, &hits, &near);
                                (!hits.is_empty()).then_some(hits)
                            })
                        }
                    };
                    if let Some(h) = hits {
                        out = Some((n, h));
                        break;
                    }
                }
            }
            let least = if images { r.interval() } else { COLOR_REST };
            r.set_rest(address(b), began, if reads { least.max(READ_REST) } else { least });
            Ok(out)
        };
        if images || reads { self.with(LOOK, job) } else { job(self) }
    }

    /// Steht hier eine Zahl, die mindestens so groß ist wie `value`, oder eine kleinere?
    fn compares(&self, key: usize, f: &Frame, area: Area, above: bool, value: &str) -> bool {
        let Some(limit) = ocr::parse(value) else {
            self.sh.note("keine zahl", || tf!("„{}“ ist keine Zahl, dieser Fall trifft nie zu", value));
            return false;
        };
        let n = self.sh.host.number(f);
        let ok = n.as_ref().is_some_and(|n| (n.value >= limit) == above);
        if n.is_none() {
            self.sh.note("nichts zu lesen", || tf!("Keine Zahl zu lesen bei {}, {}", f.x, f.y));
        }
        if self.sh.host.live() {
            let want = if above { tf!("nötig ab {}", value) } else { tf!("nötig unter {}", value) };
            let label = match n {
                Some(n) if ok => n.text,
                Some(n) => format!("{}, {want}", n.text),
                None => tr("Keine Zahl zu lesen").into(),
            };
            let (x, y) = self.view.abs(f.x, f.y);
            self.report(key, Some(area), vec![Mark { area: Area { x, y, w: f.w as i32, h: f.h as i32 }, label, ok }]);
        }
        ok
    }

    /// Klickt den Treffer des Falls an, falls gewünscht. None: inzwischen trifft nichts mehr zu.
    fn decide(&mut self, b: &'a BranchStep, n: usize, hits: Vec<Hit>, seen: Seen) -> Result<Option<&'a Case>, End> {
        let clicks = |n: usize, hits: &[Hit]| !hits.is_empty() && b.cases[n].found != Found::Nothing;
        if !clicks(n, &hits) {
            self.count_case(&b.cases[n], &hits);
            return Ok(Some(&b.cases[n]));
        }
        self.with(MOUSE, |r| {
            let (n, mut hits) = if r.stale(seen) {
                r.sleep(SETTLE_MS)?;
                match r.glance(b)? {
                    Some(x) => x,
                    None => return Ok(None),
                }
            } else {
                (n, hits)
            };
            let c = &b.cases[n];
            if clicks(n, &hits) {
                hits = r.still_there(prey(&c.sight).0, hits)?;
                if hits.is_empty() {
                    return Ok(None);
                }
                let Some(served) = r.serve(prey(&c.sight).0.name(), &hits, c.found, (0, 0))? else { return Ok(None) };
                hits = served;
                r.set_rest(address(b), Instant::now(), AFTER_CLICK);
            }
            r.count_case(c, &hits);
            Ok(Some(c))
        })
    }

    fn count_case(&mut self, c: &Case, hits: &[Hit]) {
        match &c.sight {
            Sight::Image { .. } | Sight::Text { .. } => self.count(prey(&c.sight).0, hits, c.found),
            Sight::Color { x, y, rgb, .. } => self.count_color(*x, *y, *rgb),
            Sight::Number { above, value, .. } => {
                self.sh.hit(1);
                self.sh.note(&format!("zahl {above} {value}"), || {
                    if *above { tf!("Zahl gelesen: mindestens {}", value) } else { tf!("Zahl gelesen: unter {}", value) }
                });
            }
        }
    }

    /// Lässt einen Ablauf einmal im selben Thread durchlaufen.
    fn call(&mut self, id: &str) -> Result<(), End> {
        let sh = self.sh;
        let Some(t) = sh.m.track(id) else {
            return Err(End::Fail(tr("Ein Schritt startet einen Ablauf, den es nicht mehr gibt.").into()));
        };
        if self.level >= MAX_CALLS {
            return Err(End::Fail(tr("Die Abläufe rufen sich im Kreis gegenseitig auf, Makro gestoppt.").into()));
        }
        self.level += 1;
        let r = loop {
            match self.round(t) {
                Err(End::Again) => self.sleep(1)?,
                r => break r,
            }
        };
        self.level -= 1;
        if r.is_ok() {
            *lock(&sh.tally).runs.entry(id.into()).or_default() += 1;
        }
        // "Nächste Runde" in einem aufgerufenen Ablauf startet den Aufrufer von vorn.
        r.map_err(|e| if matches!(e, End::NextRound) { End::Again } else { e })
    }
}

/// So lange darf es ohne Treffer gehen.
fn idle_limit(min: u32) -> Duration {
    if cfg!(test) { Duration::from_millis(min as u64 * 100) } else { Duration::from_secs(min as u64 * 60) }
}

/// Güte als "0,97"
fn grade(v: f32) -> String {
    lang::number(&format!("{v:.2}"))
}

/// Die Schritte liegen während der Wiedergabe fest im Speicher.
fn address<T>(t: &T) -> usize {
    t as *const T as usize
}

fn around(x: i32, y: i32) -> Area {
    Area { x: x.saturating_sub(1), y: y.saturating_sub(1), w: 3, h: 3 }
}

/// Gesuchtes und Bereich eines Falls mit Bild oder Text.
fn prey(s: &Sight) -> (What<'_>, Option<Area>) {
    match s {
        Sight::Image { file, accuracy, area } => (What::Image { file, accuracy: *accuracy, any_size: false }, *area),
        Sight::Text { text, area } => (What::Text(text), *area),
        Sight::Color { .. } | Sight::Number { .. } => (What::Text(""), None),
    }
}

fn sight_area(s: &Sight) -> Option<Area> {
    match s {
        Sight::Image { area, .. } | Sight::Text { area, .. } => *area,
        Sight::Color { x, y, .. } => Some(around(*x, *y)),
        Sight::Number { area, .. } => Some(*area),
    }
}

/// Teil von `a`, der in eine Fläche von 0, 0 bis w, h fällt.
fn overlap(a: Area, w: i32, h: i32) -> Option<Area> {
    let cut = |p: i32, len: i32, max: i32| {
        let (from, to) = ((p as i64).clamp(0, max as i64), (p as i64 + len as i64).clamp(0, max as i64));
        (from as i32, (to - from) as i32)
    };
    let ((x, w), (y, h)) = (cut(a.x, a.w, w), cut(a.y, a.h, h));
    (w > 0 && h > 0).then_some(Area { x, y, w, h })
}

fn union(a: Area, b: Area) -> Area {
    let join = |p: i32, l: i32, q: i32, m: i32| {
        let from = p.min(q);
        let to = (p as i64 + l as i64).max(q as i64 + m as i64);
        (from, (to - from as i64).clamp(0, i32::MAX as i64) as i32)
    };
    let ((x, w), (y, h)) = (join(a.x, a.w, b.x, b.w), join(a.y, a.h, b.y, b.h));
    Area { x, y, w, h }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
