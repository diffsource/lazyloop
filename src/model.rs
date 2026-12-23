//! Datenmodell: ein Makro ist eine Liste von Schritten plus Wiederhol-Einstellungen.

use crate::lang::{tr, Lang};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// Was bei einer Taste oder Maustaste passieren soll.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Press {
    /// Drücken und wieder loslassen.
    Tap,
    /// Nur herunterdrücken (bleibt gehalten).
    Down,
    /// Nur loslassen.
    Up,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

/// Eine Taste, so wie Windows sie meldet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub vk: u16,
    pub scan: u16,
    pub ext: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Found {
    Click,
    DoubleClick,
    RightClick,
    Move,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Missing {
    Continue,
    /// Die nächsten n Schritte überspringen.
    Skip(u32),
    /// Diese Runde abbrechen und die nächste beginnen.
    NextRound,
    Stop,
    /// Hinter dem Ende der innersten Schleife weitermachen, auch der eines Aufrufers.
    LeaveLoop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitFor {
    Appear,
    Vanish,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageStep {
    /// Dateiname der PNG im Bilder-Ordner.
    pub file: String,
    /// 0.5 bis 1.0
    pub accuracy: f32,
    pub area: Option<Area>,
    pub wait_for: WaitFor,
    pub found: Found,
    /// Klickpunkt relativ zur Bildmitte.
    pub offset: (i32, i32),
    /// Alle Treffer nacheinander bedienen statt nur den besten.
    pub all: bool,
    /// Auch etwas größer oder kleiner dargestellt erkennen.
    #[serde(default)]
    pub any_size: bool,
    /// None wartet unbegrenzt, Some(0) schaut genau einmal nach.
    pub timeout_ms: Option<u64>,
    pub missing: Missing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Click { button: Button, press: Press, double: bool, x: i32, y: i32, at_cursor: bool },
    Drag { button: Button, x1: i32, y1: i32, x2: i32, y2: i32, ms: u64 },
    /// Aufgezeichneter Mausweg: (ms seit Schrittbeginn, x, y)
    Path { points: Vec<(u32, i32, i32)> },
    /// `at` = None scrollt dort, wo die Maus gerade steht.
    Scroll { notches: i32, horizontal: bool, at: Option<(i32, i32)> },
    Key { key: Key, mods: Mods, press: Press, hold_ms: u64 },
    Text { text: String, per_char_ms: u64 },
    Wait { ms: u64, random_ms: u64 },
    Image(ImageStep),
    /// Relative Mausbewegung für Spiele, die den Zeiger festhalten (Kamera drehen).
    /// (ms seit Schrittbeginn, dx, dy) in rohen Mauszählern.
    Look { moves: Vec<(u32, i32, i32)> },
    Color(ColorStep),
    Branch(BranchStep),
    /// Nachricht aufs Handy, auf Wunsch mit einem Foto des gebundenen Fensters.
    Notify { text: String, shot: bool },
    Find(FindStep),
    /// Alles bis zum passenden `LoopEnd` so oft wiederholen. None: endlos.
    Loop { times: Option<u32> },
    LoopEnd,
    Count(CountStep),
}

/// Sucht einen Text auf dem Bildschirm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FindStep {
    pub text: String,
    pub area: Option<Area>,
    pub wait_for: WaitFor,
    pub found: Found,
    /// Alle Stellen nacheinander bedienen statt nur die beste.
    pub all: bool,
    /// None wartet unbegrenzt, Some(0) schaut genau einmal nach.
    pub timeout_ms: Option<u64>,
    pub missing: Missing,
}

/// Zählt mit, wie oft es hier vorbeikommt, und tut bei jedem `every`. Mal etwas.
/// Schritte mit demselben Namen zählen gemeinsam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CountStep {
    pub name: String,
    pub every: u32,
    /// Id des Ablaufs, der dann einmal durchläuft.
    pub run: Option<String>,
    /// Wie es danach weitergeht. `Stop` heißt hier: Das Makro ist fertig.
    pub then: Missing,
}

/// Woran ein Fall erkannt wird.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Sight {
    Image { file: String, accuracy: f32, area: Option<Area> },
    Color { x: i32, y: i32, rgb: [u8; 3], tolerance: u8 },
    /// Eine Zahl auf dem Bildschirm. `value` bleibt so stehen, wie sie eingegeben wurde, z. B. "10K".
    Number { area: Area, above: bool, value: String },
    Text { text: String, area: Option<Area> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub sight: Sight,
    /// Bei Bildern und Texten: was mit dem Treffer passiert, bevor der Ablauf startet.
    pub found: Found,
    /// Id des Ablaufs, der dann einmal durchläuft. None macht einfach weiter.
    pub run: Option<String>,
}

/// Wenn-dann: wartet, bis einer der Fälle zutrifft. Treffen mehrere gleichzeitig zu,
/// gewinnt der oberste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BranchStep {
    pub cases: Vec<Case>,
    /// None wartet unbegrenzt, Some(0) schaut genau einmal nach.
    pub timeout_ms: Option<u64>,
    /// Wenn kein Fall zutrifft.
    pub missing: Missing,
}

