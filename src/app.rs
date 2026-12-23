//! Zustand der App und alles, was sie tut, ohne das Fenster selbst.
//!
//! Was Windows tun soll, sammelt `App::cmds`, main.rs führt es nach dem Zeichnen aus.
//! Bearbeitet wird in doc.rs, gezeichnet in view.rs.

use crate::condense;
use crate::configs::Config;
use crate::describe;
use crate::doc::{free_name, Doc};
use crate::input;
use crate::lang::{percent, plural, tr};
use crate::log::Log;
use crate::model::*;
use crate::ocr;
use crate::player::{Done, Progress, Tally};
use crate::stats::{self, Day, Stats};
use crate::text;
use crate::update::Update;
use crate::vision::{self, Frame, Template};
use crate::window;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const WIN_W: f32 = 1000.0;
pub const WIN_H: f32 = 660.0;
pub const MIN_W: f32 = 860.0;
pub const MIN_H: f32 = 560.0;
/// Hier lässt sich das Hauptfenster ziehen.
pub const HEAD_H: f32 = 70.0;

const SAVE_AFTER: Duration = Duration::from_millis(400);
const TOAST_FOR: Duration = Duration::from_millis(3500);
pub const PILL_OPEN: Duration = Duration::from_millis(340);
pub const LOG_LINES: usize = 200;

/// Gestalt des einen Fensters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Main,
    Pill,
    /// Statusanzeige in der Ecke, Klicks gehen hindurch.
    Small,
}

impl Shape {
    pub fn size(self) -> (f32, f32) {
        match self {
            Shape::Main => (WIN_W, WIN_H),
            Shape::Pill => (380.0, 56.0),
            Shape::Small => (280.0, 56.0),
        }
    }
    pub fn radius(self) -> f32 {
        match self {
            Shape::Main => 26.0,
            Shape::Pill => 28.0,
            Shape::Small => 16.0,
        }
    }
}

/// Was auf dem Bildschirm ausgewählt werden soll. Zahlen sind Schritt und Fall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    NewClick,
    NewDrag,
    NewImage,
    NewColor,
    NewNumber,
    /// Position eines Klicks oder Scrollens.
    Point(usize),
    DragFrom(usize),
    DragTo(usize),
    Image(usize),
    Area(usize),
    Color(usize),
    /// Bild oder Farbe eines Falls, None ergänzt einen neuen.
    CaseImage(usize, Option<usize>),
    CaseColor(usize, Option<usize>),
    CaseNumber(usize, Option<usize>),
    CaseArea(usize, usize),
    /// Vorlage mit Bild, true legt zusätzlich eine Taste nebenbei an.
    Starter(bool),
    /// Bild nur für die Sammlung.
    NewPic,
    /// Gewähltes Bild der Sammlung ersetzen.
    Retake,
}

/// Was main.rs mit dem Fenster tun soll.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Close,
    Minimize,
    Pill(bool),
    Record,
    Play,
    Stop,
    Pick(Pick),
    Test(usize),
    Folder,
    Export(usize),
    /// Jedes Makro als eigene Datei in einen Ordner.
    ExportAll,
    /// Nach einer neuen Version suchen.
    Update,
    /// Neu starten, damit die neue Version gilt.
    Restart,
    ImportMacro,
    ImportPics,
    /// Dateien zu den Configs legen.
    AddConfigs,
    /// Config in den Papierkorb.
    TrashConfig(String),
    /// Datei im Explorer zeigen.
    Reveal(PathBuf),
    /// Bild in den Papierkorb.
    Trash(String),
    /// Probenachricht aufs Handy.
    PhoneTest,
    /// Mit Windows starten.
    Autostart(bool),
}

/// Wofür eine globale Taste steht.
#[derive(Clone, Debug, PartialEq)]
pub enum Hot {
    Record,
    Play,
    Macro(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Info,
    Good,
    Bad,
}

/// Knopf in einer Meldung.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Undo,
    Settings,
    Log,
    Track(String),
    /// Vorigen Inhalt einer Config zurückschreiben.
    Config(String, Vec<u8>),
    /// Datei im Explorer zeigen.
    Reveal(PathBuf),
    Restart,
}

pub struct Toast {
    pub tone: Tone,
    pub text: String,
    pub act: Option<(&'static str, Act)>,
    pub until: Instant,
}

pub struct Playing {
    pub id: String,
    pub repeat: Repeat,
    pub steps: usize,
    pub since: Instant,
    pub limit: Option<Duration>,
    pub progress: Progress,
}

pub enum Mode {
    Idle,
    /// Vorlauf vor dem ersten Schritt.
    Wait { id: String, until: Instant },
    Record { since: Instant, count: usize },
    Play(Playing),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Macro,
    Configs,
    Pics,
    Stats,
    Log,
    Settings,
}

pub struct Drag {
    pub row: usize,
    pub y0: f32,
    pub on: bool,
    pub to: usize,
    /// Nur diese Zeile war gewählt.
    pub alone: bool,
}

/// Was der Inspektor nach dem Einfügen eines Schritts gleich anbieten soll.
#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Capture,
    Type,
}

/// Worauf sich die Koordinaten des offenen Makros beziehen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub dx: i32,
    pub dy: i32,
    /// Alles, was durchsucht werden kann, in Bildschirmkoordinaten.
    pub whole: Area,
    pub bound: bool,
    /// So viel breiter und höher ist das Fenster jetzt als beim Einrichten.
    pub k: (f32, f32),
}

impl Place {
    /// Bildschirm zu Makro.
    pub fn back(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let f = |v: i32, k: f32| if k == 1.0 { v } else { (v as f32 / k).round() as i32 };
        (f(x - self.dx, self.k.0), f(y - self.dy, self.k.1))
    }

    /// Makro zu Bildschirm.
    fn there(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let f = |v: i32, k: f32| if k == 1.0 { v } else { (v as f32 * k).round() as i32 };
        (f(x, self.k.0) + self.dx, f(y, self.k.1) + self.dy)
    }

    fn point(&self, (x, y): (i32, i32)) -> Option<(i32, i32)> {
        let w = self.whole;
        let inside = (w.x..w.x + w.w).contains(&x) && (w.y..w.y + w.h).contains(&y);
        (inside || !self.bound).then(|| self.back((x, y)))
    }

    fn area(&self, a: Area) -> Option<Area> {
        let mut r = a;
        if self.bound {
            let w = self.whole;
            let (x, y) = (a.x.max(w.x), a.y.max(w.y));
            r = Area { x, y, w: (a.x + a.w).min(w.x + w.w) - x, h: (a.y + a.h).min(w.y + w.h) - y };
        }
        (r.w > 0 && r.h > 0).then(|| {
            let ((x, y), (x2, y2)) = (self.back((r.x, r.y)), self.back((r.x + r.w, r.y + r.h)));
            Area { x, y, w: (x2 - x).max(1), h: (y2 - y).max(1) }
        })
    }

    fn screen(&self, a: Option<Area>) -> Area {
        a.map_or(self.whole, |a| {
            let ((x, y), (x2, y2)) = (self.there((a.x, a.y)), self.there((a.x + a.w, a.y + a.h)));
            Area { x, y, w: x2 - x, h: y2 - y }
        })
    }
}

pub struct App {
    pub store: Store,
    pub settings: Settings,
    pub doc: Doc,
    pub log: Log,
    pub mode: Mode,
    pub shape: Shape,
    pub pill_since: Instant,
    /// Das Fenster hat den Fokus.
    pub active: bool,
    /// Bewegte Übergänge, folgt der Windows-Einstellung.
    pub motion: bool,
    pub cmds: Vec<Cmd>,
    /// Tasten, die Windows nicht hergegeben hat.
    pub hot_failed: BTreeSet<u16>,
    pub view: View,
    pub toast: Option<Toast>,
    /// Bedienelemente, an denen sich das Fenster nicht ziehen lässt.
    pub solid: Vec<crate::gfx::R>,
    pub drag: Option<Drag>,
    /// Umbenannter Ablauf und ob das Feld den Fokus schon bekommen hat.
    pub rename: Option<(usize, bool)>,
    pub after: Option<After>,
    /// Zeile, die in den sichtbaren Bereich soll.
    pub reveal: Option<usize>,
    pub menu_at: usize,
    /// Fenster, die das offene Zielmenü anbietet.
    pub targets: Vec<Target>,
    /// Gemessene Höhe des Inspektors, der Makro-Optionen, der Einstellungen und der Statistik.
    pub insp_h: f32,
    pub opts_h: f32,
    pub set_h: f32,
    pub stats_h: f32,
    pub conf_h: f32,
    /// Adresse fürs Handy, solange sie eingetippt wird, und die zuletzt abgelehnte.
    pub phone_draft: String,
    pub phone_bad: String,
    /// Die Optionen des Makros sind offen.
    pub options: bool,
    pub stats: Stats,
    /// Gewählter Zeitraum der Statistik.
    pub span: usize,
    pub stats_dirty: bool,
    /// Startet LazyLoop mit Windows?
    pub autostart: bool,
    /// Eine Probenachricht ist unterwegs.
    pub testing: bool,
    pub update: Update,
    pub sizes: HashMap<String, Option<(u32, u32)>>,
    /// Geänderte Bilddateien, die neu geladen werden müssen.
    pub stale: Vec<PathBuf>,
    pub pics: Vec<String>,
    pub pic: Option<String>,
    pub pic_name: String,
    pub configs: Vec<Config>,
    /// Gewählte Config und ihr Name, solange er bearbeitet wird.
    pub config: Option<String>,
    pub config_name: String,
    pub log_lines: Vec<String>,
    pub log_at: Option<Instant>,
    pub settings_dirty: bool,
    saved_version: u64,
    save_at: Option<Instant>,
    pub again: bool,
}

// Kleine Rechnungen und Texte

/// Gerundete Dauer, damit "etwa" auch danach aussieht.
fn rough(ms: u64) -> String {
    let step = if ms < 10_000 { 100 } else { 1000 };
    describe::secs((ms + step / 2) / step * step)
}

pub fn summary(t: &Track, speed: f32) -> String {
    match t.steps.len() {
        0 => tr("Noch keine Schritte").into(),
        n => {
            let ms = (t.duration() as f64 / speed.max(0.1) as f64) as u64;
            let steps = plural(n, "Schritt|Schritte");
            if ms < 50 { steps } else { tf!("{}, etwa {}", steps, rough(ms)) }
        }
    }
}

pub fn side_count(m: &Macro) -> usize {
    m.tracks.iter().skip(1).filter(|t| t.mode == TrackMode::Side && t.runs()).count()
}

/// Zweite Zeile der Pille beim Abspielen.
pub fn play_line(p: &Progress, r: &Repeat, steps: usize, left: Option<Duration>) -> String {
    let lap = p.lap.map(|(n, of)| match of {
        Some(of) => tf!("Durchgang {} von {}", n, of),
        None => tf!("Durchgang {}", n),
    });
    let mut s = match (r.mode, lap) {
        (RepeatMode::Count, Some(lap)) if r.count <= 1 => lap,
        (_, Some(lap)) => format!("{}, {lap}", tf!("Runde {}", p.round.max(1))),
        (RepeatMode::Count, _) if r.count <= 1 && steps > 0 => tf!("Schritt {} von {}", (p.step + 1).min(steps), steps),
        (RepeatMode::Count, _) => tf!("Runde {} von {}", p.round.max(1), r.count.max(1)),
        _ => tf!("Runde {}", p.round.max(1)),
    };
    if let Some(l) = left {
        s += &tf!(", noch {}", describe::clock(l.as_secs_f64().ceil() as u64));
    }
    if p.side > 0 && p.lap.is_none() {
        s += &tf!(", {} nebenbei", p.side);
    }
    s
}

/// Anteil 0 bis 1 für den Fortschrittsbalken, None bei Endlos.
pub fn play_share(p: &Progress, r: &Repeat, steps: usize, gone: Duration, limit: Option<Duration>) -> Option<f32> {
    if let Some(l) = limit {
        return Some((gone.as_secs_f32() / l.as_secs_f32().max(0.001)).min(1.0));
    }
    if r.mode != RepeatMode::Count {
        return None;
    }
    let part = p.step as f32 / steps.max(1) as f32;
    Some(((p.round.saturating_sub(1) as f32 + part) / r.count.max(1) as f32).min(1.0))
}

fn result_text(d: &Done, rounds: u32) -> (Tone, String) {
    match d {
        Done::Finished if rounds > 1 => (Tone::Good, tf!("Fertig nach {} Runden.", rounds)),
        Done::Finished => (Tone::Good, tr("Fertig.").into()),
        Done::TimeUp if rounds <= 1 => (Tone::Good, tr("Die Zeit ist um, das war 1 Runde.").into()),
        Done::TimeUp => (Tone::Good, tf!("Die Zeit ist um, das waren {} Runden.", rounds)),
        Done::Stopped => (Tone::Info, tr("Gestoppt.").into()),
        Done::Failed(s) => (Tone::Bad, s.clone()),
    }
}

/// Als globale Taste taugt nur, was beim Tippen und Spielen nicht fehlt.
fn good_hotkey(vk: u16) -> bool {
    matches!(vk, 0x70..=0x87 | 0x60..=0x6F | 0x21..=0x24 | 0x2C..=0x2E | 0x13 | 0x91 | 0xA6..=0xB7)
}

pub fn vk_name(vk: u16) -> String {
    input::key_name(input::key_from_vk(vk))
}

/// Breite und Höhe aus dem Kopf einer PNG-Datei.
fn png_size(path: &Path) -> Option<(u32, u32)> {
    let mut b = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    let num = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (b.starts_with(b"\x89PNG") && num(16) > 0 && num(20) > 0).then(|| (num(16), num(20)))
}