/// Wartet, bis ein Bildschirmpunkt eine Farbe hat oder nicht mehr hat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorStep {
    pub x: i32,
    pub y: i32,
    pub rgb: [u8; 3],
    /// Größte erlaubte Abweichung je Farbkanal, 0 bis 255.
    pub tolerance: u8,
    pub wait_for: WaitFor,
    /// None wartet unbegrenzt, Some(0) schaut genau einmal nach.
    pub timeout_ms: Option<u64>,
    pub missing: Missing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub action: Action,
    /// Pause vor diesem Schritt.
    pub delay_ms: u64,
    pub enabled: bool,
}

impl Step {
    pub fn new(action: Action, delay_ms: u64) -> Self {
        Step { action, delay_ms, enabled: true }
    }

    /// Ungefähre Dauer in ms bei Tempo 1.
    pub fn duration(&self) -> u64 {
        if !self.enabled {
            return 0;
        }
        self.delay_ms
            + match &self.action {
                Action::Click { double, .. } => if *double { 90 } else { 30 },
                Action::Drag { ms, .. } => *ms,
                Action::Path { points } => points.last().map_or(0, |p| p.0 as u64),
                Action::Scroll { .. } => 10,
                Action::Key { press, hold_ms, .. } => if *press == Press::Tap { *hold_ms } else { 0 },
                Action::Text { text, per_char_ms } => text.chars().count() as u64 * per_char_ms,
                Action::Wait { ms, random_ms } => ms + random_ms / 2,
                Action::Image(_) => 100,
                Action::Look { moves } => moves.last().map_or(0, |p| p.0 as u64),
                Action::Color(_) => 20,
                Action::Branch(_) => 100,
                Action::Find(_) => 300,
                Action::Notify { .. } | Action::Loop { .. } | Action::LoopEnd | Action::Count(_) => 0,
            }
    }

    /// Anfang oder Ende einer Schleife.
    pub fn is_loop(&self) -> bool {
        matches!(self.action, Action::Loop { .. } | Action::LoopEnd)
    }
}

/// Schleifen als (Anfang, Ende), nach Anfang geordnet. Fehlt ein Ende, reicht die Schleife bis hinter
/// den letzten Schritt. Ein Ende ohne Anfang gehört zu keiner.
pub fn loops(steps: &[Step]) -> Vec<(usize, usize)> {
    let (mut out, mut open) = (vec![], vec![]);
    for (i, s) in steps.iter().enumerate() {
        match s.action {
            Action::Loop { .. } => open.push(i),
            Action::LoopEnd => out.extend(open.pop().map(|a| (a, i))),
            _ => {}
        }
    }
    out.extend(open.into_iter().map(|a| (a, steps.len())));
    out.sort_unstable();
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Count,
    Duration,
    Clock,
    Endless,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Repeat {
    pub mode: RepeatMode,
    pub count: u32,
    pub duration_s: u64,
    /// Minuten seit Mitternacht.
    pub clock_min: u32,
    pub speed: f32,
}

impl Default for Repeat {
    fn default() -> Self {
        Repeat { mode: RepeatMode::Count, count: 1, duration_s: 600, clock_min: 18 * 60, speed: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackMode {
    /// Läuft neben dem Hauptablauf in Dauerschleife.
    #[default]
    Side,
    /// Läuft nur, wenn ein Wenn-dann-Schritt ihn aufruft.
    OnCall,
}

/// Ein Ablauf. Der erste eines Makros ist immer der Hauptablauf, dort zählt `mode` nicht.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mode: TrackMode,
    pub steps: Vec<Step>,
}

impl Track {
    pub fn new(name: &str, mode: TrackMode) -> Self {
        Track { id: new_id(), name: name.into(), mode, steps: vec![] }
    }
    /// Ungefähre Dauer einer Runde. Eine endlose Schleife zählt einmal.
    pub fn duration(&self) -> u64 {
        // Je offener Schleife die Summe bisher und die Zahl der Durchgänge.
        let mut open = vec![(0u64, 1u64)];
        let close = |open: &mut Vec<(u64, u64)>| {
            if open.len() > 1 {
                let (sum, times) = open.pop().unwrap_or_default();
                let outer = &mut open.last_mut().expect("nie leer").0;
                *outer = outer.saturating_add(sum.saturating_mul(times));
            }
        };
        for s in &self.steps {
            if let Action::Loop { times } = s.action {
                open.push((0, times.filter(|_| s.enabled).unwrap_or(1).max(1) as u64));
            }
            let sum = &mut open.last_mut().expect("nie leer").0;
            *sum = sum.saturating_add(s.duration());
            if s.action == Action::LoopEnd {
                close(&mut open);
            }
        }
        while open.len() > 1 {
            close(&mut open);
        }
        open[0].0
    }
    /// Hat mindestens einen aktiven Schritt.
    pub fn runs(&self) -> bool {
        self.steps.iter().any(|s| s.enabled && !s.is_loop())
    }
}

/// Hilfe beim Festhängen: Dasselbe Bild wird an derselben Stelle immer wieder angeklickt, ohne dass
/// etwas anderes erkannt wird.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guard {
    pub on: bool,
    pub tries: u32,
    /// Auch nach so vielen Minuten ganz ohne Treffer eingreifen, 0 heißt nie.
    pub idle_min: u32,
    /// Ablauf, der dann einmal läuft. Danach beginnt in jedem Fall eine neue Runde.
    pub run: Option<String>,
}

impl Default for Guard {
    fn default() -> Self {
        Guard { on: false, tries: 6, idle_min: 0, run: None }
    }
}

/// Startet das Makro von selbst zu einer Uhrzeit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub on: bool,
    /// Minuten seit Mitternacht.
    pub minute: u32,
    /// Ein Bit je Wochentag, Montag ist das niedrigste.
    pub days: u8,
}

impl Default for Plan {
    fn default() -> Self {
        Plan { on: false, minute: 18 * 60, days: 0x7F }
    }
}

impl Plan {
    /// Ist jetzt die Startzeit? `day` zählt ab Montag.
    pub fn due(&self, day: u32, minute: u32) -> bool {
        self.on && self.minute == minute && self.days >> day & 1 == 1
    }
}

/// Was passiert, wenn das gebundene Fenster eine andere Größe hat als beim Einrichten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    #[default]
    Off,
    /// Positionen, Bereiche und Bilder wachsen mit.
    Scale,
    /// Das Fenster wird beim Start auf die alte Größe gebracht.
    Resize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fit {
    /// Innenfläche des Fensters, für die das Makro gemacht ist.
    pub w: i32,
    pub h: i32,
    pub mode: FitMode,
}

impl Fit {
    /// So viel breiter und höher ist das Fenster jetzt. (1, 1), wenn nichts mitwachsen soll.
    pub fn factor(&self, w: i32, h: i32) -> (f32, f32) {
        if self.mode == FitMode::Off || self.w <= 0 || self.h <= 0 || w <= 0 || h <= 0 {
            return (1.0, 1.0);
        }
        (w as f32 / self.w as f32, h as f32 / self.h as f32)
    }

    /// Größen, in denen ein Bild in einem Fenster von w × h zu sehen sein kann. `made` ist die
    /// Fenstergröße bei der Aufnahme. Manche Spiele wachsen mit der Breite, manche mit der Höhe.
    pub fn sizes(&self, made: Option<(i32, i32)>, w: i32, h: i32) -> Vec<f32> {
        if self.mode == FitMode::Off {
            return vec![];
        }
        let (mw, mh) = made.unwrap_or((self.w, self.h));
        let (a, b) = (w as f32 / mw.max(1) as f32, h as f32 / mh.max(1) as f32);
        let mut v: Vec<f32> = vec![];
        for k in [a.min(b), a.max(b), (a + b) / 2.0] {
            if (0.2..=5.0).contains(&k) && (k - 1.0).abs() > 0.015 && v.iter().all(|x| (x - k).abs() > 0.03) {
                v.push(k);
            }
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Macro {
    pub id: String,
    pub name: String,
    /// Nie leer, Index 0 ist der Hauptablauf.
    pub tracks: Vec<Track>,
    pub repeat: Repeat,
    /// Eigene globale Taste, die genau dieses Makro startet und stoppt (VK-Code).
    #[serde(default)]
    pub hotkey: Option<u16>,
    /// Bindung an ein Programmfenster. Dann sind alle Positionen und Bereiche relativ zu
    /// dessen Innenfläche, gesucht wird nur darin, und Eingaben gehen nur an dieses Fenster.
    #[serde(default)]
    pub target: Option<Target>,
    #[serde(default)]
    pub fit: Option<Fit>,
    #[serde(default)]
    pub guard: Guard,
    #[serde(default)]
    pub plan: Plan,
    /// Id des Makros, das danach startet.
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    /// Dateiname des Programms, z. B. "spiel.exe".
    pub exe: String,
    /// Fenstertitel, nur zur Anzeige und zur Auswahl bei mehreren Fenstern.
    pub title: String,
}

impl Macro {
    pub fn new(name: &str) -> Self {
        let main = Track::new(tr("Hauptablauf"), TrackMode::Side);
        Macro {
            id: new_id(),
            name: name.into(),
            tracks: vec![main],
            repeat: Repeat::default(),
            hotkey: None,
            target: None,
            fit: None,
            guard: Guard::default(),
            plan: Plan::default(),
            next: None,
        }
    }
    /// Gibt es etwas, das von allein losläuft?
    pub fn runs(&self) -> bool {
        self.tracks.iter().enumerate().any(|(i, t)| (i == 0 || t.mode == TrackMode::Side) && t.runs())
    }
    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }
    /// Alle Verweise auf Bilddateien, zum Zählen und Umbenennen.
    pub fn images_mut(&mut self) -> Vec<&mut String> {
        let mut v = vec![];
        for s in self.tracks.iter_mut().flat_map(|t| t.steps.iter_mut()) {
            match &mut s.action {
                Action::Image(i) => v.push(&mut i.file),
                Action::Branch(b) => v.extend(b.cases.iter_mut().filter_map(|c| match &mut c.sight {
                    Sight::Image { file, .. } => Some(file),
                    _ => None,
                })),
                _ => {}
            }
        }
        v
    }
}

/// Nachrichten aufs Handy. Die Adresse ist geheim: Sie bleibt in den Einstellungen und steht nie im
/// Protokoll oder in einem exportierten Makro.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// Discord-Webhook oder ntfy-Adresse, leer heißt aus.
    pub url: String,
    pub ended: bool,
    pub stuck: bool,
    pub gone: bool,
    /// Foto des gebundenen Fensters mitschicken.
    pub shot: bool,
    /// Zwischenstand alle so viele Stunden, 0 heißt nie.
    pub every_h: u32,
}

impl Default for Phone {
    fn default() -> Self {
        Phone { url: String::new(), ended: true, stuck: true, gone: true, shot: false, every_h: 0 }
    }
}

/// Wo Pille und kleine Anzeige liegen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corner {
    TopLeft,
    #[default]
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// None nimmt die Sprache von Windows.
    pub lang: Option<Lang>,
    pub phone: Phone,
    pub corner: Corner,
    /// Töne bei Start, Ende und Fehlern.
    pub sound: bool,
    /// Weiche Übergänge in der Oberfläche.
    pub motion: bool,
    /// LazyLoop startet still neben der Uhr.
    pub start_hidden: bool,
    pub record_moves: bool,
    pub merge_text: bool,
    pub record_vk: u16,
    pub play_vk: u16,
    pub last: String,
    pub theme: ThemeMode,
    pub skin: Skin,
    pub accent: Accent,
    /// Deckkraft des Hintergrunds in Prozent: 0 zeigt das meiste Glas, 100 ist fast deckend.
    pub glass: u8,
    pub overlay: Overlay,
    /// Schließen lässt LazyLoop im Infobereich weiterlaufen.
    pub close_to_tray: bool,
    /// Während der Wiedergabe schläft der PC nicht ein und der Bildschirm bleibt an.
    pub keep_awake: bool,
    /// Sekunden zwischen Abspielen und dem ersten Schritt.
    pub countdown_s: u32,
    /// Maus ganz in die linke obere Bildschirmecke schieben stoppt alles.
    pub corner_stop: bool,
    /// Pausieren, sobald jemand echte Maus oder Tastatur benutzt.
    pub pause_on_user: bool,
    pub resume_after_s: u32,
    /// So lange bleibt die Maustaste bei einem Klick gedrückt.
    pub click_ms: u32,
    pub image_interval_ms: u64,
    /// Vorgaben für neue Bild-Schritte.
    pub default_accuracy: f32,
    pub default_timeout_s: u32,
    pub log: bool,
    /// Neue Versionen von allein laden.
    pub update: bool,
    /// Beim Abspielen Rahmen um alles zeigen, was gesucht und erkannt wird.
    pub live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

/// Farbwelt der Oberfläche, jede in heller und dunkler Fassung.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skin {
    #[default]
    Glass,
    Midnight,
    Ocean,
    Forest,
    Sunset,
    Rose,
    Mono,
    /// Für gute Lesbarkeit: fast deckend, kräftige Kanten.
    Contrast,
}

impl Skin {
    pub const ALL: [Skin; 8] =
        [Skin::Glass, Skin::Midnight, Skin::Ocean, Skin::Forest, Skin::Sunset, Skin::Rose, Skin::Mono, Skin::Contrast];
}

/// Farbe für Knöpfe, Auswahl und Schalter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accent {
    /// Die Farbe der Farbwelt.
    #[default]
    Auto,
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 9] = [
        Accent::Auto,
        Accent::Blue,
        Accent::Purple,
        Accent::Pink,
        Accent::Red,
        Accent::Orange,
        Accent::Yellow,
        Accent::Green,
        Accent::Graphite,
    ];
}