/// Stellt die Sprache ein. Tests bleiben beim Deutschen, denn sie gilt für das ganze Programm.
pub fn speak(s: &Settings) {
    if !cfg!(test) {
        crate::lang::set(s.lang);
    }
}

/// Ergebnis einer Zahl in kurzen Worten, z. B. "mindestens 10K".
pub fn limit_text(above: bool, value: &str) -> String {
    let value = if value.trim().is_empty() { "?" } else { value.trim() };
    if above { tf!("mindestens {}", value) } else { tf!("unter {}", value) }
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}


/// Bildname ohne Endung.
pub fn bare(file: &str) -> &str {
    file.strip_suffix(".png").unwrap_or(file)
}

/// Macht aus einer Eingabe einen gültigen Dateinamen ohne Endung.
pub fn clean_name(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c)).take(60).collect();
    let s = s.trim().trim_end_matches(['.', ' ']);
    let s = s.strip_suffix(".png").unwrap_or(s).trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Ordner so, wie man ihn im Explorer eintippen kann, ohne den Namen des Benutzerkontos.
pub fn short_path(p: &Path) -> String {
    let full = p.display().to_string();
    for v in ["APPDATA", "TEMP", "LOCALAPPDATA", "USERPROFILE"] {
        if let Some(rest) = std::env::var(v).ok().filter(|b| !b.is_empty()).and_then(|b| full.strip_prefix(&b)) {
            return format!("%{v}%{rest}");
        }
    }
    full
}

pub fn target_name(t: &Target) -> String {
    let s = if t.title.trim().is_empty() { &t.exe } else { &t.title };
    if s.chars().count() > 40 { s.chars().take(38).collect::<String>().trim_end().to_string() + " …" } else { s.clone() }
}

impl App {
    pub fn new(store: Store) -> App {
        let settings = store.settings();
        speak(&settings);
        crate::live::set(settings.live);
        let doc = Doc::new(store.load_all(), &settings.last);
        let log = Log::new(&store.root);
        log.set_on(settings.log);
        let stats = store.stats();
        App {
            store,
            settings,
            doc,
            log,
            mode: Mode::Idle,
            shape: Shape::Main,
            pill_since: Instant::now(),
            active: true,
            motion: true,
            cmds: vec![],
            hot_failed: BTreeSet::new(),
            view: View::Macro,
            toast: None,
            solid: vec![],
            drag: None,
            rename: None,
            after: None,
            reveal: None,
            menu_at: 0,
            targets: vec![],
            insp_h: 0.0,
            opts_h: 0.0,
            set_h: 0.0,
            stats_h: 0.0,
            conf_h: 0.0,
            phone_draft: String::new(),
            phone_bad: String::new(),
            options: false,
            stats,
            span: 0,
            stats_dirty: false,
            autostart: false,
            testing: false,
            update: Update::default(),
            sizes: HashMap::new(),
            stale: vec![],
            pics: vec![],
            pic: None,
            pic_name: String::new(),
            configs: vec![],
            config: None,
            config_name: String::new(),
            log_lines: vec![],
            log_at: None,
            settings_dirty: false,
            saved_version: 0,
            save_at: None,
            again: false,
        }
    }

    /// Schaltet die Rahmen beim Abspielen ein oder aus, auch mittendrin.
    pub fn set_live(&mut self, on: bool) {
        self.settings.live = on;
        self.settings_dirty = true;
        crate::live::set(on);
    }

    // Meldungen

    pub fn show(&mut self, tone: Tone, text: String, act: Option<(&'static str, Act)>) {
        // Längere Texte brauchen mehr Zeit zum Lesen.
        let extra = Duration::from_millis(text.chars().count().saturating_sub(40) as u64 * 45);
        self.toast = Some(Toast { tone, text, act, until: Instant::now() + TOAST_FOR + extra });
    }

    pub fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.show(tone, text.into(), None);
    }

    /// Neuer Stand bei der Suche nach Updates.
    pub fn updated(&mut self, u: Update) {
        if let Update::Ready(v) = &u {
            self.log.line(&tf!("LazyLoop {} ist geladen und gilt ab dem nächsten Start", v));
            // Sonst erinnert nur der Knopf in der Seitenleiste.
            if matches!(self.mode, Mode::Idle) {
                let text = tf!("LazyLoop {} ist da und gilt ab dem nächsten Start.", v);
                self.show(Tone::Good, text, Some((tr("Neu starten"), Act::Restart)));
            }
        }
        self.update = u;
    }

    pub fn open_view(&mut self, v: View) {
        self.view = v;
        self.rename = None;
        match v {
            View::Pics => self.refresh_pics(),
            View::Configs => self.refresh_configs(),
            View::Log => self.log_at = None,
            _ => {}
        }
    }

    // Speichern

    pub fn flush(&mut self) {
        self.save_at = None;
        self.saved_version = self.doc.version;
        let mut failed = None;
        for id in std::mem::take(&mut self.doc.dirty) {
            match self.doc.macros.iter().find(|m| m.id == id) {
                Some(m) => {
                    if let Err(e) = self.store.save(m) {
                        failed = Some(e);
                        self.doc.dirty.insert(id);
                    }
                }
                None => self.store.delete(&id),
            }
        }
        let last = self.doc.mac().id.clone();
        if self.settings_dirty || self.settings.last != last {
            self.settings.last = last;
            self.settings_dirty = false;
            if let Err(e) = self.store.save_settings(&self.settings) {
                failed = Some(e);
            }
        }
        if std::mem::take(&mut self.stats_dirty) {
            if let Err(e) = self.store.save_stats(&self.stats) {
                failed = Some(e);
            }
        }
        if let Some(e) = failed {
            self.log.line(&tf!("Speichern fehlgeschlagen: {}", e));
            self.say(Tone::Bad, tf!("Speichern hat nicht geklappt: {} Prüf, ob der Ablageordner beschreibbar ist.", e));
        }
    }

    /// Nach jedem Zeichnen: Gibt es Neues, beginnt die Wartezeit bis zum Speichern von vorn.
    pub fn watch_changes(&mut self) {
        if self.doc.version != self.saved_version || self.settings_dirty || self.stats_dirty || self.settings.last != self.doc.mac().id {
            if self.save_at.is_none() || self.doc.version != self.saved_version {
                self.save_at = Some(Instant::now() + SAVE_AFTER);
            }
            self.saved_version = self.doc.version;
        }
    }

    /// Fällige Arbeit: speichern, alte Meldungen wegräumen, Protokoll nachladen.
    pub fn tick(&mut self) {
        let now = Instant::now();
        if self.save_at.is_some_and(|t| now >= t) {
            self.flush();
        }
        // Solange niemand hinschaut, bleibt eine Meldung stehen, etwa das Ergebnis nach Stunden.
        let seen = self.active || self.shape != Shape::Main;
        if self.toast.as_ref().is_some_and(|t| now >= t.until) && seen {
            self.toast = None;
        }
        if self.view == View::Log && self.log_at.is_none_or(|t| now >= t) {
            self.log_lines = self.log.tail(LOG_LINES);
            self.log_at = Some(now + Duration::from_secs(1));
        }
    }

    /// Wann das nächste Mal etwas fällig ist, auch ohne Eingabe.
    pub fn wake_in(&self) -> Option<Duration> {
        let log = self.log_at.filter(|_| self.view == View::Log && self.shape == Shape::Main);
        let toast = self.toast.as_ref().filter(|_| self.active || self.shape != Shape::Main).map(|t| t.until);
        let at = [self.save_at, toast, log].into_iter().flatten().min()?;
        Some(at.saturating_duration_since(Instant::now()))
    }

    pub fn pill_opening(&self) -> bool {
        self.shape == Shape::Pill && self.motion && self.pill_since.elapsed() < PILL_OPEN
    }

    /// Fenster hat den Fokus bekommen oder verloren.
    pub fn activate(&mut self, on: bool) {
        if on && !self.active {
            // Eine liegen gebliebene Meldung jetzt noch in Ruhe lesen lassen.
            if let Some(t) = &mut self.toast {
                t.until = t.until.max(Instant::now() + TOAST_FOR);
            }
        }
        self.active = on;
    }


    /// Schreibt der Statistik gut, was ein Makro seit dem letzten Mal geschafft hat.
    pub fn count(&mut self, id: &str, t: Tally, secs: u64, starts: u64) {
        let d = Day { secs, starts, ..Day::from(t) };
        if d != Day::default() {
            self.stats.add(&stats::today(), id, &d);
            self.stats_dirty = true;
        }
    }

    /// Kurzer Zwischenstand fürs Handy: was heute zusammenkam, die häufigsten Bilder zuerst.
    pub fn report(&self, id: &str) -> String {
        let d = self.stats.day(id, &stats::today()).cloned().unwrap_or_default();
        let mut s = tf!("heute {} gelaufen, {} Treffer", describe::clock(d.secs), d.hits);
        let mut parts: Vec<(u64, String)> = d.pics.iter().map(|(f, n)| (*n, bare(f).to_string())).collect();
        if let Some(m) = self.doc.find(id) {
            parts.extend(d.runs.iter().filter_map(|(t, n)| Some((*n, m.track(t)?.name.clone()))));
        }
        parts.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (n, name) in parts.iter().take(6) {
            s += &format!("\n{n}× {name}");
        }
        s
    }

    /// Lässt sich das Fenster an dieser Stelle ziehen?
    pub fn drag_at(&self, x: f32, y: f32) -> bool {
        (self.shape != Shape::Main || y < HEAD_H) && !self.solid.iter().any(|r| r.contains(x, y))
    }

    // Globale Tasten

    /// Alle gewünschten Tasten, jede höchstens einmal. Beim Aufnehmen nur die beiden festen,
    /// die anderen werden dann normal mitgeschnitten.
    pub fn hotkeys(&self) -> Vec<(u16, Hot)> {
        let mut out = vec![(self.settings.record_vk, Hot::Record), (self.settings.play_vk, Hot::Play)];
        if !matches!(self.mode, Mode::Record { .. }) {
            for m in &self.doc.macros {
                if let Some(vk) = m.hotkey.filter(|vk| out.iter().all(|o| o.0 != *vk)) {
                    out.push((vk, Hot::Macro(m.id.clone())));
                }
            }
        }
        out
    }

    /// Meldet Tasten, die ein anderes Programm festhält.
    pub fn hotkeys_failed(&mut self, failed: BTreeSet<u16>) {
        if let Some(vk) = failed.difference(&self.hot_failed).next() {
            let text = tf!("{} gehört schon einem anderen Programm. Wähl eine andere Taste.", vk_name(*vk));
            let fixed = [self.settings.record_vk, self.settings.play_vk].contains(vk);
            self.show(Tone::Bad, text, fixed.then_some((tr("Einstellungen"), Act::Settings)));
        }
        self.hot_failed = failed;
    }

    /// Wem eine globale Taste gehört, in Worten.
    fn key_owner(&self, vk: u16, but: &Hot) -> Option<String> {
        let all = self.hotkeys();
        let (_, h) = all.iter().find(|(v, h)| *v == vk && h != but)?;
        Some(match h {
            Hot::Record => tr("die Aufnahme").into(),
            Hot::Play => tr("Abspielen und Stopp").into(),
            Hot::Macro(id) => tf!("„{}“", self.doc.find(id).map_or("", |m| m.name.as_str())),
        })
    }

    /// Prüft eine neue globale Taste und sagt, woran es hängt.
    pub fn accept_hotkey(&mut self, vk: u16, own: &Hot) -> bool {
        if !good_hotkey(vk) {
            let text = tr("Nimm eine Taste, die du sonst nicht brauchst, zum Beispiel F6. Buchstaben würden dir beim Tippen fehlen.");
            self.say(Tone::Bad, text);
            return false;
        }
        if let Some(who) = self.key_owner(vk, own) {
            self.say(Tone::Bad, tf!("{} ist schon für {} vergeben. Nimm eine andere Taste.", vk_name(vk), who));
            return false;
        }
        true
    }

    // Fensterbindung

    /// Bezugspunkt für Koordinaten. Err sagt, warum das gebundene Fenster gerade nicht taugt.
    pub fn place(&self) -> Result<Place, String> {
        let m = self.doc.mac();
        match &m.target {
            None => Ok(Place { dx: 0, dy: 0, whole: input::virtual_screen(), bound: false, k: (1.0, 1.0) }),
            Some(t) => place_of(t).map(|p| Place { k: m.fit.map_or((1.0, 1.0), |f| f.factor(p.whole.w, p.whole.h)), ..p }),
        }
    }

    /// Was bei einer anderen Fenstergröße passiert. `fresh` nimmt die jetzige Größe als neuen Maßstab.
    pub fn set_fit(&mut self, mode: FitMode, fresh: bool) {
        let (w, h) = match (self.doc.mac().fit.filter(|_| !fresh), self.place()) {
            (Some(f), _) => (f.w, f.h),
            (None, Ok(p)) if p.bound => (p.whole.w, p.whole.h),
            (None, Ok(_)) => return,
            (None, Err(e)) => return self.say(Tone::Bad, e),
        };
        self.doc.change(0, |m| m.fit = Some(Fit { w, h, mode }));
    }