/// Anzeige während der Wiedergabe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Overlay {
    /// Pille mit Stopp-Knopf.
    Pill,
    /// Kleine Statusanzeige in der Ecke, Klicks gehen hindurch.
    Small,
    Off,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lang: None,
            phone: Phone::default(),
            corner: Corner::default(),
            sound: false,
            motion: true,
            start_hidden: false,
            record_moves: false,
            merge_text: true,
            record_vk: 0x78,
            play_vk: 0x79,
            last: String::new(),
            theme: ThemeMode::System,
            skin: Skin::Glass,
            accent: Accent::Auto,
            glass: 0,
            overlay: Overlay::Pill,
            close_to_tray: true,
            keep_awake: true,
            countdown_s: 0,
            corner_stop: true,
            pause_on_user: true,
            resume_after_s: 8,
            click_ms: 60,
            image_interval_ms: 60,
            default_accuracy: 0.9,
            default_timeout_s: 10,
            log: true,
            update: true,
            live: false,
        }
    }
}

/// Ein Makro samt Bildern in einer Datei, zum Sichern und Weitergeben (.lazyloop).
#[derive(Serialize, Deserialize)]
struct Bundle {
    format: u32,
    makro: Macro,
    bilder: std::collections::BTreeMap<String, String>,
}

fn invalid(s: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, s.to_string())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(d: &[u8]) -> String {
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut n, mut bits) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        n = n << 6 | B64.iter().position(|b| *b == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

pub fn new_id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    format!("{:x}{:02x}", t, N.fetch_add(1, Ordering::Relaxed) & 0xff)
}