    /// Bindet das Makro an ein Fenster oder löst es und rechnet vorhandene Positionen um.
    pub fn set_target(&mut self, new: Option<Target>) {
        let old = self.doc.mac().target.clone();
        if old == new {
            return;
        }
        let at = |t: &Option<Target>| t.as_ref().map_or(Ok((0, 0)), |t| place_of(t).map(|p| (p.dx, p.dy)));
        let shift = match (self.place(), at(&new)) {
            (Ok(a), Ok(b)) => Some((a.k, a.dx - b.0, a.dy - b.1)),
            _ => None,
        };
        let any = self.doc.mac().tracks.iter().any(|t| !t.steps.is_empty());
        let size = new.as_ref().and_then(|t| place_of(t).ok()).map(|p| (p.whole.w, p.whole.h));
        self.doc.change(0, |m| {
            if let Some((k, dx, dy)) = shift {
                for t in &mut m.tracks {
                    condense::rescale(&mut t.steps, k.0, k.1);
                    condense::rebase(&mut t.steps, dx, dy);
                }
            }
            m.target = new.clone();
            m.fit = size.map(|(w, h)| Fit { w, h, mode: m.fit.map_or(FitMode::Off, |f| f.mode) });
        });
        let text = match &new {
            Some(t) => tf!("Gilt jetzt nur für „{}“. Andere Fenster bleiben unberührt.", target_name(t)),
            None => tr("Gilt jetzt für den ganzen Bildschirm.").into(),
        };
        if shift.is_none() && any {
            let who = old.or(new).map_or(String::new(), |t| target_name(&t));
            self.say(Tone::Bad, tf!("{} „{}“ ist nicht offen, deshalb sind die Positionen unverändert. Prüf sie bitte.", text, who));
        } else {
            self.say(Tone::Good, text);
        }
    }

    // Aufnehmen und Abspielen

    /// Rohes Ergebnis der Aufnahme in Bildschirmkoordinaten. `at` ist der Bezug beim Start.
    pub fn recorded(&mut self, mut steps: Vec<Step>, at: Place) {
        if steps.is_empty() {
            let key = vk_name(self.settings.record_vk);
            self.say(Tone::Info, tf!("Es kam keine Eingabe an. Drück {0}, klick oder tipp etwas und drück dann wieder {0}.", key));
            return;
        }
        if at.bound {
            condense::rebase(&mut steps, -at.dx, -at.dy);
            condense::rescale(&mut steps, 1.0 / at.k.0, 1.0 / at.k.1);
        }
        // Eine Aufnahme beginnt ohne Pause. Hinter vorhandenen Schritten braucht sie etwas Luft.
        if !self.doc.steps().is_empty() && steps[0].delay_ms == 0 {
            steps[0].delay_ms = 300;
        }
        let n = steps.len();
        let first = self.doc.insert(steps);
        self.reveal = Some(first);
        self.view = View::Macro;
        self.say(Tone::Good, tf!("{} aufgenommen.", plural(n, "Schritt|Schritte")));
    }

    /// Passt etwas nicht, sagt eine Meldung warum und es kommt None zurück.
    pub fn playable(&mut self, id: Option<&str>) -> Option<Macro> {
        let m = match id {
            Some(id) => self.doc.find(id)?,
            None => self.doc.mac(),
        };
        if m.runs() {
            return Some(m.clone());
        }
        let text = if m.tracks.iter().all(|t| t.steps.is_empty()) {
            let key = vk_name(self.settings.record_vk);
            tf!("„{}“ hat noch keine Schritte. Nimm mit {} etwas auf oder füg einen Schritt hinzu.", m.name, key)
        } else {
            tf!("In „{}“ gibt es nichts abzuspielen. Schalte mindestens einen Schritt im Hauptablauf ein.", m.name)
        };
        self.say(Tone::Info, text);
        None
    }

    /// Meldet das Ergebnis und liefert den Text dazu.
    pub fn finished(&mut self, d: &Done, rounds: u32) -> String {
        let (tone, text) = result_text(d, rounds);
        let act = matches!(d, Done::Failed(_)).then_some((tr("Protokoll"), Act::Log));
        self.show(tone, text.clone(), act);
        text
    }

    // Neue Schritte

    fn fresh(&self, action: Action) -> Step {
        let quick = matches!(action, Action::Click { .. } | Action::Key { .. } | Action::Text { .. } | Action::Scroll { .. });
        let delay = match (self.doc.steps().is_empty(), self.doc.in_side()) {
            // In der Dauerschleife soll nichts ungebremst feuern.
            (_, true) if quick => 1000,
            (true, _) => 0,
            _ => 300,
        };
        Step::new(action, delay)
    }

    pub fn add(&mut self, action: Action) {
        let s = self.fresh(action);
        let at = self.doc.insert(vec![s]);
        self.reveal = Some(at);
        self.view = View::Macro;
    }

    fn timeout(&self) -> Option<u64> {
        Some(self.settings.default_timeout_s as u64 * 1000)
    }

    /// Was ohne Treffer passiert: Nebenbei fängt von vorn an, sonst Stopp.
    fn missing(&self) -> Missing {
        if self.doc.in_side() { Missing::NextRound } else { Missing::Stop }
    }

    fn image_step(&self, file: String, timeout_ms: Option<u64>, missing: Missing) -> Action {
        Action::Image(ImageStep {
            file,
            accuracy: self.settings.default_accuracy,
            area: None,
            wait_for: WaitFor::Appear,
            found: Found::Click,
            offset: (0, 0),
            all: false,
            any_size: false,
            timeout_ms,
            missing,
        })
    }

    pub fn add_branch(&mut self) {
        let (timeout_ms, missing) = (self.timeout(), self.missing());
        self.add(Action::Branch(BranchStep { cases: vec![], timeout_ms, missing }));
    }

    pub fn add_find(&mut self) {
        let (timeout_ms, missing) = (self.timeout(), self.missing());
        self.add(Action::Find(FindStep {
            text: String::new(),
            area: None,
            wait_for: WaitFor::Appear,
            found: Found::Click,
            all: false,
            timeout_ms,
            missing,
        }));
        self.after = Some(After::Type);
    }

    /// Legt eine Schleife um die gewählten Schritte. `new` macht bei nur einem gewählten eine leere dahinter.
    pub fn add_loop(&mut self, new: bool) {
        let empty = self.doc.sel.is_empty() || (new && self.doc.sel.len() == 1);
        self.reveal = Some(self.doc.wrap(Some(5), empty));
        self.view = View::Macro;
        if empty {
            self.say(Tone::Info, tr("Neue Schritte landen jetzt in der Schleife. Du kannst auch vorhandene hineinziehen."));
        }
    }

    pub fn add_count(&mut self) {
        let taken = |n: &str| {
            let steps = self.doc.mac().tracks.iter().flat_map(|t| &t.steps);
            steps.filter_map(|s| if let Action::Count(c) = &s.action { Some(&c.name) } else { None }).any(|x| x == n)
        };
        let name = free_name(tr("Zähler"), taken);
        self.add(Action::Count(CountStep { name, every: 10, run: None, then: Missing::Continue }));
    }

    pub fn add_notify(&mut self) {
        self.add(Action::Notify { text: String::new(), shot: false });
        self.after = Some(After::Type);
    }

    pub fn add_key(&mut self) {
        self.add(Action::Key { key: input::key_from_vk(0x0D), mods: Mods::default(), press: Press::Tap, hold_ms: 50 });
        self.after = Some(After::Capture);
    }

    /// Vorlage: eine Taste jede Sekunde drücken.
    pub fn starter_key(&mut self) {
        let step = key_step('E');
        self.doc.change(0, |m| {
            m.tracks[0].steps.push(step);
            m.repeat.mode = RepeatMode::Endless;
        });
        self.doc.select_only(self.doc.steps().len() - 1);
        self.after = Some(After::Capture);
        self.say(Tone::Good, tr("Drück jetzt die Taste, die wiederholt werden soll."));
    }

    fn starter_image(&mut self, file: String, both: bool) {
        let step = Step::new(self.image_step(file, None, Missing::Stop), 0);
        self.doc.change(0, |m| {
            m.tracks[0].steps.push(step);
            m.repeat.mode = RepeatMode::Endless;
            if both {
                let mut t = crate::doc::new_track(m, TrackMode::Side);
                t.steps.push(key_step('E'));
                m.tracks.push(t);
            }
        });
        if both {
            self.doc.open_track(self.doc.mac().tracks.len() - 1);
            self.after = Some(After::Capture);
            self.say(Tone::Good, tr("Das Bild ist drin. Drück jetzt die Taste, die nebenbei wiederholt werden soll."));
        } else {
            let key = vk_name(self.settings.play_vk);
            self.say(Tone::Good, tf!("Fertig. Mit {0} geht es los, noch einmal {0} stoppt.", key));
        }
        self.doc.select_only(self.doc.steps().len() - 1);
    }

    /// Ändert einen Schritt des gewählten Ablaufs.
    fn edit(&mut self, i: usize, f: impl FnOnce(&mut Action)) {
        let t = self.doc.track;
        self.doc.change(0, |m| {
            if let Some(s) = m.tracks[t].steps.get_mut(i) {
                f(&mut s.action);
            }
        });
    }

    // Ergebnisse der Auswahl auf dem Bildschirm, immer in Bildschirmkoordinaten

    fn local_point(&mut self, p: (i32, i32)) -> Option<(i32, i32)> {
        match self.place().map(|x| x.point(p)) {
            Ok(Some(p)) => Some(p),
            Ok(None) => {
                self.say_outside();
                None
            }
            Err(e) => {
                self.say(Tone::Bad, e);
                None
            }
        }
    }

    fn say_outside(&mut self) {
        let name = self.doc.mac().target.as_ref().map_or(String::new(), target_name);
        self.say(Tone::Bad, tf!("Das liegt außerhalb von „{}“. Wähl eine Stelle in diesem Fenster.", name));
    }

    pub fn picked_point(&mut self, p: Pick, at: (i32, i32)) {
        let Some((px, py)) = self.local_point(at) else { return };
        match p {
            Pick::NewClick => self.add(Action::Click {
                button: Button::Left,
                press: Press::Tap,
                double: false,
                x: px,
                y: py,
                at_cursor: false,
            }),
            Pick::Point(i) => self.edit(i, |a| match a {
                Action::Click { x, y, at_cursor, .. } => (*x, *y, *at_cursor) = (px, py, false),
                Action::Scroll { at, .. } => *at = Some((px, py)),
                _ => {}
            }),
            Pick::DragFrom(i) => self.edit(i, |a| {
                if let Action::Drag { x1, y1, .. } = a {
                    (*x1, *y1) = (px, py);
                }
            }),
            Pick::DragTo(i) => self.edit(i, |a| {
                if let Action::Drag { x2, y2, .. } = a {
                    (*x2, *y2) = (px, py);
                }
            }),
            _ => {}
        }
    }

    pub fn picked_drag(&mut self, a: (i32, i32), b: (i32, i32)) {
        if let (Some(a), Some(b)) = (self.local_point(a), self.local_point(b)) {
            self.add(Action::Drag { button: Button::Left, x1: a.0, y1: a.1, x2: b.0, y2: b.1, ms: 400 });
        }
    }

    pub fn picked_rect(&mut self, p: Pick, a: Area, f: &Frame) {
        if let Pick::Area(_) | Pick::CaseArea(..) | Pick::NewNumber | Pick::CaseNumber(..) = p {
            let a = match self.place().map(|x| x.area(a)) {
                Ok(Some(a)) => a,
                Ok(None) => return self.say_outside(),
                Err(e) => return self.say(Tone::Bad, e),
            };
            match p {
                Pick::Area(i) => self.edit(i, |x| {
                    if let Action::Image(ImageStep { area, .. }) | Action::Find(FindStep { area, .. }) = x {
                        *area = Some(a);
                    }
                }),
                Pick::CaseArea(i, c) => self.edit(i, |x| {
                    if let Action::Branch(b) = x {
                        if let Some(Case { sight: Sight::Image { area, .. } | Sight::Text { area, .. }, .. }) = b.cases.get_mut(c) {
                            *area = Some(a);
                        }
                    }
                }),
                Pick::NewNumber => {
                    let (timeout_ms, missing) = (self.timeout(), self.missing());
                    self.add(Action::Branch(BranchStep { cases: vec![number_case(a)], timeout_ms, missing }));
                    self.after = Some(After::Type);
                }
                Pick::CaseNumber(i, c) => self.edit(i, |x| {
                    let Action::Branch(b) = x else { return };
                    match c.and_then(|c| b.cases.get_mut(c)) {
                        Some(Case { sight: Sight::Number { area, .. }, .. }) => *area = a,
                        Some(_) => {}
                        None => b.cases.push(number_case(a)),
                    }
                }),
                _ => {}
            }
            return;
        }
        if p == Pick::Retake {
            return self.retake(f);
        }
        let Some(new) = self.save_image(f) else { return };
        match p {
            Pick::NewImage => {
                let a = self.image_step(new, self.timeout(), self.missing());
                self.add(a);
            }
            Pick::Starter(both) => self.starter_image(new, both),
            Pick::NewPic => self.select_pic(Some(new)),
            Pick::Image(i) => self.edit(i, |x| {
                if let Action::Image(s) = x {
                    s.file = new;
                    s.offset = (0, 0);
                }
            }),
            Pick::CaseImage(i, c) => {
                let accuracy = self.settings.default_accuracy;
                self.edit(i, |x| {
                    let Action::Branch(b) = x else { return };
                    match c.and_then(|c| b.cases.get_mut(c)) {
                        Some(Case { sight: Sight::Image { file, .. }, .. }) => *file = new,
                        Some(_) => {}
                        None => b.cases.push(Case {
                            sight: Sight::Image { file: new, accuracy, area: None },
                            found: Found::Nothing,
                            run: None,
                        }),
                    }
                });
            }
            _ => {}
        }
    }

    pub fn picked_color(&mut self, p: Pick, at: (i32, i32), c: [u8; 3]) {
        let Some((px, py)) = self.local_point(at) else { return };
        match p {
            Pick::NewColor => {
                let (timeout_ms, missing) = (self.timeout(), self.missing());
                self.add(Action::Color(ColorStep {
                    x: px,
                    y: py,
                    rgb: c,
                    tolerance: 16,
                    wait_for: WaitFor::Appear,
                    timeout_ms,
                    missing,
                }));
            }
            Pick::Color(i) => self.edit(i, |a| {
                if let Action::Color(s) = a {
                    (s.x, s.y, s.rgb) = (px, py, c);
                }
            }),
            Pick::CaseColor(i, n) => self.edit(i, |a| {
                let Action::Branch(b) = a else { return };
                match n.and_then(|n| b.cases.get_mut(n)) {
                    Some(Case { sight: Sight::Color { x, y, rgb, .. }, .. }) => (*x, *y, *rgb) = (px, py, c),
                    Some(_) => {}
                    None => b.cases.push(Case {
                        sight: Sight::Color { x: px, y: py, rgb: c, tolerance: 16 },
                        found: Found::Nothing,
                        run: None,
                    }),
                }
            }),
            _ => {}
        }
    }

    /// "Jetzt testen": schaut einmal hin. Liefert Meldung und Stellen zum Anzeigen.
    pub fn test(&self, i: usize) -> (Tone, String, Vec<(Area, String)>) {
        let black = tr("Das Spiel liefert ein schwarzes Bild. Stell es auf randloses Fenster statt Vollbild.");
        let no_shot = tr("Der Bildschirm ließ sich gerade nicht lesen. Versuch es noch einmal.");
        let none = |t: &str| (Tone::Bad, t.to_string(), vec![]);
        let place = match self.place() {
            Ok(p) => p,
            Err(e) => return none(&e),
        };
        let pixel = |x: i32, y: i32| {
            let (x, y) = place.there((x, y));
            vision::capture(Area { x: x - 1, y: y - 1, w: 3, h: 3 }).and_then(|f| f.mean3(x, y))
        };
        let Some(s) = self.doc.steps().get(i) else { return none(no_shot) };
        match &s.action {
            Action::Image(s) => {
                let Some(f) = vision::capture(place.screen(s.area)) else { return none(no_shot) };
                if f.is_black() {
                    return none(black);
                }
                match self.seen(&f, &place, &s.file, s.accuracy, s.all) {
                    Ok((ok, text, marks)) => (if ok { Tone::Good } else { Tone::Bad }, text, marks),
                    Err(e) => none(&e),
                }
            }
            Action::Find(s) => {
                let Some(f) = vision::capture(place.screen(s.area)) else { return none(no_shot) };
                if f.is_black() {
                    return none(black);
                }
                if !text::usable(&s.text) {
                    return none(tr("Trag zuerst den Text ein, der gesucht werden soll."));
                }
                let until = Instant::now() + ocr::PATIENCE;
                match text_result(text::Page::new(Cow::Owned(f)).find(&s.text, s.all, &mut 0, &|| Instant::now() < until), s.all) {
                    Ok((text, marks)) => (Tone::Good, text, marks),
                    Err(e) => none(&e),
                }
            }
            Action::Color(s) => match pixel(s.x, s.y) {
                None => none(no_shot),
                Some(c) if vision::color_near(c, s.rgb, s.tolerance) => (Tone::Good, tr("Die Farbe ist gerade da.").into(), vec![]),
                Some(c) => none(&tf!("Die Farbe ist gerade nicht da. Dort ist jetzt {}.", hex(c))),
            },
            Action::Branch(b) => {
                let screen = vision::capture(place.whole);
                if screen.as_ref().is_some_and(|f| f.is_black()) {
                    return none(black);
                }
                let mut read = vec![];
                // Das Fenster steht so lange still, deshalb liest jeder Bereich nur einmal und alle zusammen nicht endlos.
                let until = Instant::now() + ocr::PATIENCE;
                let mut pages: Vec<(Option<Area>, text::Page)> = vec![];
                for (n, c) in b.cases.iter().enumerate() {
                    let hit = match &c.sight {
                        Sight::Number { area, above, value } => {
                            let Some(limit) = ocr::parse(value) else {
                                return none(&tf!("Fall {}: Trag eine Zahl ein, zum Beispiel 500 oder 10K.", n + 1));
                            };
                            let a = place.screen(Some(*area));
                            match vision::capture(a).and_then(|f| ocr::read(&f)) {
                                Some(r) if (r.value >= limit) == *above => Some(vec![(a, r.text)]),
                                Some(r) => {
                                    read.push(r.text);
                                    None
                                }
                                None => {
                                    read.push(tr("keine Zahl").into());
                                    None
                                }
                            }
                        }
                        Sight::Image { file, accuracy, area } => {
                            let f = match area {
                                Some(a) => vision::capture(place.screen(Some(*a))),
                                None => screen.clone(),
                            };
                            let Some(f) = f else { return none(no_shot) };
                            match self.seen(&f, &place, file, *accuracy, false) {
                                Ok((ok, _, marks)) => ok.then_some(marks),
                                Err(e) => return none(&tf!("Fall {}: {}", n + 1, e)),
                            }
                        }
                        Sight::Color { x, y, rgb, tolerance } => {
                            pixel(*x, *y).filter(|p| vision::color_near(*p, *rgb, *tolerance)).map(|_| vec![])
                        }
                        Sight::Text { text, area } => {
                            let known = pages.iter().position(|p| p.0 == *area);
                            let at = match known {
                                Some(at) => at,
                                None => {
                                    let f = match area {
                                        Some(a) => vision::capture(place.screen(Some(*a))),
                                        None => screen.clone(),
                                    };
                                    let Some(f) = f else { return none(no_shot) };
                                    pages.push((*area, text::Page::new(Cow::Owned(f))));
                                    pages.len() - 1
                                }
                            };
                            let s = pages[at].1.find(text, false, &mut 0, &|| Instant::now() < until);
                            // Leere Texte treffen nie zu, das ist kein Fehler der Erkennung.
                            if s.unsure && text::usable(text) {
                                return none(&text_result(s, false).unwrap_err());
                            }
                            text_result(s, false).ok().map(|x| x.1)
                        }
                    };
                    if let Some(marks) = hit {
                        return (Tone::Good, tf!("Gerade trifft Fall {} zu.", n + 1), marks);
                    }
                }
                if read.is_empty() {
                    return none(tr("Gerade trifft kein Fall zu."));
                }
                none(&tf!("Gerade trifft kein Fall zu. Gelesen: {}", read.join(", ")))
            }
            _ => none(no_shot),
        }
    }

    #[allow(clippy::type_complexity)]
    fn seen(&self, f: &Frame, at: &Place, file: &str, accuracy: f32, all: bool) -> Result<(bool, String, Vec<(Area, String)>), String> {
        let mut t = Template::load(&self.store.image(file)).map_err(|_| tr("Das Bild zu diesem Schritt fehlt. Nimm es neu auf."))?;
        // Hat das Fenster eine andere Größe, zählt die Größe, in der das Bild am besten passt.
        let sizes = self.doc.mac().fit.filter(|_| at.bound).map_or(vec![], |x| x.sizes(t.made, at.whole.w, at.whole.h));
        let mut top = vision::best(f, &t).map_or(0.0, |h| h.score);
        for other in sizes.iter().filter_map(|k| t.scaled(*k)).collect::<Vec<_>>() {
            let score = vision::best(f, &other).map_or(0.0, |h| h.score);
            if score > top {
                (top, t) = (score, other);
            }
        }
        let accuracy = if sizes.is_empty() { accuracy } else { accuracy - crate::player::FIT_SLACK };
        let mark = |h: &vision::Hit| (Area { x: h.x, y: h.y, w: h.w, h: h.h }, percent(h.score));
        if all {
            let hits = vision::find_all(f, &t, accuracy);
            if hits.len() > 1 {
                return Ok((true, tf!("{} Treffer gefunden.", hits.len()), hits.iter().take(12).map(mark).collect()));
            }
        }
        Ok(match vision::best(f, &t) {
            Some(h) if h.score >= accuracy => (true, tf!("Gefunden, {} Übereinstimmung.", percent(h.score)), vec![mark(&h)]),
            Some(h) if h.score > 0.3 => {
                let (best, need) = (percent(h.score), percent(accuracy));
                (false, tf!("Nicht gefunden. Die beste Stelle passt zu {}, nötig sind {}.", best, need), vec![])
            }
            _ => (false, tr("Nicht gefunden. Ist das Bild gerade auf dem Bildschirm zu sehen?").into(), vec![]),
        })
    }

    // Bilder

    pub fn image_size(&mut self, file: &str) -> Option<(u32, u32)> {
        if let Some(s) = self.sizes.get(file) {
            return *s;
        }
        let s = png_size(&self.store.image(file));
        self.sizes.insert(file.into(), s);
        s
    }

    fn free_image(&self, base: &str) -> String {
        free_name(base, |n| self.store.image(&format!("{n}.png")).exists()) + ".png"
    }

    fn save_image(&mut self, f: &Frame) -> Option<String> {
        if f.w < 6 || f.h < 6 {
            self.say(Tone::Bad, tr("Der Ausschnitt ist zu klein. Zieh einen etwas größeren Rahmen."));
            return None;
        }
        // Immer eine neue Datei, damit Rückgängig das alte Bild noch findet.
        let n = (1..).find(|n| !self.store.image(&tf!("Bild {}.png", n)).exists()).unwrap_or(1);
        let file = tf!("Bild {}.png", n);
        match self.write_pic(f, &file) {
            Ok(()) => {
                self.sizes.remove(&file);
                self.stale.push(self.store.image(&file));
                self.refresh_pics();
                Some(file)
            }
            Err(e) => {
                self.say(Tone::Bad, tf!("Das Bild ließ sich nicht speichern: {}", e));
                None
            }
        }
    }

    /// Speichert ein aufgenommenes Bild samt der Größe, die das Fenster gerade hat.
    fn write_pic(&self, f: &Frame, file: &str) -> std::io::Result<()> {
        let made = self.place().ok().filter(|p| p.bound).map(|p| (p.whole.w, p.whole.h));
        std::fs::write(self.store.image(file), f.png(made)?)
    }