/// Dateiablage: ein JSON pro Makro, Bilder als PNG daneben.
#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn open() -> Self {
        // Portabel: liegt ein Ordner "daten" neben der exe, bleibt alles dort.
        let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("daten"))).filter(|p| p.is_dir());
        let root = std::env::var_os("LAZYLOOP_DIR").map(PathBuf::from).or(beside).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_else(|| ".".into())).join("LazyLoop")
        });
        Self::at(&root)
    }

    /// Schreibt Makro und alle benutzten Bilder in eine Datei.
    pub fn export(&self, m: &Macro, to: &Path) -> std::io::Result<()> {
        let mut makro = m.clone();
        let mut bilder = std::collections::BTreeMap::new();
        for f in makro.images_mut() {
            if !bilder.contains_key(f) {
                let data = std::fs::read(self.image(f)).map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => invalid(&tf!("Das Bild „{}“ fehlt.", f.trim_end_matches(".png"))),
                    _ => e,
                })?;
                bilder.insert(f.clone(), b64_encode(&data));
            }
        }
        let data = serde_json::to_vec_pretty(&Bundle { format: 1, makro, bilder }).map_err(std::io::Error::other)?;
        self.write(to.to_path_buf(), &data)
    }

    fn unpack(&self, from: &Path) -> std::io::Result<Bundle> {
        let mut b: Bundle = serde_json::from_slice(&std::fs::read(from)?).map_err(std::io::Error::other)?;
        if b.format != 1 || b.makro.tracks.is_empty() {
            return Err(invalid(tr("Diese Datei stammt aus einer neueren Version oder ist leer.")));
        }
        if b.makro.id.is_empty() || !b.makro.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            b.makro.id = new_id();
        }
        Ok(b)
    }

    /// Makro und Bildnamen aus einer .lazyloop-Datei, ohne etwas abzulegen.
    pub fn peek(&self, from: &Path) -> std::io::Result<(Macro, Vec<String>)> {
        self.unpack(from).map(|b| (b.makro, b.bilder.into_keys().collect()))
    }

    /// Liest eine .lazyloop-Datei. Vorhandene andere Bilder werden nie überschrieben,
    /// ein Makro mit gleicher Id wird ersetzt.
    pub fn import(&self, from: &Path) -> std::io::Result<Macro> {
        let bad = invalid;
        let mut b = self.unpack(from)?;
        let mut names = std::collections::BTreeMap::new();
        for (name, data) in &b.bilder {
            let data = b64_decode(data).ok_or_else(|| bad(tr("Ein Bild in der Datei ist beschädigt.")))?;
            // Nur der reine Dateiname zählt, nie ein Pfad aus der Datei.
            let base = Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| n.ends_with(".png"));
            let base = base.ok_or_else(|| bad(tr("Ein Bild in der Datei hat einen ungültigen Namen.")))?;
            let mut file = base.to_string();
            let mut n = 2;
            while self.image(&file).exists() && std::fs::read(self.image(&file))? != data {
                file = format!("{} {n}.png", base.trim_end_matches(".png"));
                n += 1;
            }
            self.write(self.image(&file), &data)?;
            names.insert(name.clone(), file);
        }
        for f in b.makro.images_mut() {
            *f = names.get(f).cloned().ok_or_else(|| bad(tr("In der Datei fehlt ein Bild.")))?;
        }
        self.save(&b.makro)?;
        Ok(b.makro)
    }

    pub fn at(root: &Path) -> Self {
        let s = Store { root: root.to_path_buf() };
        let _ = std::fs::create_dir_all(s.macros());
        let _ = std::fs::create_dir_all(s.images());
        let _ = std::fs::create_dir_all(s.configs());
        s
    }

    fn macros(&self) -> PathBuf {
        self.root.join("makros")
    }
    pub fn images(&self) -> PathBuf {
        self.root.join("bilder")
    }
    pub fn image(&self, file: &str) -> PathBuf {
        self.images().join(file)
    }
    pub fn configs(&self) -> PathBuf {
        self.root.join("configs")
    }
    pub fn config(&self, file: &str) -> PathBuf {
        self.configs().join(file)
    }

    pub fn load_all(&self) -> Vec<Macro> {
        let mut out: Vec<Macro> = std::fs::read_dir(self.macros())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice::<Macro>(&std::fs::read(e.path()).ok()?).ok())
            .filter(|m| !m.tracks.is_empty())
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Liest eine Datei. Ist sie beschädigt, wird sie beiseitegelegt und nicht überschrieben.
    fn read<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.root.join(name);
        let Ok(d) = std::fs::read(&path) else { return T::default() };
        serde_json::from_slice(&d).unwrap_or_else(|_| {
            let _ = std::fs::rename(&path, path.with_extension("kaputt"));
            T::default()
        })
    }

    pub fn stats(&self) -> crate::stats::Stats {
        self.read("statistik.json")
    }

    pub fn save_stats(&self, s: &crate::stats::Stats) -> std::io::Result<()> {
        self.write(self.root.join("statistik.json"), &serde_json::to_vec(s).map_err(std::io::Error::other)?)
    }

    /// Schreibt erst in eine temporäre Datei, damit ein Absturz nie ein halbes Makro hinterlässt.
    fn write(&self, path: PathBuf, data: &[u8]) -> std::io::Result<()> {
        // Angehängt statt ersetzt: Beim Export könnte daneben eine fremde Datei auf .tmp enden.
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        let r = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, path));
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }

    pub fn save(&self, m: &Macro) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(m).map_err(std::io::Error::other)?;
        self.write(self.macros().join(format!("{}.json", m.id)), &data)
    }

    pub fn delete(&self, id: &str) {
        let _ = std::fs::remove_file(self.macros().join(format!("{id}.json")));
    }

    pub fn settings(&self) -> Settings {
        self.read("einstellungen.json")
    }

    pub fn save_settings(&self, s: &Settings) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
        self.write(self.root.join("einstellungen.json"), &data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_roundtrip() {
        let dir = std::env::temp_dir().join(format!("lazyloop-test-{}", new_id()));
        let store = Store::at(&dir);
        let mut m = Macro::new("Test ä");
        let steps = &mut m.tracks[0].steps;
        steps.push(Step::new(Action::Wait { ms: 5, random_ms: 0 }, 10));
        steps.push(Step::new(
            Action::Image(ImageStep {
                file: "a.png".into(),
                accuracy: 0.9,
                area: Some(Area { x: -5, y: 1, w: 2, h: 3 }),
                wait_for: WaitFor::Appear,
                found: Found::Click,
                offset: (1, -1),
                all: true,
                any_size: false,
                timeout_ms: Some(100),
                missing: Missing::Skip(2),
            }),
            0,
        ));
        m.guard = Guard { on: true, tries: 3, idle_min: 5, run: Some("x".into()) };
        m.fit = Some(Fit { w: 800, h: 600, mode: FitMode::Scale });
        m.plan.on = true;
        store.save(&m).unwrap();
        assert_eq!(store.load_all(), vec![m.clone()]);
        // Export und Import, auch wenn dort schon ein anderes Bild gleichen Namens liegt.
        std::fs::write(store.image("a.png"), [1u8, 2, 3, 250, 255]).unwrap();
        let file = dir.join("x.lazyloop");
        store.export(&m, &file).unwrap();
        let other = Store::at(&dir.join("b"));
        std::fs::write(other.image("a.png"), [9u8]).unwrap();
        let mut got = other.import(&file).unwrap();
        assert_eq!(got.images_mut(), vec!["a 2.png"]);
        assert_eq!(std::fs::read(other.image("a 2.png")).unwrap(), [1, 2, 3, 250, 255]);
        assert_eq!(std::fs::read(other.image("a.png")).unwrap(), [9]);
        for n in 0..9u8 {
            let d: Vec<u8> = (0..n).map(|x| x.wrapping_mul(97)).collect();
            assert_eq!(b64_decode(&b64_encode(&d)).unwrap(), d);
        }
        store.delete(&m.id);
        assert!(store.load_all().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_files_get_quiet_defaults() {
        let mut v = serde_json::to_value(Macro::new("alt")).unwrap();
        for k in ["fit", "guard", "plan", "next"] {
            v.as_object_mut().unwrap().remove(k);
        }
        let m: Macro = serde_json::from_value(v).unwrap();
        assert!(!m.guard.on && !m.plan.on && m.fit.is_none() && m.next.is_none());
        let s: Settings = serde_json::from_str(r#"{"play_vk": 119}"#).unwrap();
        assert!(s.play_vk == 119 && s.phone.url.is_empty() && s.lang.is_none());
    }

    #[test]
    fn loops_and_their_time() {
        let (l, e) = (|n| Step::new(Action::Loop { times: Some(n) }, 0), || Step::new(Action::LoopEnd, 0));
        let w = |ms| Step::new(Action::Wait { ms, random_ms: 0 }, 0);
        let time = |steps: &[Step]| Track { steps: steps.to_vec(), ..Track::new("", TrackMode::Side) }.duration();
        // Verschachtelt: 10 + 3 × (5 + 2 × 1) + 7
        let v = [w(10), l(3), w(5), l(2), w(1), e(), e(), w(7)];
        assert_eq!((loops(&v), time(&v)), (vec![(1, 6), (3, 5)], 38));
        // Ein Ende zu viel zählt nicht, ein fehlendes liegt hinter dem letzten Schritt.
        let v = [e(), l(2), w(4)];
        assert_eq!((loops(&v), time(&v)), (vec![(1, 3)], 8));
        let mut v = [l(5), w(4), e()];
        v[0].enabled = false;
        assert_eq!(time(&v), 4);
        let mut t = Track { steps: vec![l(5), e()], ..Track::new("", TrackMode::Side) };
        assert!(!t.runs());
        t.steps.push(w(1));
        assert!(t.runs());
    }

    #[test]
    fn plan_and_fit() {
        let p = Plan { on: true, minute: 90, days: 0b100_0001 };
        assert!(p.due(0, 90) && p.due(6, 90) && !p.due(1, 90) && !p.due(0, 91));
        let f = |mode| Fit { w: 1000, h: 500, mode }.factor(2000, 500);
        assert_eq!((f(FitMode::Scale), f(FitMode::Off)), ((2.0, 1.0), (1.0, 1.0)));
        assert_eq!(Fit { w: 0, h: 5, mode: FitMode::Scale }.factor(10, 10), (1.0, 1.0));
    }
}