    pub fn refresh_pics(&mut self) {
        let mut v: Vec<String> = std::fs::read_dir(self.store.images())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".png"))
            .collect();
        // "Bild 2" vor "Bild 10"
        v.sort_by_cached_key(|n| {
            let b = bare(n).to_lowercase();
            let digits = b.len() - b.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let (head, tail) = b.split_at(b.len() - digits);
            (head.to_string(), tail.parse::<u64>().unwrap_or(0))
        });
        self.pics = v;
        if self.pic.as_ref().is_some_and(|p| !self.pics.contains(p)) {
            self.select_pic(None);
        }
    }

    pub fn select_pic(&mut self, file: Option<String>) {
        self.pic_name = file.as_deref().map_or(String::new(), |f| bare(f).to_string());
        self.pic = file;
    }

    /// Benennt das gewählte Bild um und zieht alle Verweise mit.
    pub fn rename_pic(&mut self) {
        let Some(old) = self.pic.clone() else { return };
        let Some(name) = clean_name(&self.pic_name) else {
            self.pic_name = bare(&old).to_string();
            return;
        };
        let new = format!("{name}.png");
        if new == old {
            self.pic_name = name;
            return;
        }
        let taken = self.store.image(&new).exists() && !new.eq_ignore_ascii_case(&old);
        let moved = if taken { Ok(false) } else { std::fs::rename(self.store.image(&old), self.store.image(&new)).map(|_| true) };
        match moved {
            Ok(true) => {
                self.stale.push(self.store.image(&old));
                self.stale.push(self.store.image(&new));
                self.sizes.clear();
                self.doc.rename_image(&old, &new);
                self.stats.renamed(&old, &new);
                self.stats_dirty = true;
                self.pic = Some(new);
                self.pic_name = name;
                self.refresh_pics();
                // Verweise sofort sichern, die Datei heißt schon anders.
                self.flush();
            }
            Ok(false) => {
                self.say(Tone::Bad, tf!("„{}“ gibt es schon. Nimm einen anderen Namen.", name));
                self.pic_name = bare(&old).to_string();
            }
            Err(e) => {
                self.say(Tone::Bad, tf!("Umbenennen hat nicht geklappt: {}", e));
                self.pic_name = bare(&old).to_string();
            }
        }
    }

    fn retake(&mut self, f: &Frame) {
        let Some(file) = self.pic.clone() else { return };
        let path = self.store.image(&file);
        match self.write_pic(f, &file) {
            Ok(()) => {
                self.sizes.remove(&file);
                self.stale.push(path);
                self.say(Tone::Good, tr("Neu aufgenommen. Das gilt überall, wo dieses Bild benutzt wird."));
            }
            Err(e) => self.say(Tone::Bad, tf!("Das Bild ließ sich nicht speichern: {}", e)),
        }
    }

    pub fn delete_pic(&mut self) {
        let Some(file) = self.pic.clone() else { return };
        let users = self.doc.users(&file);
        if users.is_empty() {
            self.cmds.push(Cmd::Trash(file));
        } else {
            let who = users.iter().map(|u| tf!("„{}“", u)).collect::<Vec<_>>().join(", ");
            self.say(Tone::Info, tf!("Das Bild wird noch benutzt in {}. Entfern es dort zuerst.", who));
        }
    }

    pub fn trashed(&mut self, file: &str, ok: bool) {
        self.sizes.remove(file);
        self.stale.push(self.store.image(file));
        self.refresh_pics();
        if ok {
            self.say(Tone::Info, tf!("„{}“ liegt jetzt im Papierkorb.", bare(file)));
        } else {
            self.say(Tone::Bad, tr("Das Bild ließ sich nicht löschen. Vielleicht ist es noch in einem anderen Programm offen."));
        }
    }

    pub fn import_pics(&mut self, paths: &[PathBuf]) {
        let (mut last, mut good, mut bad) = (None, 0, 0);
        for p in paths {
            let name = p.file_stem().and_then(|s| s.to_str()).and_then(clean_name).unwrap_or_else(|| tr("Bild").into());
            let file = self.free_image(&name);
            // Einmal lesen und neu schreiben: So landet nur in der Sammlung, was auch gesucht werden kann.
            let copy = |(f, made): (Frame, _)| std::fs::write(self.store.image(&file), f.png(made)?);
            match Frame::read_png(p).and_then(copy) {
                Ok(()) => {
                    self.stale.push(self.store.image(&file));
                    last = Some(file);
                    good += 1;
                }
                Err(_) => bad += 1,
            }
        }
        self.refresh_pics();
        if last.is_some() {
            self.view = View::Pics;
            self.select_pic(last);
        }
        match (good, bad) {
            (0, 0) => {}
            (_, 0) => self.say(Tone::Good, tf!("{} importiert.", plural(good, "Bild|Bilder"))),
            (0, _) => self.say(Tone::Bad, tr("Das hat nicht geklappt. LazyLoop kann nur PNG-Dateien lesen.")),
            _ => self.say(Tone::Info, tf!("{} importiert, {} nicht lesbar.", plural(good, "Bild|Bilder"), bad)),
        }
    }

    // Dateien

    /// Liest eine .lazyloop-Datei ein und öffnet das Makro. Liefert Id, Namen und einen Hinweis zur Taste.
    pub fn bring(&mut self, path: &Path) -> std::io::Result<(String, String, String)> {
        // Erst sichern: Der Import schreibt direkt in die Ablage.
        self.flush();
        let mut m = self.store.import(path)?;
        let id = m.id.clone();
        let mut note = String::new();
        if let Some(vk) = m.hotkey {
            if self.key_owner(vk, &Hot::Macro(id.clone())).is_some() {
                m.hotkey = None;
                note = tf!(" {} war schon vergeben, es hat deshalb keine eigene Taste.", vk_name(vk));
            }
        }
        let name = m.name.clone();
        self.doc.import(m);
        self.refresh_pics();
        self.sizes.clear();
        self.view = View::Macro;
        Ok((id, name, note))
    }

    /// Wie `bring`, mit Meldung. Liefert die Id.
    pub fn import_macro(&mut self, path: &Path) -> Option<String> {
        match self.bring(path) {
            Ok((id, name, note)) => {
                self.log.line(&tf!("Importiert: {}", name));
                self.say(Tone::Good, tf!("„{}“ ist importiert.{}", name, note));
                Some(id)
            }
            Err(e) => {
                self.log.line(&tf!("Import fehlgeschlagen: {}", e));
                self.say(Tone::Bad, tf!("Diese Datei ließ sich nicht öffnen: {}", e));
                None
            }
        }
    }

    /// Eine oder mehrere Dateien, zum Beispiel aus „Alle Makros exportieren“.
    pub fn import_macros(&mut self, paths: &[PathBuf]) {
        let good = paths.iter().filter(|p| self.import_macro(p).is_some()).count();
        // Bei einer Datei oder wenn gar nichts ging, steht die passende Meldung schon da.
        if paths.len() > 1 && good > 0 {
            let (n, bad) = (plural(good, "Makro|Makros"), paths.len() - good);
            if bad == 0 {
                self.say(Tone::Good, tf!("{} importiert.", n));
            } else {
                self.say(Tone::Info, tf!("{} importiert, {} nicht lesbar.", n, bad));
            }
        }
    }

    pub fn export_macro(&mut self, i: usize, to: &Path) {
        let Some(m) = self.doc.macros.get(i) else { return };
        match self.store.export(m, to) {
            Ok(()) => {
                let mut text = tf!("Gespeichert als „{}“.", to.file_name().map_or("".into(), |n| n.to_string_lossy()));
                if let Some(n) = m.next.as_ref().and_then(|id| self.doc.find(id)) {
                    text += &tf!(" „{}“ startet danach, exportier es am besten mit.", n.name);
                }
                self.show(Tone::Good, text, Some((tr("Im Ordner zeigen"), Act::Reveal(to.into()))));
            }
            Err(e) => self.say(Tone::Bad, tf!("Exportieren hat nicht geklappt: {}", e)),
        }
    }

    /// Schreibt jedes Makro, das Schritte hat, als eigene Datei. Was schon im Ordner liegt, bleibt, wie es ist.
    pub fn export_all(&mut self, dir: &Path) {
        let (mut last, mut good, mut bad) = (None, 0, vec![]);
        for m in self.doc.macros.iter().filter(|m| m.tracks.iter().any(|t| !t.steps.is_empty())) {
            let name = clean_name(&m.name).unwrap_or_else(|| tr("Makro").into());
            let to = dir.join(free_name(&name, |n| dir.join(format!("{n}.lazyloop")).exists()) + ".lazyloop");
            match self.store.export(m, &to) {
                Ok(()) => {
                    last = Some(to);
                    good += 1;
                }
                Err(e) => bad.push(format!("„{name}“: {e}")),
            }
        }
        let act = last.map(|p| (tr("Im Ordner zeigen"), Act::Reveal(p)));
        let done = tf!("{} exportiert.", plural(good, "Makro|Makros"));
        match (good, bad.len()) {
            (0, 0) => self.say(Tone::Info, tr("Deine Makros sind noch leer, da gibt es nichts zu exportieren.")),
            (_, 0) => self.show(Tone::Good, done, act),
            _ => self.show(Tone::Bad, done + &tf!(" Nicht geklappt: {}", bad.join(" ")), act),
        }
    }

    /// Vorschlag für den Dateinamen beim Export.
    pub fn export_name(&self, i: usize) -> String {
        let name = self.doc.macros.get(i).and_then(|m| clean_name(&m.name)).unwrap_or_else(|| tr("Makro").into());
        format!("{name}.lazyloop")
    }

    /// Auf das Fenster gezogene Dateien.
    pub fn dropped(&mut self, paths: Vec<PathBuf>) {
        let is = |p: &PathBuf, ext: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        let (macros, rest): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| is(p, "lazyloop"));
        let (pics, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|p| is(p, "png"));
        if macros.is_empty() && pics.is_empty() && !rest.is_empty() {
            self.say(Tone::Info, tr("Hierher passen Makros (.lazyloop) und Bilder (.png)."));
        }
        if self.view == View::Configs {
            self.add_configs(&macros);
        } else {
            self.import_macros(&macros);
        }
        if !pics.is_empty() {
            self.import_pics(&pics);
        }
    }
}

/// Ergebnis einer Probe. Ok: Meldung und Fundstellen, Err: was stattdessen zu lesen ist.
#[allow(clippy::type_complexity)]
fn text_result(s: text::Seen, all: bool) -> Result<(String, Vec<(Area, String)>), String> {
    let mark = |h: &vision::Hit| (Area { x: h.x, y: h.y, w: h.w, h: h.h }, percent(h.score));
    match (s.hits.len(), s.near) {
        (0, _) if s.blind => Err(tr(text::NO_READER).into()),
        (0, _) if s.unsure => Err(tr(text::SILENT).into()),
        (0, _) if s.lines.is_empty() => Err(tr("Nicht gefunden. Hier ist gerade gar kein Text zu lesen.").into()),
        (0, Some((_, there))) => Err(tf!("Nicht gefunden. Am ähnlichsten ist „{}“.", there)),
        (0, None) => {
            let some: Vec<String> = s.lines.iter().take(5).map(|l| tf!("„{}“", l)).collect();
            Err(tf!("Nicht gefunden. Zu lesen ist hier: {}", some.join(", ")))
        }
        (1, _) => Ok((tr("Gefunden.").into(), vec![mark(&s.hits[0])])),
        (n, _) if all => Ok((tf!("An {} Stellen gefunden.", n), s.hits.iter().take(12).map(mark).collect())),
        (n, _) => Ok((tf!("An {} Stellen gefunden, genommen wird diese.", n), vec![mark(&s.hits[0])])),
    }
}


fn place_of(t: &Target) -> Result<Place, String> {
    match window::find(t) {
        Some(w) if !w.minimized => Ok(Place { dx: w.area.x, dy: w.area.y, whole: w.area, bound: true, k: (1.0, 1.0) }),
        Some(_) => Err(tf!("„{}“ ist minimiert. Hol das Fenster zuerst nach vorn.", target_name(t))),
        None => Err(tf!("„{}“ ist gerade nicht offen. Starte das Programm und versuch es noch einmal.", target_name(t))),
    }
}

fn number_case(area: Area) -> Case {
    Case { sight: Sight::Number { area, above: true, value: String::new() }, found: Found::Nothing, run: None }
}

fn key_step(c: char) -> Step {
    let key = input::key_from_vk(c.to_ascii_uppercase() as u16);
    Step::new(Action::Key { key, mods: Mods::default(), press: Press::Tap, hold_ms: 50 }, 1000)
}

// Auftrag von der Befehlszeile

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub import: Vec<PathBuf>,
    pub start: Option<String>,
    /// Kein Fenster zeigen, nur das Symbol neben der Uhr. So startet LazyLoop mit Windows.
    pub quiet: bool,
    /// Das Fenster zeigen, auch wenn LazyLoop sonst ohne startet.
    pub show: bool,
}

impl Order {
    /// `--import <Datei>` und `--start <Name oder Id>`, dazu Dateien ohne Schalter ("Öffnen mit").
    pub fn parse(args: impl IntoIterator<Item = String>) -> Order {
        let mut o = Order::default();
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--import" => o.import.extend(it.next().map(PathBuf::from)),
                "--start" => o.start = it.next(),
                "--tray" => o.quiet = true,
                "--show" => o.show = true,
                _ if a.to_lowercase().ends_with(".lazyloop") => o.import.push(a.into()),
                _ => {}
            }
        }
        // Eine zweite Instanz kann in einem anderen Ordner gestartet sein.
        for p in &mut o.import {
            if let Ok(full) = std::path::absolute(&*p) {
                *p = full;
            }
        }
        o
    }

    pub fn encode(&self) -> String {
        let files = self.import.iter().map(|p| format!("import\t{}", p.display()));
        let start = self.start.iter().map(|s| format!("start\t{s}"));
        files.chain(start).chain(self.quiet.then(|| "quiet\t".into())).collect::<Vec<_>>().join("\n")
    }

    pub fn decode(s: &str) -> Order {
        let mut o = Order::default();
        for (k, v) in s.lines().filter_map(|l| l.split_once('\t')) {
            match k {
                "import" => o.import.push(v.into()),
                "start" => o.start = Some(v.into()),
                "quiet" => o.quiet = true,
                _ => {}
            }
        }
        o
    }
}

// Beispiel und Bilder für Tests und die Projektseite

/// Wörter des Beispiels in der Reihenfolge von `Lang`.
#[cfg(test)]
const WORDS: [[&str; 6]; 14] = [
    ["Weiter-Knopf", "Next button", "Bouton Suivant", "Botón Siguiente", "Кнопка Далее", "下一步按钮"],
    ["Fertig-Zeichen", "Done badge", "Badge Terminé", "Señal de listo", "Значок Готово", "完成标志"],
    ["Schließen", "Close", "Fermer", "Cerrar", "Закрыть", "关闭"],
    ["Weiter", "Next", "Suivant", "Siguiente", "Далее", "下一步"],
    ["Fertig", "Done", "Terminé", "Listo", "Готово", "完成"],
    ["Bericht bestätigen", "Confirm report", "Valider le rapport", "Confirmar informe", "Проверить отчёт", "确认报告"],
    ["Abschließen", "Finish up", "Terminer", "Finalizar", "Завершить", "收尾"],
    ["Neu laden", "Reload", "Recharger", "Recargar", "Обновить", "重新加载"],
    ["Alles in Ordnung", "All good", "Tout va bien", "Todo en orden", "Всё в порядке", "一切正常"],
    ["Taste wiederholen", "Repeat a key", "Répéter une touche", "Repetir una tecla", "Повторять клавишу", "重复按键"],
    [
        "Wöchentliche Liste ausfüllen und abschicken",
        "Fill in and send the weekly list",
        "Remplir et envoyer la liste de la semaine",
        "Rellenar y enviar la lista semanal",
        "Заполнить и отправить список за неделю",
        "填写并提交每周清单",
    ],
    ["Beispielprogramm", "Example app", "Application exemple", "Programa de ejemplo", "Пример программы", "示例程序"],
    ["Bericht ist fertig", "The report is done", "Le rapport est prêt", "El informe está listo", "Отчёт готов", "报告已完成"],
    ["beispiel", "example", "exemple", "ejemplo", "primer", "example"],
];

#[cfg(test)]
fn word(de: &'static str) -> &'static str {
    WORDS.iter().find(|r| r[0] == de).unwrap()[crate::lang::now() as usize]
}

#[cfg(test)]
impl App {
    /// Beispielmakro für Bilder und Tests. Schreibt nur in den Ordner für temporäre Dateien.
    pub fn demo() -> App {
        App::demo_in(&std::env::temp_dir().join("lazyloop-demo"))
    }

    pub fn demo_in(dir: &Path) -> App {
        let store = Store::at(dir);
        let pic = |name: &str, w: usize, h: usize, a: [u8; 3], b: [u8; 3]| {
            let mut px = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let f = y as f32 / h as f32;
                    let edge = x < 2 || y < 2 || x + 2 >= w || y + 2 >= h;
                    let glyph = (h / 3..h - h / 3).contains(&y) && (w / 5..w - w / 5).contains(&x) && (x / 5) % 3 != 2;
                    let c = |i: usize| match (edge, glyph) {
                        (true, _) => 60,
                        (_, true) => 250,
                        _ => (a[i] as f32 * (1.0 - f) + b[i] as f32 * f) as u8,
                    };
                    px.extend([c(2), c(1), c(0), 255]);
                }
            }
            let _ = Frame { x: 0, y: 0, w, h, px }.save_png(&store.image(name));
        };
        let [next, ready, close] = ["Weiter-Knopf", "Fertig-Zeichen", "Schließen"].map(|n| format!("{}.png", word(n)));
        pic(&next, 168, 52, [92, 184, 92], [52, 130, 60]);
        pic(&ready, 96, 60, [240, 190, 70], [190, 120, 30]);
        pic(&close, 60, 60, [230, 90, 80], [170, 40, 40]);

        let tap = |c: char, hold_ms: u64| Action::Key {
            key: input::key_from_vk(c.to_ascii_uppercase() as u16),
            mods: Mods::default(),
            press: Press::Tap,
            hold_ms,
        };
        let click = |x: i32, y: i32| Action::Click { button: Button::Left, press: Press::Tap, double: false, x, y, at_cursor: false };
        let image = |file: &str, found, all| {
            Action::Image(ImageStep {
                file: file.into(),
                accuracy: 0.9,
                area: None,
                wait_for: WaitFor::Appear,
                found,
                offset: (56, 0),
                all,
                any_size: false,
                timeout_ms: Some(10_000),
                missing: Missing::Stop,
            })
        };

        let mut m = Macro::new(word("Bericht bestätigen"));
        m.hotkey = Some(0x75);
        m.repeat = Repeat { mode: RepeatMode::Duration, duration_s: 5400, ..Repeat::default() };
        let done = Track { steps: vec![Step::new(tap('F', 60), 200), Step::new(click(1240, 880), 500)], ..Track::new(word("Abschließen"), TrackMode::OnCall) };
        let retry = Track {
            steps: vec![Step::new(tap('R', 60), 0), Step::new(Action::Wait { ms: 1500, random_ms: 400 }, 0)],
            ..Track::new(word("Neu laden"), TrackMode::OnCall)
        };
        let side = Track { steps: vec![Step::new(tap('E', 40), 1000)], ..Track::new(&format!("{} 1", tr("Nebenbei")), TrackMode::Side) };
        let branch = Action::Branch(BranchStep {
            cases: vec![
                Case {
                    sight: Sight::Color { x: 212, y: 1034, rgb: [196, 38, 44], tolerance: 20 },
                    found: Found::Nothing,
                    run: Some(retry.id.clone()),
                },
                Case {
                    sight: Sight::Image { file: ready.clone(), accuracy: 0.9, area: None },
                    found: Found::Click,
                    run: Some(done.id.clone()),
                },
            ],
            timeout_ms: Some(30_000),
            missing: Missing::NextRound,
        });
        let turn = Action::Look { moves: (0..40).map(|i| (i * 16, 14, if i < 20 { -2 } else { 1 })).collect() };
        let color = Action::Color(ColorStep {
            x: 960,
            y: 120,
            rgb: [255, 204, 0],
            tolerance: 16,
            wait_for: WaitFor::Appear,
            timeout_ms: None,
            missing: Missing::Stop,
        });
        let mut off = Step::new(Action::Text { text: word("Alles in Ordnung").into(), per_char_ms: 40 }, 300);
        off.enabled = false;
        m.tracks[0].steps = vec![
            Step::new(tap('W', 1200), 0),
            Step::new(turn, 300),
            Step::new(Action::Click { button: Button::Right, press: Press::Tap, double: false, x: 0, y: 0, at_cursor: true }, 150),
            Step::new(branch, 800),
            Step::new(image(&next, Found::Click, true), 300),
            Step::new(color, 0),
            Step::new(Action::Drag { button: Button::Left, x1: 640, y1: 520, x2: 910, y2: 540, ms: 450 }, 400),
            Step::new(Action::Scroll { notches: -3, horizontal: false, at: None }, 250),
            off,
            Step::new(Action::Wait { ms: 2000, random_ms: 1000 }, 0),
        ];
        m.tracks.extend([side, done, retry]);

        let mut keys = Macro::new(word("Taste wiederholen"));
        keys.hotkey = Some(0x76);
        keys.tracks[0].steps = vec![Step::new(tap('F', 50), 1000)];
        let mut form = Macro::new(word("Wöchentliche Liste ausfüllen und abschicken"));
        form.tracks[0].steps = (0..12).map(|i| Step::new(click(400 + i * 30, 300), 600)).collect();
        form.target = Some(Target { exe: format!("{}.exe", word("beispiel")), title: word("Beispielprogramm").into() });
        let blank = Macro::new(tr("Neues Makro"));

        let mut app = App::new(store);
        app.settings = Settings::default();
        let (id, run) = (m.id.clone(), m.tracks[2].id.clone());
        app.doc = Doc::new(vec![m, keys, form, blank], "");
        app.stats = Stats::default();
        for (n, hits) in [212, 260, 184, 0, 301, 342, 288, 190, 0, 377, 402, 365, 431, 318].into_iter().rev().enumerate() {
            let pics = [(next.clone(), hits * 3 / 4), (ready.clone(), hits - hits * 3 / 4)];
            let runs = [(run.clone(), hits - hits * 3 / 4)];
            let d = Day { starts: 1, secs: hits * 17, rounds: hits / 4, hits, stuck: hits / 200, pics: pics.into(), runs: runs.into() };
            if hits > 0 {
                app.stats.add(&stats::back(&stats::today(), n as u32), &id, &d);
            }
        }
        app
    }

    /// Beispielbilder mit echter Beschriftung.
    fn demo_pics() -> windows::core::Result<Vec<(String, Frame)>> {
        use crate::gfx::{Al, C, R};
        let mut out = vec![];
        for (name, label, w, h, top, bottom) in [
            ("Weiter-Knopf", word("Weiter"), 168, 52, 0x5CC46A, 0x2F8F45),
            ("Fertig-Zeichen", word("Fertig"), 104, 60, 0xF6BE4A, 0xC97F1C),
            ("Schließen", "×", 60, 60, 0xF0685C, 0xB52C2C),
        ] {
            let mut g = crate::gfx::Gfx::offscreen(w, h, 1.0)?;
            let (r, top, bottom) = (R::new(0.0, 0.0, w as f32, h as f32), C::hex(top), C::hex(bottom));
            g.begin();
            for y in 0..h {
                g.fill(R::new(0.0, y as f32, r.w, 1.0), 0.0, top.mix(bottom, y as f32 / h as f32));
            }
            g.text(label, r, if label == "×" { 40.0 } else { 21.0 }, 600, C::WHITE, Al::C);
            g.end()?;
            out.push((format!("{}.png", word(name)), Frame { x: 0, y: 0, w: w as usize, h: h as usize, px: g.pixels()? }));
        }
        Ok(out)
    }

    /// Ein erfundenes Programm, über dem die Live-Ansicht liegt.
    fn live_picture(ui: &mut crate::ui::Ui, w: f32, h: f32) {
        use crate::gfx::{Al, C, R};
        use crate::player::{Mark, Sighting};
        ui.backdrop(R::new(0.0, 0.0, w, h), 16.0);
        let (text, text2, field, panel) = (ui.t.text, ui.t.text2, ui.t.field, ui.t.panel);
        let g = &mut ui.g;
        g.text(word("Beispielprogramm"), R::new(0.0, 14.0, w, 20.0), 13.0, 600, text2, Al::C);
        let card = R::new(40.0, 60.0, w - 80.0, h - 100.0);
        g.fill(card, 16.0, panel);
        g.text(word("Bericht bestätigen"), R::new(80.0, 92.0, 500.0, 34.0), 25.0, 600, text, Al::L);
        for (i, k) in [0.92, 0.8, 0.86, 0.55].into_iter().enumerate() {
            g.fill(R::new(80.0, 152.0 + i as f32 * 26.0, (w - 160.0) * k, 11.0), 5.5, field);
        }
        let done = word("Bericht ist fertig");
        let wide = g.measure(done, 19.0, 600).ceil();
        g.text(done, R::new(80.0, 316.0, wide + 2.0, 26.0), 19.0, 600, text, Al::L);
        let mut knob = |x: f32, label: &str, c: u32| {
            let r = R::new(x, 414.0, 168.0, 52.0);
            g.fill(r, 10.0, C::hex(c));
            g.text(label, r, 20.0, 600, C::WHITE, Al::C);
        };
        knob(w - 248.0, word("Weiter"), 0x2F8F45);
        knob(80.0, word("Neu laden"), 0x8A6A3C);
        let mark = |x: f32, y: f32, w: f32, h: f32, label: String, ok| {
            Mark { area: Area { x: x as i32, y: y as i32, w: w as i32, h: h as i32 }, label, ok }
        };
        let seen = [
            Sighting { area: None, marks: vec![mark(78.0, 316.0, wide + 4.0, 26.0, format!("{} {}", tf!("„{}“", done), percent(1.0)), true)] },
            Sighting {
                area: Some(Area { x: 60, y: 374, w: w as i32 - 120, h: 110 }),
                marks: vec![mark(w - 248.0, 414.0, 168.0, 52.0, format!("{} {}", word("Weiter-Knopf"), percent(0.98)), true)],
            },
            Sighting { area: None, marks: vec![mark(80.0, 414.0, 168.0, 52.0, tf!("{} {}, nötig {}", word("Fertig-Zeichen"), percent(0.64), percent(0.9)), false)] },
        ];
        crate::live::draw(g, &seen, Area { x: 0, y: 0, w: w as i32, h: h as i32 });
    }

    /// Rendert die wichtigsten Ansichten ohne Fenster, jeweils dunkel und hell. `only` nennt die gewünschten,
    /// leer heißt alle. Mit Rand liegen sie samt Schatten auf einem Hintergrund, so wie auf der Projektseite.
    pub fn shots(dir: &Path, only: &str, look: (Skin, Accent), margin: f32) -> windows::core::Result<Vec<PathBuf>> {
        type Scene = (&'static str, fn(&mut App));
        fn ago(s: u64) -> Instant {
            Instant::now().checked_sub(Duration::from_secs(s)).unwrap_or_else(Instant::now)
        }
        fn play(shape: Shape, paused: Option<&str>) -> impl Fn(&mut App) + '_ {
            move |a| {
                a.shape = shape;
                let mut progress = Progress { round: 42, step: 4, label: tr("Bild anklicken").into(), side: 1, hits: 318, ..Progress::default() };
                progress.paused = paused.map(|p| p.into());
                let repeat = Repeat { mode: RepeatMode::Duration, duration_s: 5400, ..Repeat::default() };
                let limit = Some(Duration::from_secs(5400));
                a.mode = Mode::Play(Playing { id: String::new(), repeat, steps: 10, since: ago(1512), limit, progress });
            }
        }
        let scenes: Vec<Scene> = vec![
            ("haupt", |a| a.say(Tone::Good, tf!("{} aufgenommen.", plural(10, "Schritt|Schritte")))),
            ("schmal", |a| a.doc.select_only(4)),
            ("bild", |a| a.doc.select_only(4)),
            ("wenn-dann", |a| a.doc.select_only(3)),
            ("wenn-dann-kaputt", |a| {
                a.doc.delete_track(2);
                a.doc.select_only(3);
            }),
            ("farbe", |a| a.doc.select_only(5)),
            ("taste", |a| a.doc.select_only(0)),
            ("mehrere", |a| {
                a.doc.select_only(1);
                a.doc.click(4, true, false);
            }),
            ("nebenbei", |a| a.doc.open_track(1)),
            ("auf-abruf", |a| a.doc.open_track(3)),
            ("nebenbei-leer", |a| a.doc.add_track(TrackMode::Side)),
            ("fenster", |a| a.doc.open(2)),
            ("leer", |a| a.doc.open(3)),
            ("bilder", |a| {
                a.open_view(View::Pics);
                a.select_pic(Some(format!("{}.png", word("Weiter-Knopf"))));
            }),
            ("configs", |a| {
                for i in [2, 1, 0] {
                    a.save_config(i);
                    std::thread::sleep(Duration::from_millis(20));
                }
                a.toast = None;
            }),
            ("configs-leer", |a| a.open_view(View::Configs)),
            ("protokoll", |a| {
                a.log = Log::new(&a.store.root);
                a.log.line(&tf!("Start: {} ({}{})", word("Bericht bestätigen"), tr("endlos"), tr(", 1 Nebenablauf")));
                for i in 0..24 {
                    let (name, n) = if i % 4 == 3 { ("Fertig-Zeichen", 97) } else { ("Weiter-Knopf", 98) };
                    a.log.line(&tf!("Treffer: {}, Güte {}, bei {}, {}{}", format!("{}.png", word(name)), percent(n as f32 / 100.0), 960 + i, 540, ""));
                }
                a.open_view(View::Log);
            }),
            ("update", |a| {
                a.doc.select_only(4);
                a.updated(Update::Ready("1.4.0".into()));
            }),
            ("einstellungen", |a| {
                a.settings.phone.url = "https://ntfy.sh/beispiel".into();
                a.view = View::Settings;
            }),
            ("optionen", |a| {
                a.doc.open(2);
                a.options = true;
                a.doc.change(0, |m| {
                    (m.guard.on, m.guard.idle_min, m.plan.on, m.plan.days) = (true, 15, true, 0b1_1111);
                    m.fit = Some(Fit { w: 1280, h: 720, mode: FitMode::Scale });
                });
            }),
            ("statistik", |a| {
                a.span = 1;
                a.view = View::Stats;
            }),
            ("statistik-leer", |a| {
                a.doc.open(3);
                a.view = View::Stats;
            }),
            ("zahl", |a| {
                a.doc.select_only(3);
                a.doc.change(0, |m| {
                    let Action::Branch(b) = &mut m.tracks[0].steps[3].action else { return };
                    b.cases.remove(0);
                    let mut c = number_case(Area { x: 1480, y: 32, w: 160, h: 40 });
                    if let Sight::Number { value, .. } = &mut c.sight {
                        *value = "10K".into();
                    }
                    b.cases.insert(0, c);
                });
            }),
            ("text", |a| {
                a.doc.select_only(4);
                a.add_find();
                a.edit(5, |x| if let Action::Find(s) = x { s.text = word("Weiter").into() });
                a.after = None;
            }),
            ("text-fall", |a| {
                a.doc.select_only(3);
                a.doc.change(0, |m| {
                    let Action::Branch(b) = &mut m.tracks[0].steps[3].action else { return };
                    b.cases[0].sight = Sight::Text { text: word("Fertig").into(), area: Some(Area { x: 1480, y: 32, w: 160, h: 40 }) };
                    b.cases[1].sight = Sight::Text { text: String::new(), area: None };
                });
            }),
            ("schleife", |a| {
                a.doc.change(0, |m| {
                    let done = m.tracks[2].id.clone();
                    let steps = &mut m.tracks[0].steps;
                    let next = steps[4].action.clone();
                    let find = FindStep {
                        text: word("Weiter").into(), area: None, wait_for: WaitFor::Appear, found: Found::Click, all: false,
                        timeout_ms: Some(10_000), missing: Missing::LeaveLoop,
                    };
                    let count = CountStep { name: tr("Zähler").into(), every: 10, run: Some(done), then: Missing::Continue };
                    let wait = |ms| Action::Wait { ms, random_ms: 0 };
                    let all = [
                        Action::Loop { times: None },
                        Action::Find(find),
                        Action::Loop { times: Some(3) },
                        next,
                        wait(500),
                        Action::LoopEnd,
                        Action::Count(count),
                        Action::LoopEnd,
                    ];
                    steps.splice(1.., all.map(|x| Step::new(x, 0)));
                });
                a.doc.select_only(7);
            }),
            ("schleife-form", |a| {
                a.doc.select_only(1);
                a.doc.click(2, true, false);
                a.add_loop(false);
            }),
            ("schleife-endlos", |a| {
                a.doc.select_only(1);
                a.doc.wrap(None, false);
            }),
            ("schleife-ende", |a| {
                a.doc.select_only(1);
                a.doc.wrap(None, false);
                a.doc.select_only(3);
            }),
            // Zeichnet `live_picture` statt des Fensters.
            ("live", |_| {}),
            ("nachricht", |a| {
                a.doc.select_only(9);
                a.add(Action::Notify { text: word("Bericht ist fertig").into(), shot: true });
            }),
            ("pille-aufnahme", |a| {
                a.shape = Shape::Pill;
                a.mode = Mode::Record { since: ago(12), count: 14 };
            }),
            ("pille-abspielen", |a| play(Shape::Pill, None)(a)),
            ("pille-vorlauf", |a| {
                a.shape = Shape::Pill;
                a.mode = Mode::Wait { id: a.doc.mac().id.clone(), until: Instant::now() + Duration::from_secs(4) };
            }),
            ("abspielen-offen", |a| {
                play(Shape::Main, None)(a);
                a.view = View::Macro;
            }),
            ("pille-pausiert", |a| play(Shape::Pill, Some(tr("Du bist dran")))(a)),
            ("pille-ruhe", |a| a.shape = Shape::Pill),
            ("klein", |a| play(Shape::Small, None)(a)),
        ];
        std::fs::create_dir_all(dir).map_err(|_| windows::core::Error::from_win32())?;
        let mut out = vec![];
        let scale = 1.5;
        // Eigener Ordner je Sprache, damit mehrere Läufe sich nicht stören.
        let data = std::env::temp_dir().join(format!("lazyloop-{:?}", crate::lang::now()).to_lowercase());
        let pics = App::demo_pics()?;
        for dark in [true, false] {
            for (name, set) in scenes.iter().filter(|s| only.is_empty() || only.split(',').any(|o| o == s.0)) {
                let mut a = App::demo_in(&data);
                for e in std::fs::read_dir(a.store.configs()).into_iter().flatten().flatten() {
                    let _ = std::fs::remove_file(e.path());
                }
                for (n, f) in &pics {
                    let _ = f.save_png(&a.store.image(n));
                }
                a.motion = false;
                (a.settings.skin, a.settings.accent) = look;
                set(&mut a);
                // Lange Ansichten ganz zeigen.
                let (w, h) = match *name {
                    "schmal" => (MIN_W, MIN_H),
                    "einstellungen" | "optionen" | "statistik" | "zahl" if margin > 0.0 => (WIN_W, 860.0),
                    "einstellungen" => (WIN_W, 2780.0),
                    "optionen" => (WIN_W, 1060.0),
                    "live" => (WIN_W, 560.0),
                    "statistik" | "zahl" => (WIN_W, 860.0),
                    _ => a.shape.size(),
                };
                let g = crate::gfx::Gfx::offscreen((w * scale) as u32, (h * scale) as u32, scale)?;
                let mut ui = crate::ui::Ui::new(g, dark);
                ui.set_look(dark, a.settings.skin, a.settings.accent, a.settings.glass);
                // Mehrere Durchgänge, bis gemessene Höhen und Übergänge stehen.
                for n in 0..60 {
                    ui.begin();
                    if *name == "live" { App::live_picture(&mut ui, w, h) } else { a.frame(&mut ui, w, h) }
                    if n == 3 && margin > 0.0 {
                        // Die Projektseite zeigt aus den Einstellungen die Farbwelten.
                        ui.scroll_to(crate::ui::id("setscroll", 0), 388.0, 760.0);
                    }
                    if !ui.end()? && !a.again && n > 4 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
                let path = dir.join(format!("{name}-{}.png", if dark { "dunkel" } else { "hell" }));
                ui.g.shot(&path, margin)?;
                out.push(path);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lazyloop-app-{}", new_id()));
        (App::new(Store::at(&dir)), dir)
    }

    fn frame(w: usize, h: usize) -> Frame {
        Frame { x: 0, y: 0, w, h, px: (0..w * h * 4).map(|i| (i % 251) as u8).collect() }
    }

    #[test]
    fn saves_after_a_pause_and_forgets_deleted() {
        let (mut a, dir) = temp();
        a.watch_changes();
        a.add(Action::Wait { ms: 5, random_ms: 0 });
        a.watch_changes();
        assert!(a.wake_in().is_some_and(|d| d <= SAVE_AFTER));
        a.save_at = Some(Instant::now());
        a.tick();
        assert_eq!(a.store.load_all(), a.doc.macros);
        assert_eq!(a.store.settings().last, a.doc.mac().id);
        // Auch die Statistik eines Makros, das stundenlang läuft.
        a.watch_changes();
        a.save_at = None;
        a.count("x", Default::default(), 60, 1);
        a.watch_changes();
        assert!(a.save_at.is_some());
        a.doc.delete_macro(0);
        a.flush();
        assert!(a.store.load_all().is_empty());
        a.doc.undo();
        a.flush();
        assert_eq!(a.store.load_all().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotkeys_are_unique_and_explained() {
        let (mut a, dir) = temp();
        a.doc.change(0, |m| m.hotkey = Some(0x75));
        a.doc.new_macro();
        let own = Hot::Macro(a.doc.mac().id.clone());
        assert!(!a.accept_hotkey(0x75, &own));
        assert!(a.toast.as_ref().unwrap().text.contains("Mein erstes Makro"));
        assert!(!a.accept_hotkey(b'A' as u16, &own));
        assert!(!a.accept_hotkey(0x78, &own));
        assert!(a.accept_hotkey(0x76, &own));
        assert!(a.accept_hotkey(0x78, &Hot::Record));
        a.doc.change(0, |m| m.hotkey = Some(0x75));
        assert_eq!(a.hotkeys().len(), 3);
        a.mode = Mode::Record { since: Instant::now(), count: 0 };
        assert_eq!(a.hotkeys().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recording_goes_into_the_open_track() {
        let (mut a, dir) = temp();
        let screen = Place { dx: 0, dy: 0, whole: Area { x: 0, y: 0, w: 100, h: 100 }, bound: false, k: (1.0, 1.0) };
        a.recorded(vec![], screen);
        assert!(a.toast.as_ref().unwrap().text.contains("keine Eingabe"));
        a.recorded(vec![key_step('A')], screen);
        a.recorded(vec![Step { delay_ms: 0, ..key_step('B') }], screen);
        assert_eq!(a.doc.steps().iter().map(|s| s.delay_ms).collect::<Vec<_>>(), [1000, 300]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_steps_follow_the_track() {
        let (mut a, dir) = temp();
        a.picked_rect(Pick::NewImage, Area { x: 0, y: 0, w: 20, h: 20 }, &frame(20, 20));
        let Action::Image(s) = &a.doc.steps()[0].action else { panic!() };
        assert_eq!((s.file.as_str(), s.timeout_ms, s.missing), ("Bild 1.png", Some(10_000), Missing::Stop));
        a.doc.add_track(TrackMode::Side);
        a.picked_rect(Pick::NewImage, Area { x: 0, y: 0, w: 20, h: 20 }, &frame(20, 20));
        let Action::Image(s) = &a.doc.steps()[0].action else { panic!() };
        assert_eq!((s.file.as_str(), s.missing), ("Bild 2.png", Missing::NextRound));
        a.add_key();
        assert_eq!(a.doc.steps()[1].delay_ms, 1000);
        // Zu kleine Ausschnitte werden abgelehnt.
        a.picked_rect(Pick::NewImage, Area { x: 0, y: 0, w: 2, h: 2 }, &frame(2, 2));
        assert_eq!(a.doc.steps().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn starters_make_a_ready_macro() {
        let (mut a, dir) = temp();
        a.picked_rect(Pick::Starter(true), Area { x: 0, y: 0, w: 20, h: 20 }, &frame(20, 20));
        let m = a.doc.mac();
        assert_eq!((m.tracks.len(), m.repeat.mode, side_count(m)), (2, RepeatMode::Endless, 1));
        assert!(matches!(&m.tracks[0].steps[0].action, Action::Image(s) if s.timeout_ms.is_none()));
        assert!(a.doc.undo() && !a.doc.mac().runs());
        a.starter_key();
        assert!(a.doc.mac().runs() && a.after == Some(After::Capture));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_rename_delete_import() {
        let (mut a, dir) = temp();
        a.picked_rect(Pick::NewImage, Area { x: 0, y: 0, w: 20, h: 20 }, &frame(20, 20));
        a.select_pic(Some("Bild 1.png".into()));
        a.pic_name = "Knopf: rot?".into();
        a.rename_pic();
        assert_eq!(a.pics, ["Knopf rot.png"]);
        assert_eq!(a.doc.users("Knopf rot.png").len(), 1);
        assert_eq!(a.store.load_all()[0], a.doc.macros[0]);
        a.delete_pic();
        assert!(a.cmds.is_empty() && a.toast.as_ref().unwrap().text.contains("Mein erstes Makro"));
        a.doc.remove_selected();
        a.delete_pic();
        assert_eq!(a.cmds, [Cmd::Trash("Knopf rot.png".into())]);
        let src = a.store.image("Knopf rot.png");
        let junk = dir.join("kaputt.png");
        std::fs::write(&junk, b"nichts").unwrap();
        a.import_pics(&[src, junk]);
        assert_eq!(a.pics, ["Knopf rot.png", "Knopf rot 2.png"]);
        a.pic_name = "  ..".into();
        a.rename_pic();
        assert_eq!(a.pic_name, "Knopf rot 2");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn macro_file_travels_and_drops_taken_hotkey() {
        let (mut a, dir) = temp();
        a.picked_rect(Pick::NewImage, Area { x: 0, y: 0, w: 20, h: 20 }, &frame(20, 20));
        a.doc.change(0, |m| (m.name, m.hotkey) = ("Eins".into(), Some(0x78)));
        let file = dir.join("x.lazyloop");
        a.export_macro(0, &file);
        let (mut b, dir2) = temp();
        b.dropped(vec![file.clone(), dir.join("x.txt")]);
        assert_eq!((b.doc.macros.len(), b.doc.mac().name.as_str(), b.doc.mac().hotkey), (1, "Eins", None));
        assert!(b.import_macro(&dir.join("fehlt.lazyloop")).is_none());
        b.flush();
        assert_eq!(b.store.load_all(), b.doc.macros);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(dir2).unwrap();
    }

    /// Ein Makro, in dem alles vorkommt, kommt auf jedem Weg unverändert in einem leeren LazyLoop an.
    #[test]
    fn everything_travels_with_the_file() {
        let dir = std::env::temp_dir().join(format!("lazyloop-reise-{}", new_id()));
        let mut a = App::demo_in(&dir);
        a.settings.phone.url = "https://ntfy.sh/streng-geheim".into();
        let extra = "Grüße 你好 🙂.png";
        std::fs::write(a.store.image(extra), frame(33, 21).png(Some((1280, 720))).unwrap()).unwrap();
        a.doc.macros.truncate(3);
        let next = a.doc.macros[1].id.clone();
        let m = &mut a.doc.macros[0];
        // Auch das Bild eines ausgeschalteten Schritts in einem Ablauf auf Abruf
        let mut off = Step::new(
            Action::Image(ImageStep {
                file: extra.into(),
                accuracy: 0.87,
                area: Some(Area { x: -1920, y: 5, w: 300, h: 200 }),
                wait_for: WaitFor::Vanish,
                found: Found::Nothing,
                offset: (-7, 9),
                all: false,
                any_size: true,
                timeout_ms: None,
                missing: Missing::Skip(3),
            }),
            123,
        );
        off.enabled = false;
        m.tracks[3].steps.push(off);
        let mut number = number_case(Area { x: 1, y: 2, w: 30, h: 40 });
        number.run = Some(m.tracks[2].id.clone());
        let words = Case { sight: Sight::Text { text: "Weiter".into(), area: None }, found: Found::Click, run: Some(m.tracks[3].id.clone()) };
        let last = m.tracks[3].id.clone();
        m.tracks[1].steps.extend([
            Step::new(Action::Path { points: vec![(0, -5, 7), (16, 900, 40)] }, 1),
            Step::new(Action::Notify { text: "Fertig: \"10K\" \\ 你好".into(), shot: true }, 2),
            Step::new(Action::Text { text: "Zeile 1\nZeile 2\t🙂".into(), per_char_ms: 9 }, 3),
            Step::new(Action::Branch(BranchStep { cases: vec![number, words], timeout_ms: Some(0), missing: Missing::LeaveLoop }), 4),
            Step::new(Action::Loop { times: Some(7) }, 5),
            Step::new(Action::Loop { times: None }, 6),
            Step::new(Action::Find(FindStep {
                text: "Größe \"10\" 你好".into(),
                area: Some(Area { x: 9, y: 8, w: 70, h: 60 }),
                wait_for: WaitFor::Vanish,
                found: Found::RightClick,
                all: true,
                timeout_ms: None,
                missing: Missing::LeaveLoop,
            }), 7),
            Step::new(Action::LoopEnd, 8),
            Step::new(Action::Count(CountStep { name: "Zähler 你".into(), every: 12, run: Some(last), then: Missing::Stop }), 9),
            Step::new(Action::LoopEnd, 10),
        ]);
        m.repeat = Repeat { mode: RepeatMode::Clock, count: 7, duration_s: 77, clock_min: 61, speed: 1.3 };
        m.target = Some(Target { exe: "spiel.exe".into(), title: "Mein Spiel ä".into() });
        m.fit = Some(Fit { w: 1280, h: 720, mode: FitMode::Scale });
        m.guard = Guard { on: true, tries: 4, idle_min: 9, run: Some(m.tracks[3].id.clone()) };
        m.plan = Plan { on: true, minute: 5, days: 0b101 };
        m.next = Some(next.clone());
        // Nur der Zeitplan kommt ausgeschaltet an: Ein fremdes Makro soll nicht von selbst loslaufen.
        let mut want = m.clone();
        want.plan.on = false;
        let pics: BTreeSet<String> = want.clone().images_mut().into_iter().map(|f| f.clone()).collect();
        assert_eq!(pics.len(), 3);

        let (one, all) = (dir.join("eins.lazyloop"), dir.join("alle"));
        std::fs::create_dir(&all).unwrap();
        a.export_macro(0, &one);
        let t = a.toast.take().unwrap();
        assert!(t.text.contains("„Taste wiederholen“ startet danach") && matches!(t.act, Some((_, Act::Reveal(_)))), "{}", t.text);
        a.export_all(&all);
        assert!(a.toast.as_ref().unwrap().text.starts_with("3 Makros exportiert."));
        a.save_config(0);
        let config = a.store.config(a.config.as_ref().unwrap());
        for (i, way) in [&one, &all.join("Bericht bestätigen.lazyloop"), &config].into_iter().enumerate() {
            assert!(!std::fs::read_to_string(way).unwrap().contains("streng-geheim"));
            let (mut b, to) = temp();
            if i == 2 {
                b.add_configs(&[way.clone()]);
                let file = b.config.clone().unwrap();
                b.load_config(&file);
            } else {
                b.import_macro(way);
            }
            // So, wie es nach einem Neustart von der Platte kommt.
            b.flush();
            assert_eq!(b.store.load_all().iter().find(|m| m.id == want.id), Some(&want), "Weg {i}");
            for p in &pics {
                assert!(std::fs::read(b.store.image(p)).unwrap() == std::fs::read(a.store.image(p)).unwrap(), "{p}");
                Template::load(&b.store.image(p)).unwrap();
            }
            // Noch einmal dieselbe Datei legt nichts doppelt an.
            b.import_macro(way);
            assert_eq!(std::fs::read_dir(b.store.images()).unwrap().count(), 3);
            std::fs::remove_dir_all(to).unwrap();
        }

        // Alle zusammen: Auch das Makro danach ist wieder da.
        let list = |d: &Path| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
        let (mut b, to) = temp();
        b.import_macros(&list(&all));
        assert_eq!(b.toast.as_ref().unwrap().text, "3 Makros importiert.");
        for m in &a.doc.macros {
            let mut m = m.clone();
            m.plan.on = false;
            assert_eq!(b.doc.find(&m.id), Some(&m));
        }
        assert!(b.doc.find(&next).is_some());
        std::fs::write(dir.join("kaputt.lazyloop"), "nichts").unwrap();
        b.import_macros(&[one.clone(), dir.join("kaputt.lazyloop")]);
        assert_eq!(b.toast.as_ref().unwrap().text, "1 Makro importiert, 1 nicht lesbar.");
        std::fs::remove_dir_all(to).unwrap();
        // Ein zweiter Export in denselben Ordner überschreibt nichts.
        a.export_all(&all);
        assert_eq!(list(&all).len(), 6);

        // Fehlt ein Bild, entsteht keine halbe Datei, und die Meldung nennt es.
        std::fs::remove_file(a.store.image(extra)).unwrap();
        let (broken, rest) = (dir.join("halb.lazyloop"), dir.join("rest"));
        std::fs::create_dir(&rest).unwrap();
        a.export_macro(0, &broken);
        assert!(!broken.exists() && a.toast.as_ref().unwrap().text.contains("„Grüße 你好 🙂“ fehlt"));
        a.export_all(&rest);
        let t = a.toast.as_ref().unwrap();
        assert!(t.tone == Tone::Bad && t.text.starts_with("2 Makros exportiert.") && t.text.contains("Bericht bestätigen"), "{}", t.text);
        assert_eq!(list(&rest).len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn numbers_survive_the_file() {
        for n in (50..=100).chain([130, 250, 1000]) {
            let x = n as f32 / 100.0;
            assert_eq!(serde_json::from_str::<f32>(&serde_json::to_string(&x).unwrap()).unwrap(), x);
        }
    }

    #[test]
    fn bound_window_moves_coordinates() {
        let p = Place { dx: 100, dy: 50, whole: Area { x: 100, y: 50, w: 200, h: 100 }, bound: true, k: (1.0, 1.0) };
        // Doppelt so breit wie beim Einrichten: hin und zurück ergibt dasselbe.
        let wide = Place { k: (2.0, 1.0), ..p };
        assert_eq!((wide.point((140, 60)), wide.there((20, 10))), (Some((20, 10)), (140, 60)));
        let a = Area { x: 5, y: 5, w: 30, h: 20 };
        assert_eq!(wide.area(wide.screen(Some(a))), Some(a));
        assert_eq!(p.point((110, 60)), Some((10, 10)));
        assert_eq!(p.point((90, 60)), None);
        assert_eq!(p.area(Area { x: 80, y: 40, w: 50, h: 20 }), Some(Area { x: 0, y: 0, w: 30, h: 10 }));
        assert_eq!(p.area(Area { x: 0, y: 0, w: 50, h: 20 }), None);
        assert_eq!(p.screen(Some(Area { x: 1, y: 2, w: 3, h: 4 })), Area { x: 101, y: 52, w: 3, h: 4 });
        assert_eq!(p.screen(None), p.whole);
    }

    #[test]
    fn command_line_round_trip() {
        let o = Order::parse(["--import", r"C:\Ä b\x.lazyloop", "--start", "Mein Makro"].map(String::from));
        assert_eq!((o.import.len(), o.start.as_deref()), (1, Some("Mein Makro")));
        assert_eq!(Order::decode(&o.encode()), o);
        let o = Order::parse(["y.LAZYLOOP".to_string(), "--egal".into(), "--start".into()]);
        assert!(o.import[0].is_absolute() && o.start.is_none());
        assert_eq!(Order::parse([]), Order::default());
        let o = Order::parse(["--tray".to_string()]);
        assert!(o.quiet && Order::decode(&o.encode()) == o);
    }

    #[test]
    fn numbers_window_size_and_report() {
        let (mut a, dir) = temp();
        // Zahl aus dem Hinzufügen-Menü, dann ein neuer Bereich dafür
        a.picked_rect(Pick::NewNumber, Area { x: 5, y: 6, w: 70, h: 20 }, &frame(70, 20));
        a.picked_rect(Pick::CaseNumber(0, Some(0)), Area { x: 9, y: 6, w: 70, h: 20 }, &frame(70, 20));
        a.picked_rect(Pick::CaseNumber(0, None), Area { x: 1, y: 6, w: 70, h: 20 }, &frame(70, 20));
        let Action::Branch(b) = &a.doc.steps()[0].action else { panic!() };
        let xs: Vec<i32> = b.cases.iter().map(|c| if let Sight::Number { area, .. } = &c.sight { area.x } else { panic!() }).collect();
        assert!(xs == [9, 1] && a.after == Some(After::Type), "{xs:?}");
        // Ohne Wert erklärt der Test, was fehlt.
        assert!(a.test(0).1.contains("Trag eine Zahl ein"));

        // Ein fehlendes Fenster lässt die Größe, wie sie ist.
        a.doc.change(0, |m| {
            m.target = Some(Target { exe: "gibt es nicht.exe".into(), title: "x".into() });
            m.fit = Some(Fit { w: 800, h: 600, mode: FitMode::Off });
        });
        a.set_fit(FitMode::Scale, false);
        assert_eq!(a.doc.mac().fit, Some(Fit { w: 800, h: 600, mode: FitMode::Scale }));
        a.set_fit(FitMode::Scale, true);
        assert_eq!(a.doc.mac().fit, Some(Fit { w: 800, h: 600, mode: FitMode::Scale }));
        assert!(a.toast.is_some());

        let id = a.doc.mac().id.clone();
        let t = Tally { rounds: 3, hits: 7, pics: [("Knopf.png".to_string(), 7)].into(), ..Tally::default() };
        a.count(&id, t, 3700, 1);
        assert_eq!(a.report(&id), "heute 1:01:40 gelaufen, 7 Treffer\n7× Knopf");
        a.flush();
        assert_eq!(a.store.stats(), a.stats);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn progress_text() {
        let mut p = Progress { round: 3, step: 1, ..Progress::default() };
        let mut r = Repeat::default();
        assert_eq!(play_line(&p, &r, 4, None), "Schritt 2 von 4");
        r.count = 10;
        assert_eq!(play_line(&p, &r, 4, None), "Runde 3 von 10");
        assert_eq!(play_share(&p, &r, 4, Duration::ZERO, None), Some(0.225));
        r.mode = RepeatMode::Endless;
        p.side = 2;
        assert_eq!(play_line(&p, &r, 4, None), "Runde 3, 2 nebenbei");
        assert_eq!(play_share(&p, &r, 4, Duration::ZERO, None), None);
        r.mode = RepeatMode::Duration;
        let l = Duration::from_millis(61_200);
        p.lap = Some((2, Some(5)));
        assert_eq!(play_line(&p, &r, 4, Some(l)), "Runde 3, Durchgang 2 von 5, noch 1:02");
        p.lap = Some((8, None));
        assert_eq!(play_line(&p, &Repeat::default(), 4, None), "Durchgang 8");
        p.lap = None;
        assert_eq!(play_line(&p, &r, 4, Some(l)), "Runde 3, noch 1:02, 2 nebenbei");
        assert_eq!(play_share(&p, &r, 4, l / 2, Some(l)), Some(0.5));
        assert_eq!(result_text(&Done::TimeUp, 12).1, "Die Zeit ist um, das waren 12 Runden.");
        assert_eq!(rough(8_449), "8,4 s");
        assert_eq!(rough(12_600), "13 s");
        let mut t = Track::new("x", TrackMode::Side);
        assert_eq!(summary(&t, 1.0), "Noch keine Schritte");
        t.steps.push(key_step('A'));
        assert_eq!(summary(&t, 2.0), "1 Schritt, etwa 0,5 s");
    }

    #[test]
    fn names_for_files() {
        assert_eq!(clean_name(" a/b:c.png ").as_deref(), Some("abc"));
        assert_eq!(clean_name("???"), None);
        assert_eq!(bare("Bild 1.png"), "Bild 1");
        assert_eq!(short_path(Path::new(r"D:\Makros")), r"D:\Makros");
        if let Ok(home) = std::env::var("USERPROFILE") {
            assert_eq!(short_path(&Path::new(&home).join("x")), r"%USERPROFILE%\x");
        }
    }

    /// Schreibt die Bilder zur Sichtprüfung: cargo test -- --ignored bilder
    /// LAZYLOOP_LANG=ru zeigt sie auf Russisch und nennt Texte, die nicht ganz zu sehen sind.
    /// LAZYLOOP_ONLY=haupt,bild wählt aus, LAZYLOOP_SKIN=ocean färbt um, LAZYLOOP_MARGIN=40 legt sie auf einen Hintergrund.
    #[test]
    #[ignore]
    fn bilder() {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let dir = std::env::var_os("LAZYLOOP_SHOTS").map_or_else(|| std::env::temp_dir().join("lazyloop-bilder"), PathBuf::from);
        let lang = crate::lang::ALL.iter().map(|l| l.0).find(|l| format!("{l:?}").eq_ignore_ascii_case(&var("LAZYLOOP_LANG")));
        crate::lang::set(lang.or(Some(crate::lang::Lang::De)));
        let skin = Skin::ALL.into_iter().find(|s| format!("{s:?}").eq_ignore_ascii_case(&var("LAZYLOOP_SKIN"))).unwrap_or_default();
        let margin = var("LAZYLOOP_MARGIN").parse().unwrap_or(0.0);
        for p in App::shots(&dir, &var("LAZYLOOP_ONLY"), (skin, Accent::Auto), margin).unwrap() {
            println!("{}", p.display());
        }
        for s in crate::gfx::CUT.lock().unwrap().iter() {
            println!("abgeschnitten: {s}");
        }
    }
}
