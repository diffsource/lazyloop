//! Bedienelemente im Immediate Mode: Die App zeichnet jedes Bild neu und fragt dabei, was passiert ist.
//!
//! Klicks werden gegen die Flächen des zuletzt gezeigten Bildes geprüft, also gegen das, was die Person
//! wirklich gesehen hat. Drücken und Loslassen gehen deshalb auch dann nicht verloren, wenn beides
//! zwischen zwei Bildern passiert.

use crate::gfx::*;
use crate::model::{Accent, Key, Mods, Skin};
pub use crate::theme::Theme;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::BOOL;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn id(s: &str, n: usize) -> u64 {
    let mut h = DefaultHasher::new();
    (s, n).hash(&mut h);
    h.finish()
}

/// Eingabe aus der Fensterprozedur, Koordinaten in DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ev {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    RightDown(f32, f32),
    /// Zweites Drücken eines Doppelklicks (WM_LBUTTONDBLCLK), ersetzt dort Down.
    Double(f32, f32),
    /// Rasten, positiv nach oben (delta / 120).
    Wheel(f32),
    Key { vk: u16, scan: u16, ext: bool, down: bool, mods: Mods },
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Resp {
    /// Maus steht darauf, auch wenn dort innerhalb der Fläche noch ein kleineres Element derselben Ebene liegt.
    pub hover: bool,
    /// Hier gedrückt und noch nicht losgelassen, auch wenn die Maus inzwischen woanders ist (Ziehen).
    pub held: bool,
    pub clicked: bool,
    pub double: bool,
    pub right: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Primary,
    Plain,
    /// Ohne Fläche. Mit Symbol ein ruhiger Knopf, ohne Symbol ein Textlink.
    Quiet,
    Danger,
}

/// Menüeintrag. `icon` '\0' heißt ohne Symbol, leerer `text` ergibt eine Trennlinie.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub icon: char,
    pub text: String,
    pub danger: bool,
    pub checked: bool,
}

impl Item {
    pub fn new(icon: char, text: &str) -> Item {
        Item { icon, text: text.into(), danger: false, checked: false }
    }
    pub fn line() -> Item {
        Item::default()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Press,
    Link,
    Edit,
    /// Pfeiltasten gehören dem Element.
    Arrows,
    /// Rollbalken, nicht per Tab erreichbar.
    Bar,
    /// Ausgegraut: schluckt Klicks.
    Dead,
}

#[derive(Clone, Copy, Debug)]
struct Spot {
    id: u64,
    /// Sichtbarer Teil.
    r: R,
    full: R,
    layer: u8,
    act: Act,
    /// Rollbereich und Lage darin.
    scroll: Option<(u64, f32)>,
}

#[derive(Clone, Copy)]
struct View {
    id: u64,
    r: R,
    layer: u8,
}

struct Scroll {
    y: f32,
    target: f32,
    max: f32,
    moved: Instant,
    grab: Option<(f32, f32)>,
    want: Option<(f32, f32)>,
}

impl Scroll {
    fn new(now: Instant) -> Scroll {
        // Der Balken soll nicht schon beim ersten Anzeigen aufblitzen.
        let moved = now.checked_sub(BAR_REST).unwrap_or(now);
        Scroll { y: 0.0, target: 0.0, max: 0.0, moved, grab: None, want: None }
    }
}

struct Anim {
    v: f32,
    target: f32,
    eps: f32,
    seen: u64,
}

/// Eingabe für ein Textfeld oder ein Element mit Pfeiltasten.
#[derive(Clone, Copy, Debug, PartialEq)]
enum In {
    /// true: alles markieren.
    Focus(bool),
    Blur,
    Down(f32, bool),
    Drag(f32),
    Word(f32),
    All,
    Key(u16, Mods),
    Char(char),
}

#[derive(Clone, Default)]
struct Edit {
    caret: usize,
    anchor: usize,
    scroll: f32,
    orig: String,
    /// Getippter Text eines Zahlenfelds, solange es bearbeitet wird.
    buf: Option<String>,
    /// Alles wurde beim ersten Klick markiert: Ziehen markiert erst ab ein paar Pixeln neu.
    hold: Option<f32>,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    typing: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Leave {
    Commit,
    Cancel,
}

struct Menu {
    id: u64,
    items: Vec<Item>,
    r: R,
    sel: Option<usize>,
    down: Option<usize>,
    scroll: f32,
    content: f32,
    born: Instant,
}

// Kärtchen der Farbwelten: Höhe des Bildes, Platz für den Namen, Abstand, Rundung.
const CARD_H: f32 = 74.0;
const CARD_NAME: f32 = 28.0;
const CARD_GAP: f32 = 14.0;
const CARD_R: f32 = 11.0;

const ROW: f32 = 28.0;
const GAP: f32 = 9.0;
const PAD: f32 = 5.0;

impl Item {
    fn height(&self) -> f32 {
        if self.text.is_empty() {
            GAP
        } else {
            ROW
        }
    }
}

impl Menu {
    fn row(&self, i: usize) -> R {
        let y: f32 = self.items[..i].iter().map(Item::height).sum();
        R::new(self.r.x + PAD, self.r.y + PAD + y - self.scroll, self.r.w - 2.0 * PAD, self.items[i].height())
    }
    fn at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.r.contains(x, y) {
            return None;
        }
        (0..self.items.len()).find(|&i| !self.items[i].text.is_empty() && self.row(i).contains(x, y))
    }
    /// Nächster wählbarer Eintrag in Richtung `d`, läuft um.
    fn step(&self, from: Option<usize>, d: isize) -> Option<usize> {
        let n = self.items.len() as isize;
        let mut i = from.map_or(if d > 0 { -1 } else { n }, |i| i as isize);
        for _ in 0..n {
            i = (i + d).rem_euclid(n);
            if !self.items[i as usize].text.is_empty() {
                return Some(i as usize);
            }
        }
        None
    }
    fn reveal(&mut self) {
        let Some(i) = self.sel else { return };
        let r = self.row(i);
        let (top, bottom) = (self.r.y + PAD, self.r.bottom() - PAD);
        if r.y < top {
            self.scroll -= top - r.y;
        } else if r.bottom() > bottom {
            self.scroll += r.bottom() - bottom;
        }
    }
    fn max_scroll(&self) -> f32 {
        (self.content - self.r.h).max(0.0)
    }
}

struct Tip {
    key: u64,
    since: Instant,
    r: R,
    text: String,
    seen: u64,
    /// Nach einem Klick bleibt der Hinweis weg, bis die Maus das Element verlässt.
    muted: bool,
}

const TIP_AFTER: Duration = Duration::from_millis(500);
const BLINK: u128 = 530;
const BAR_REST: Duration = Duration::from_millis(900);
/// Länger als jede einstellbare Wiederholverzögerung der Tastatur.
const REPEAT: Duration = Duration::from_millis(1100);

/// So lange blenden Farben beim Wechsel der Farbwelt über.
const FADE: f32 = 0.22;

/// Hell oder dunkel, Farbwelt, Akzent und Deckkraft.
type Look = (bool, Skin, Accent, u8);

pub struct Ui {
    pub g: Gfx,
    pub t: Theme,
    look: Look,
    /// Alte und neue Farben samt Beginn, solange sie überblenden.
    fade: Option<(Theme, Theme, Instant)>,
    pub mx: f32,
    pub my: f32,
    pub mods: Mods,
    /// Folgende Elemente sind ausgegraut und reagieren nicht. Wird bei jedem Bild zurückgesetzt.
    pub off: bool,
    /// Bewegung erlaubt (Windows-Einstellung "Animationseffekte").
    pub motion: bool,
    /// Übergänge in den Einstellungen abgeschaltet.
    pub calm: bool,

    spots: Vec<Spot>,
    next: Vec<Spot>,
    blocks: Vec<(R, u8)>,
    next_blocks: Vec<(R, u8)>,
    views: Vec<View>,
    next_views: Vec<View>,
    layer: u8,

    pressed: Option<u64>,
    press_at: (f32, f32),
    /// (Element, Ort des Loslassens oder None bei Tastatur)
    clicks: Vec<(u64, Option<(f32, f32)>)>,
    doubles: Vec<u64>,
    rights: Vec<(f32, f32)>,
    last_double: Option<(Instant, f32, f32)>,

    focus: Option<u64>,
    /// Fokus kam von der Tastatur, Ring zeigen.
    ring: bool,
    tab_from: Option<u64>,
    keys: Vec<(u16, Mods)>,
    down: Vec<(u16, Instant)>,
    /// (Element, Eingabe, Zeitpunkt nach `tick`)
    inbox: Vec<(u64, In, u64)>,
    edits: HashMap<u64, Edit>,
    /// Zuletzt gesehener Wert je Zahlenfeld, um untergeschobene Werte zu bemerken.
    numbers: HashMap<u64, (f64, u64)>,
    blink: Instant,

    capture: Option<u64>,
    captured: Option<(u64, Key, Mods)>,
    cap_mod: Option<Key>,
    mute: Option<u16>,

    menu: Option<Menu>,
    picked: Option<(u64, usize, u64)>,
    /// Auswahllisten und das Bild, in dem sie zuletzt da waren.
    drops: HashMap<u64, u64>,

    scrolls: HashMap<u64, Scroll>,
    scroll_stack: Vec<(u64, R, f32)>,

    anims: HashMap<u64, Anim>,
    tip: Option<Tip>,
    tip_last: Option<Instant>,
    pending_ring: Option<(R, f32)>,

    now: Instant,
    dt: f32,
    frame: u64,
    /// Zählt bei begin und end, trennt Eingaben vor und während eines Bildes.
    tick: u64,
    moving: bool,
}

impl Ui {
    pub fn new(g: Gfx, dark: bool) -> Ui {
        let t = Theme::new(dark, g.transparent());
        let now = Instant::now();
        Ui {
            g,
            t,
            look: (dark, Skin::Glass, Accent::Auto, 0),
            fade: None,
            mx: FAR,
            my: FAR,
            mods: Mods::default(),
            off: false,
            motion: motion_on(),
            calm: false,
            spots: vec![],
            next: vec![],
            blocks: vec![],
            next_blocks: vec![],
            views: vec![],
            next_views: vec![],
            layer: 0,
            pressed: None,
            press_at: (FAR, FAR),
            clicks: vec![],
            doubles: vec![],
            rights: vec![],
            last_double: None,
            focus: None,
            ring: false,
            tab_from: None,
            keys: vec![],
            down: vec![],
            inbox: vec![],
            edits: HashMap::new(),
            numbers: HashMap::new(),
            blink: now,
            capture: None,
            captured: None,
            cap_mod: None,
            mute: None,
            menu: None,
            picked: None,
            drops: HashMap::new(),
            scrolls: HashMap::new(),
            scroll_stack: vec![],
            anims: HashMap::new(),
            tip: None,
            tip_last: None,
            pending_ring: None,
            now,
            dt: 1.0 / 60.0,
            frame: 0,
            tick: 0,
            moving: false,
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        let (_, skin, accent, glass) = self.look;
        self.set_look(dark, skin, accent, glass);
    }

    /// Aussehen setzen, darf vor jedem Bild kommen. Eine neue Farbwelt oder ein neuer Akzent blendet weich über.
    pub fn set_look(&mut self, dark: bool, skin: Skin, accent: Accent, glass: u8) {
        let (old, new) = (self.look, (dark, skin, accent, glass));
        if old == new {
            return;
        }
        self.look = new;
        let to = Theme::make(dark, self.g.transparent(), skin, accent, glass);
        // Zwischen Hell und Dunkel lägen lauter graue Zwischentöne, und der Regler soll direkt folgen.
        let soft = self.motion && !self.calm && self.frame > 0 && old.0 == dark && (old.1, old.2) != (skin, accent);
        self.fade = soft.then(|| (self.t, to, Instant::now()));
        if !soft {
            self.t = to;
        }
    }

    fn step_fade(&mut self) {
        let Some((from, to, since)) = self.fade else { return };
        let k = since.elapsed().as_secs_f32() / FADE;
        if k >= 1.0 || !self.motion {
            (self.t, self.fade) = (to, None);
        } else {
            self.t = from.mix(&to, k * k * (3.0 - 2.0 * k));
            self.moving = true;
        }
    }

    /// Glas und Tönung des ganzen Fensters.
    pub fn backdrop(&mut self, r: R, radius: f32) {
        let t = self.t;
        self.g.glass(r, radius);
        self.ground(r, radius, &t);
    }

    fn ground(&mut self, r: R, radius: f32, t: &Theme) {
        if t.tint == t.tint2 {
            return self.g.fill(r, radius, t.tint);
        }
        self.g.fill_slant(r, radius, t.tint, t.tint2);
        self.g.glow(r, radius, r.right() - 0.12 * r.w, r.y - 0.10 * r.h, 0.80 * r.w.max(r.h), t.glow);
        self.g.grain(r, radius);
    }

    /// Nach WM_SETTINGCHANGE: Animations- und Transparenzeinstellung neu lesen.
    pub fn settings_changed(&mut self) {
        self.motion = motion_on();
        self.g.refresh_transparency();
        let (dark, skin, accent, glass) = self.look;
        (self.t, self.fade) = (Theme::make(dark, self.g.transparent(), skin, accent, glass), None);
    }

    // ---- Eingaben ----

    pub fn event(&mut self, e: Ev) {
        match e {
            Ev::Move(x, y) => {
                (self.mx, self.my) = (x, y);
                if let Some(m) = &mut self.menu {
                    let i = m.at(x, y);
                    if i.is_some() || !m.r.contains(x, y) {
                        m.sel = i;
                    }
                } else if let Some(p) = self.pressed.filter(|&p| self.act_of(p) == Some(Act::Edit)) {
                    self.send(p, In::Drag(x));
                }
            }
            Ev::Leave => (self.mx, self.my) = (FAR, FAR),
            Ev::Down(x, y) => self.press(x, y, false),
            Ev::Double(x, y) => self.press(x, y, true),
            Ev::Up(x, y) => self.release(x, y),
            Ev::RightDown(x, y) => {
                (self.mx, self.my) = (x, y);
                self.hide_tip();
                self.capture = None;
                if self.menu.take().is_none() {
                    self.rights.push((x, y));
                }
            }
            Ev::Wheel(n) => self.wheel(n),
            Ev::Key { vk, scan, ext, down, mods } => self.key(Key { vk, scan, ext }, down, mods),
            Ev::Char(c) => self.char(c),
        }
    }

    fn act_of(&self, id: u64) -> Option<Act> {
        self.spots.iter().rev().find(|s| s.id == id).map(|s| s.act)
    }

    fn send(&mut self, id: u64, i: In) {
        self.inbox.push((id, i, self.tick));
    }

    fn blocked(blocks: &[(R, u8)], layer: u8, x: f32, y: f32) -> bool {
        blocks.iter().any(|(r, below)| layer < *below && r.contains(x, y))
    }

    /// Oberstes Element unter dem Punkt im zuletzt gezeigten Bild.
    fn topmost(&self, x: f32, y: f32) -> Option<&Spot> {
        self.spots
            .iter()
            .filter(|s| s.r.contains(x, y) && !Self::blocked(&self.blocks, s.layer, x, y))
            .enumerate()
            .max_by_key(|(i, s)| (s.layer, *i))
            .map(|(_, s)| s)
    }

    fn press(&mut self, x: f32, y: f32, double: bool) {
        (self.mx, self.my) = (x, y);
        self.press_at = (x, y);
        self.hide_tip();
        if let Some(m) = &mut self.menu {
            m.down = m.at(x, y);
            if !m.r.contains(x, y) {
                self.menu = None;
            }
            return;
        }
        let top = self.topmost(x, y).map(|s| (s.id, s.act));
        if let Some(c) = self.capture.take() {
            // Zweiter Klick auf dasselbe Feld heißt nur "doch nicht".
            if top.map(|t| t.0) == Some(c) {
                return;
            }
        }
        let triple = self.last_double.is_some_and(|(t, a, b)| {
            t.elapsed() < Duration::from_millis(450) && (a - x).abs() < 4.0 && (b - y).abs() < 4.0
        });
        self.last_double = double.then(|| (Instant::now(), x, y));
        let Some((id, act)) = top.filter(|t| t.1 != Act::Dead) else {
            self.set_focus(None, false);
            return;
        };
        self.pressed = Some(id);
        if act == Act::Edit {
            self.set_focus(Some(id), false);
            let i = match (double, triple) {
                (true, _) => In::Word(x),
                (_, true) => In::All,
                _ => In::Down(x, self.mods.shift),
            };
            self.send(id, i);
        } else if act != Act::Bar {
            self.set_focus(None, false);
            self.tab_from = Some(id);
        }
        if double {
            self.doubles.push(id);
        }
    }

    fn release(&mut self, x: f32, y: f32) {
        (self.mx, self.my) = (x, y);
        if let Some(m) = &mut self.menu {
            let i = m.at(x, y);
            let down = m.down.take();
            self.pressed = None;
            if let Some(i) = i.filter(|_| down == i) {
                self.choose(i);
            }
            return;
        }
        let Some(p) = self.pressed.take() else { return };
        if self.topmost(x, y).is_some_and(|s| s.id == p) {
            self.clicks.push((p, Some((x, y))));
        }
    }

    fn choose(&mut self, i: usize) {
        if let Some(m) = self.menu.take() {
            self.picked = Some((m.id, i, self.tick));
        }
    }

    fn wheel(&mut self, n: f32) {
        self.hide_tip();
        if let Some(m) = &mut self.menu {
            m.scroll = (m.scroll - n * ROW).clamp(0.0, m.max_scroll());
            return;
        }
        let (x, y) = (self.mx, self.my);
        let v = self
            .views
            .iter()
            .filter(|v| v.r.contains(x, y) && !Self::blocked(&self.blocks, v.layer, x, y))
            .max_by_key(|v| v.layer);
        if let Some(id) = v.map(|v| v.id) {
            self.scroll_by(id, -n * 72.0);
        }
    }

    fn key(&mut self, k: Key, down: bool, mods: Mods) {
        self.mods = mods;
        let now = Instant::now();
        let repeat = self.down.iter().any(|d| d.0 == k.vk && now - d.1 < REPEAT);
        self.down.retain(|d| d.0 != k.vk);
        if down {
            self.down.push((k.vk, now));
        }
        // Die eben eingefangene Taste wirkt erst nach dem Loslassen wieder normal.
        if self.mute == Some(k.vk) {
            if down && repeat {
                return;
            }
            self.mute = None;
            if !down {
                return;
            }
        }
        if let Some(id) = self.capture {
            self.capture_step(id, k, down, mods);
            return;
        }
        if !down {
            return;
        }
        self.hide_tip();
        if self.menu.is_some() {
            self.menu_key(k.vk);
            return;
        }
        if k.vk == VK_TAB && !mods.ctrl && !mods.alt {
            self.tab(mods.shift);
            return;
        }
        if let Some(f) = self.focus {
            match self.act_of(f) {
                Some(Act::Edit) if edit_wants(k.vk, mods) => return self.send(f, In::Key(k.vk, mods)),
                Some(Act::Arrows) if matches!(k.vk, VK_LEFT..=VK_DOWN | VK_HOME | VK_END) => {
                    return self.send(f, In::Key(k.vk, mods))
                }
                Some(Act::Press | Act::Link) if matches!(k.vk, VK_ENTER | VK_SPACE) => {
                    if !repeat {
                        self.clicks.push((f, None));
                    }
                    return;
                }
                Some(Act::Press | Act::Link | Act::Arrows) if k.vk == VK_ESC => self.set_focus(None, false),
                _ => {}
            }
        }
        self.keys.push((k.vk, mods));
    }

    fn char(&mut self, c: char) {
        if self.capture.is_some() {
            return;
        }
        if let Some(m) = &mut self.menu {
            // Anfangsbuchstabe springt zum nächsten passenden Eintrag.
            let low = c.to_lowercase().next();
            let n = m.items.len();
            let from = m.sel.map_or(0, |s| s + 1);
            let first = |i: usize| m.items[i].text.chars().next().and_then(|f| f.to_lowercase().next());
            let hit = (0..n).map(|i| (from + i) % n).find(|&i| first(i).is_some() && first(i) == low);
            if hit.is_some() {
                m.sel = hit;
                m.reveal();
            }
            return;
        }
        if let Some(f) = self.focus {
            if !c.is_control() && self.act_of(f) == Some(Act::Edit) {
                self.send(f, In::Char(c));
            }
        }
    }

    fn capture_step(&mut self, id: u64, k: Key, down: bool, mods: Mods) {
        let raw = k.vk;
        let k = sided(k);
        let modifier = matches!(k.vk, 0xA0..=0xA5 | 0x5B | 0x5C);
        if modifier && down {
            // AltGr meldet Windows als Strg plus Alt, die letzte gewinnt.
            self.cap_mod = Some(k);
            return;
        }
        // Loslassen zählt nur bei einer allein gedrückten Umschalttaste. Druck meldet Windows nur als Loslassen.
        if !down && !(modifier && self.cap_mod.is_some()) && k.vk != 0x2C {
            return;
        }
        let (k, mods) = match self.cap_mod.filter(|_| modifier) {
            Some(m) => (m, Mods::default()),
            None => (k, mods),
        };
        self.captured = Some((id, k, mods));
        self.capture = None;
        self.cap_mod = None;
        if down {
            self.mute = Some(raw);
        }
    }

    fn menu_key(&mut self, vk: u16) {
        let Some(m) = &mut self.menu else { return };
        match vk {
            VK_ESC | VK_TAB => self.menu = None,
            VK_DOWN => m.sel = m.step(m.sel, 1),
            VK_UP => m.sel = m.step(m.sel, -1),
            VK_HOME => m.sel = m.step(None, 1),
            VK_END => m.sel = m.step(None, -1),
            VK_ENTER | VK_SPACE => {
                if let Some(i) = m.sel {
                    self.choose(i);
                }
            }
            _ => {}
        }
        if let Some(m) = &mut self.menu {
            m.reveal();
        }
    }

    fn tab(&mut self, back: bool) {
        // Weggerolltes ist erreichbar, von einem Dialog Verdecktes nicht.
        let reachable = |s: &&Spot| {
            let r = s.scroll.and_then(|c| self.views.iter().find(|v| v.id == c.0)).map_or(s.full, |v| v.r);
            let covers =
                |b: &R| b.x <= r.x && b.right() >= r.right() && b.y <= r.y && b.bottom() >= r.bottom();
            !matches!(s.act, Act::Bar | Act::Dead) && !self.blocks.iter().any(|b| s.layer < b.1 && covers(&b.0))
        };
        let list: Vec<Spot> = self.spots.iter().filter(reachable).copied().collect();
        if list.is_empty() {
            return;
        }
        let at = self.focus.or(self.tab_from).and_then(|f| list.iter().position(|s| s.id == f));
        let n = list.len();
        let s = list[match (at, back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        }];
        if let Some((view, y)) = s.scroll {
            self.scroll_to(view, y - 8.0, s.full.h + 16.0);
        }
        if self.focus == Some(s.id) {
            // Einziges Element: verlassen, damit die Eingabe übernommen wird.
            return self.set_focus(None, false);
        }
        self.set_focus(Some(s.id), true);
    }

    fn set_focus(&mut self, new: Option<u64>, ring: bool) {
        self.ring = ring;
        if new == self.focus {
            return;
        }
        if let Some(old) = self.focus {
            self.send(old, In::Blur);
            self.tab_from = Some(old);
        }
        self.focus = new;
        self.blink = Instant::now();
        if let Some(f) = new {
            self.edits.remove(&f);
            self.send(f, In::Focus(ring));
        }
    }

    fn hide_tip(&mut self) {
        if let Some(t) = &mut self.tip {
            t.muted = true;
        }
        self.tip_last = None;
    }

    // ---- Bild ----

    pub fn begin(&mut self) {
        let now = Instant::now();
        let gap = (now - self.now).as_secs_f32();
        // Nach einer Ruhepause so tun, als wäre genau ein Bild vergangen, sonst springt jede Bewegung ans Ziel.
        self.dt = if self.moving && gap < 0.25 { gap.clamp(0.001, 0.05) } else { 1.0 / 60.0 };
        self.now = now;
        self.frame += 1;
        self.tick += 1;
        self.moving = false;
        self.layer = 0;
        self.off = false;
        self.next.clear();
        self.next_blocks.clear();
        self.next_views.clear();
        self.step_fade();
        self.g.begin();
    }

    /// Zeichnet Menü und Hinweise zuletzt. true: gleich noch ein Bild, es bewegt sich etwas.
    pub fn end(&mut self) -> Result<bool> {
        while !self.scroll_stack.is_empty() {
            self.scroll_end();
        }
        self.flush_ring();
        self.draw_tip();
        self.draw_menu();
        let drawn = self.g.end();

        std::mem::swap(&mut self.spots, &mut self.next);
        std::mem::swap(&mut self.views, &mut self.next_views);
        if self.blocks != self.next_blocks {
            self.moving = true;
        }
        std::mem::swap(&mut self.blocks, &mut self.next_blocks);

        self.clicks.clear();
        self.doubles.clear();
        self.rights.clear();
        self.keys.clear();
        let (tick, frame) = (self.tick, self.frame);
        // Was während dieses Bildes dazukam (etwa durch `focus`), gilt noch für das nächste.
        self.inbox.retain(|i| i.2 >= tick);
        if !self.inbox.is_empty() {
            self.moving = true;
        }
        if self.picked.as_ref().is_some_and(|p| p.2 < tick) {
            self.picked = None;
        }
        // Ein Element, das es nicht mehr gibt, kann weder Fokus noch Maus behalten.
        let gone = |id: u64| !self.spots.iter().any(|s| s.id == id);
        if self.focus.is_some_and(|f| gone(f) && !self.inbox.iter().any(|i| i.0 == f)) {
            self.focus = None;
        }
        if self.pressed.is_some_and(gone) {
            self.pressed = None;
        }
        let focus = self.focus;
        self.edits.retain(|k, _| Some(*k) == focus);
        if frame % 64 == 0 {
            self.anims.retain(|_, a| a.seen + 2 > frame);
            self.numbers.retain(|_, n| n.1 + 2 > frame);
            self.drops.retain(|_, n| *n + 2 > frame);
            if self.scrolls.len() > 64 {
                self.scrolls.retain(|k, _| self.views.iter().any(|v| v.id == *k));
            }
        }
        if self.tip.as_ref().is_some_and(|t| t.seen != frame) {
            self.tip = None;
        }
        self.tick += 1;
        drawn.map(|_| self.moving)
    }

    /// Ruhezustand: ms, bis von allein wieder ein Bild nötig wird (Einfügemarke, Hinweis, Rollbalken).
    pub fn wake_in(&self) -> Option<u32> {
        let mut best: Option<u128> = None;
        let mut add = |ms: u128| best = Some(best.map_or(ms, |b| b.min(ms)));
        if self.editing() {
            add(BLINK - self.blink.elapsed().as_millis() % BLINK);
        }
        if let Some(t) = self.tip.as_ref().filter(|t| !t.muted) {
            let e = t.since.elapsed();
            if e < TIP_AFTER {
                add((TIP_AFTER - e).as_millis());
            }
        }
        for v in &self.views {
            if let Some(s) = self.scrolls.get(&v.id).filter(|s| s.max > 0.0 && s.grab.is_none()) {
                let e = s.moved.elapsed();
                if e < BAR_REST {
                    add((BAR_REST - e).as_millis());
                }
            }
        }
        best.map(|b| b as u32 + 1)
    }

    /// Mauszeiger passend zum Element. Wie bei Apple der Pfeil, die Hand nur für reine Textlinks.
    pub fn cursor(&self) -> PCWSTR {
        let act = match self.pressed {
            Some(p) => self.act_of(p),
            None if self.menu.is_some() => None,
            None => self.topmost(self.mx, self.my).map(|s| s.act),
        };
        match act {
            Some(Act::Edit) => IDC_IBEAM,
            Some(Act::Link) => IDC_HAND,
            _ => IDC_ARROW,
        }
    }

    /// Fläche liegt über allen Ebenen unter der aktuellen (in Ebene 0 aufgerufen: über Ebene 0).
    /// Was darunter liegt, bekommt dort keine Maus.
    pub fn block(&mut self, r: R) {
        self.next_blocks.push((r, self.layer.max(1)));
    }

    pub fn layer(&mut self, n: u8) {
        self.flush_ring();
        self.layer = n;
    }

    /// Weicher Übergang zu `target`, `speed` pro Sekunde (12 gemütlich, 20 zügig). Beim ersten Mal sofort am Ziel.
    pub fn animate(&mut self, id: u64, target: f32, speed: f32) -> f32 {
        self.animate_from(id, target, target, speed)
    }

    /// Wie `animate`, beginnt aber beim ersten Erscheinen bei `start`.
    pub fn animate_from(&mut self, id: u64, start: f32, target: f32, speed: f32) -> f32 {
        let frame = self.frame;
        let a = self.anims.entry(id).or_insert(Anim { v: start, target: start, eps: 0.0, seen: frame });
        // Element war zwischendurch weg: neu anfangen statt aus dem alten Zustand heraus zu gleiten.
        if a.seen + 1 < frame {
            (a.v, a.target) = (start, start);
        }
        a.seen = frame;
        if !self.motion || self.calm {
            (a.v, a.target) = (target, target);
            return target;
        }
        if a.target != target {
            a.target = target;
            a.eps = ((target - a.v).abs() * 0.004).clamp(0.001, 0.25);
        }
        if a.v != target {
            a.v += (target - a.v) * (1.0 - (-speed * self.dt).exp());
            if (target - a.v).abs() <= a.eps {
                a.v = target;
            } else {
                self.moving = true;
            }
        }
        a.v
    }

    // ---- Treffer ----

    /// Klickbare Fläche, auch per Tab, Enter und Leertaste bedienbar.
    pub fn hit(&mut self, id: u64, r: R) -> Resp {
        self.hit_round(id, r, 12.0)
    }

    /// Wie `hit`, `radius` rundet den Fokusring.
    pub fn hit_round(&mut self, id: u64, r: R, radius: f32) -> Resp {
        let resp = self.spot(id, r, Act::Press);
        self.want_ring(id, r.inset(1.0), radius - 1.0);
        resp
    }

    fn spot(&mut self, id: u64, r: R, act: Act) -> Resp {
        let act = if self.off { Act::Dead } else { act };
        let vis = self.g.clip().map_or(r, |c| c.intersect(r));
        let scroll = self.scroll_stack.last().map(|(s, view, off)| (*s, r.y - view.y + off));
        self.next.push(Spot { id, r: vis, full: r, layer: self.layer, act, scroll });
        if self.off {
            return Resp::default();
        }
        Resp {
            hover: self.hovering(vis) && self.pressed.map_or(true, |p| p == id),
            held: self.pressed == Some(id),
            clicked: self.clicks.iter().any(|c| c.0 == id),
            double: self.doubles.contains(&id),
            right: self.rights.iter().any(|&(x, y)| self.reaches(vis, x, y)),
        }
    }

    /// Punkt liegt in r und wird nicht von etwas Höherem verdeckt.
    fn reaches(&self, r: R, x: f32, y: f32) -> bool {
        r.contains(x, y)
            && !Self::blocked(&self.blocks, self.layer, x, y)
            && !Self::blocked(&self.next_blocks, self.layer, x, y)
            && !self.spots.iter().any(|s| s.layer > self.layer && s.r.contains(x, y))
    }

    /// Maus steht in r und nichts Höheres liegt darüber. Für Flächen, die nur beim Zeigen reagieren.
    pub fn hovering(&self, r: R) -> bool {
        self.menu.is_none() && self.reaches(r, self.mx, self.my)
    }

    /// Ort des Klicks auf dieses Element, None bei Bedienung per Tastatur.
    fn click_at(&self, id: u64) -> Option<(f32, f32)> {
        self.clicks.iter().find(|c| c.0 == id).and_then(|c| c.1)
    }

    fn want_ring(&mut self, id: u64, r: R, radius: f32) {
        if self.ring && self.focus == Some(id) && self.menu.is_none() {
            self.pending_ring = Some((r, radius));
        }
    }

    fn flush_ring(&mut self) {
        if let Some((r, radius)) = self.pending_ring.take() {
            self.g.stroke(r, radius, 2.0, self.t.focus);
        }
    }

    /// Akzentfarbe als Schrift: im Dunkeln etwas heller, im Hellen etwas dunkler, damit sie lesbar bleibt.
    pub fn ink(&self, c: C) -> C {
        self.t.readable(if self.t.dark { c.mix(C::WHITE.a(c.3), 0.24) } else { c.mix(C::BLACK.a(c.3), 0.10) })
    }

    fn dim(&self, c: C) -> C {
        if self.off {
            c.fade(0.4)
        } else {
            c
        }
    }

    /// Hat dieses Element gerade den Tastaturfokus?
    pub fn focused(&self, id: u64) -> bool {
        self.focus == Some(id)
    }

    // ---- Knöpfe ----

    pub fn button(&mut self, id: u64, r: R, icon: Option<char>, label: &str, k: Kind) -> bool {
        let link = k == Kind::Quiet && icon.is_none();
        let s = self.spot(id, r, if link { Act::Link } else { Act::Press });
        let radius = 9f32.min(r.h / 2.0);
        let hover = self.animate(id ^ HOVER, if s.hover && !s.held { 1.0 } else { 0.0 }, 22.0);
        let down = s.held && s.hover;
        let t = self.t;
        let (bg, ink) = match k {
            Kind::Primary => {
                let b = t.blue.mix(C::WHITE, 0.12 * hover);
                (if down { b.mix(C::BLACK, 0.18) } else { b }, t.on_accent)
            }
            Kind::Plain => {
                let b = if t.dark { C::WHITE.a(0.11 + 0.06 * hover) } else { C::WHITE.a(0.62 + 0.28 * hover) };
                (if down { t.press } else { b }, t.text)
            }
            Kind::Quiet => (if down { t.press } else { t.hover.fade(hover) }, if link { self.ink(t.blue) } else { t.text }),
            Kind::Danger => (t.red.a(if down { 0.32 } else { 0.16 + 0.08 * hover }), self.ink(t.red)),
        };
        self.g.fill(r, radius, self.dim(bg));
        let edge = match k {
            Kind::Primary => Some((C::WHITE.a(0.38), C::WHITE.a(0.06))),
            Kind::Plain => Some((t.edge_hi.fade(0.6), t.edge_lo)),
            _ => None,
        };
        if let Some((a, b)) = edge {
            self.g.edge(r, radius, self.dim(a), self.dim(b));
        }
        self.label(r, icon, label, self.dim(ink), if k == Kind::Primary { 600 } else { 400 });
        self.want_ring(id, out(r, 2.0), radius + 2.0);
        s.clicked
    }

    /// Symbol und Text zusammen mittig.
    fn label(&mut self, r: R, icon: Option<char>, s: &str, c: C, weight: u16) {
        let room = R::new(r.x + 6.0, r.y, (r.w - 12.0).max(0.0), r.h);
        let Some(i) = icon else {
            return self.g.text(s, room, 13.0, weight, c, Al::C);
        };
        if s.is_empty() {
            return self.g.icon(i, r, 14.0, c);
        }
        let lead = 21.0;
        let total = (lead + self.g.measure(s, 13.0, weight)).min(room.w);
        let x = r.cx() - total / 2.0;
        self.g.icon(i, R::new(x, r.y, 14.0, r.h), 14.0, c);
        self.g.text(s, R::new(x + lead, r.y, total - lead + 0.5, r.h), 13.0, weight, c, Al::L);
    }

    pub fn icon_button(&mut self, id: u64, r: R, glyph: char, tip: &str) -> bool {
        let s = self.spot(id, r, Act::Press);
        let radius = 9f32.min(r.h / 2.0);
        let hover = self.animate(id ^ HOVER, if s.hover && !s.held { 1.0 } else { 0.0 }, 22.0);
        let t = self.t;
        let bg = if s.held && s.hover { t.press } else { t.hover.fade(hover) };
        self.g.fill(r, radius, bg);
        let ink = self.dim(t.text2.mix(t.text, hover));
        self.g.icon(glyph, r, if r.h >= 28.0 { 16.0 } else { 14.0 }, ink);
        let ring = self.ring && self.focus == Some(id);
        self.want_ring(id, out(r, 1.0), radius + 1.0);
        self.tip(r, s.hover || ring, tip);
        s.clicked
    }

    /// Hinweis nach kurzer Wartezeit. Jedes Bild aufrufen, solange das Element da ist.
    pub fn tip(&mut self, r: R, hover: bool, text: &str) {
        if !hover || text.is_empty() {
            return;
        }
        let mut h = DefaultHasher::new();
        (text, r.x.to_bits(), r.w.to_bits()).hash(&mut h);
        let key = h.finish();
        match &mut self.tip {
            Some(t) if t.key == key => (t.seen, t.r) = (self.frame, r),
            // Pro Bild nur einer, sonst würden sich zwei gegenseitig immer wieder neu starten.
            Some(t) if t.seen == self.frame => {}
            _ => {
                // War eben noch ein Hinweis offen, erscheint der nächste sofort.
                let warm = self.tip_last.is_some_and(|l| self.now - l < Duration::from_millis(400));
                let since = if warm { self.now.checked_sub(TIP_AFTER).unwrap_or(self.now) } else { self.now };
                self.tip = Some(Tip { key, since, r, text: text.into(), seen: self.frame, muted: false });
            }
        }
    }

    fn draw_tip(&mut self) {
        let frame = self.frame;
        let Some(t) = self.tip.as_ref().filter(|t| t.seen == frame && !t.muted && self.menu.is_none()) else { return };
        if self.now - t.since < TIP_AFTER {
            return;
        }
        let (key, r, text) = (t.key, t.r, t.text.clone());
        self.tip_last = Some(self.now);
        let a = self.animate_from(key ^ TIPFADE, 0.0, 1.0, 20.0);
        let (vw, vh) = self.g.size();
        let line = self.g.measure(&text, 12.0, 400);
        let wide = line.min(260.0f32.min(vw - 40.0));
        let h = if line > wide { self.g.para_height(&text, wide + 1.0, 12.0, 400) } else { 16.0 };
        let (w, h) = ((wide + 18.0).ceil(), (h + 10.0).ceil());
        let x = (r.cx() - w / 2.0).clamp(6.0, (vw - w - 6.0).max(6.0));
        let below = r.bottom() + 7.0;
        let y = if below + h > vh - 6.0 { r.y - 7.0 - h } else { below };
        let b = R::new(self.g.px(x), self.g.px(y), w, h);
        self.floating(b, 8.0, a, 10.0);
        let c = self.t.text.fade(a);
        if line > wide {
            self.g.para(&text, R::new(b.x + 9.0, b.y + 4.0, wide + 1.0, h), 12.0, 400, c, Al::L);
        } else {
            self.g.text(&text, b, 12.0, 400, c, Al::C);
        }
    }

    /// Schwebende Glasfläche für Menüs, Hinweise und Dialoge. `a` blendet ein, `depth` ist die Weite des Schattens.
    pub fn floating(&mut self, r: R, radius: f32, a: f32, depth: f32) {
        let t = self.t;
        self.g.shadow(r, radius, depth, depth * 0.45, C::BLACK.a(if t.dark { 0.45 } else { 0.22 } * a));
        self.g.frost_in(r, radius, 15.0, t.menu, a);
        if !t.dark {
            let line = self.g.hair();
            self.g.stroke(out(r, line), radius + line, line, C::BLACK.a(0.10 * a));
        }
        self.g.edge(r, radius, t.edge_hi.fade(a), t.edge_lo.fade(a));
    }

    // ---- Auswahl ----

    pub fn segmented(&mut self, id: u64, r: R, items: &[&str], sel: &mut usize) -> bool {
        let n = items.len().max(1);
        let s = self.spot(id, r, Act::Arrows);
        let t = self.t;
        let radius = 9f32.min(r.h / 2.0);
        let inner = r.inset(2.0);
        let w = inner.w / n as f32;
        let at = |x: f32| (((x - inner.x) / w).floor().max(0.0) as usize).min(n - 1);
        let old = *sel;
        if let Some((x, _)) = self.click_at(id).filter(|_| s.clicked) {
            if at(x) == at(self.press_at.0) {
                *sel = at(x);
            }
        }
        for i in self.take_inbox(id) {
            match i {
                In::Key(VK_LEFT | VK_UP, _) => *sel = sel.saturating_sub(1),
                In::Key(VK_RIGHT | VK_DOWN, _) => *sel = (*sel + 1).min(n - 1),
                In::Key(VK_HOME, _) => *sel = 0,
                In::Key(VK_END, _) => *sel = n - 1,
                _ => {}
            }
        }
        *sel = (*sel).min(n - 1);

        self.g.fill(r, radius, self.dim(t.field));
        if t.strong {
            self.g.edge(r, radius, self.dim(t.edge_hi), self.dim(t.edge_lo));
        }
        let x = self.animate(id ^ SLIDE, *sel as f32, 20.0);
        let thumb = R::new(inner.x + x * w, inner.y, w, inner.h);
        let rad = radius - 2.0;
        // Trennstriche nur dort, wo der Daumen nicht liegt.
        for i in 1..n {
            let d = (x + 0.5 - i as f32).abs();
            let line = self.dim(t.text.fade(0.14 * ((d - 0.5) * 3.0).clamp(0.0, 1.0)));
            let lx = self.g.px(inner.x + i as f32 * w);
            self.g.fill(R::new(lx, r.cy() - 7.0, self.g.hair(), 14.0), 0.0, line);
        }
        self.g.shadow(thumb, rad, 2.0, 1.0, C::BLACK.a(if t.dark { 0.30 } else { 0.20 }));
        self.g.fill(thumb, rad, self.dim(C::WHITE.a(if t.dark { 0.22 } else { 0.96 })));
        if t.strong {
            self.g.edge(thumb, rad, self.dim(t.text), self.dim(t.text));
        } else if t.dark {
            self.g.edge(thumb, rad, C::WHITE.a(0.20), C::WHITE.a(0.04));
        }
        let hot = s.hover.then(|| at(self.mx));
        // In manchen Sprachen sind die Wörter länger, dann wird die Schrift für alle etwas kleiner.
        let widest = items.iter().map(|s| self.g.measure(s, 12.0, 600)).fold(1.0, f32::max);
        let size = 12.0 * ((w - 6.0) / widest).clamp(0.8, 1.0);
        for (i, item) in items.iter().enumerate() {
            let near = (1.0 - (x - i as f32).abs()).clamp(0.0, 1.0);
            let c = if hot == Some(i) { t.text } else { t.text2.mix(t.text, near) };
            let cell = R::new(inner.x + i as f32 * w + 3.0, r.y, w - 6.0, r.h);
            self.g.text(item, cell, size, if i == *sel { 600 } else { 400 }, self.dim(c), Al::C);
        }
        self.want_ring(id, out(r, 2.0), radius + 2.0);
        *sel != old
    }

    /// Schalter wie auf dem iPhone, sitzt rechts in r. Ganz r ist klickbar.
    pub fn toggle(&mut self, id: u64, r: R, v: &mut bool) -> bool {
        let s = self.spot(id, r, Act::Press);
        // Zwei Klicks zwischen zwei Bildern heben sich auf.
        let clicks = self.clicks.iter().filter(|c| c.0 == id && !self.off).count();
        if clicks % 2 == 1 {
            *v = !*v;
        }
        let h = r.h.min(22.0);
        let w = (h * 1.7).round();
        let b = R::new(self.g.px(r.right() - w), self.g.px(r.cy() - h / 2.0), w, h);
        let t = self.t;
        let on = self.animate(id ^ SLIDE, if *v { 1.0 } else { 0.0 }, 18.0);
        let fat = self.animate(id ^ HOVER, if s.held { 1.0 } else { 0.0 }, 24.0);
        let rest = if t.dark { C::WHITE.a(0.18) } else { C::BLACK.a(0.14) };
        self.g.fill(b, h / 2.0, self.dim(rest.mix(t.on, on)));
        if t.strong {
            self.g.edge(b, h / 2.0, self.dim(t.edge_hi), self.dim(t.edge_lo));
        }
        // Der Griff wird beim Drücken etwas breiter.
        let kh = h - 4.0;
        let kw = kh + 3.0 * fat;
        let knob = R::new(b.x + 2.0 + on * (w - 4.0 - kw), b.y + 2.0, kw, kh);
        self.g.shadow(R::new(knob.x, knob.y, kh, kh), kh / 2.0, 2.0, 1.0, C::BLACK.a(0.28));
        self.g.fill(knob, kh / 2.0, C::WHITE.a(if self.off { 0.55 } else { 1.0 }));
        self.want_ring(id, out(b, 2.0), h / 2.0 + 2.0);
        clicks % 2 == 1
    }

    /// Breite, die alle Farbpunkte nebeneinander brauchen.
    pub const SWATCHES_W: f32 = Accent::ALL.len() as f32 * 28.0;

    /// Farbpunkte für den Akzent, linksbündig in r. `names` in der Reihenfolge von `Accent::ALL`, als Hinweis beim Zeigen.
    pub fn swatches(&mut self, id: u64, r: R, names: &[&str], sel: &mut Accent) -> bool {
        let n = Accent::ALL.len();
        let step = (r.w / n as f32).min(28.0);
        let r = R::new(r.x, r.y, step * n as f32, r.h);
        let s = self.spot(id, r, Act::Arrows);
        let at = |x: f32| (((x - r.x) / step).floor().max(0.0) as usize).min(n - 1);
        let old = Accent::ALL.iter().position(|a| a == sel).unwrap_or(0);
        let mut i = old;
        if let Some((x, _)) = self.click_at(id).filter(|_| s.clicked) {
            if at(x) == at(self.press_at.0) {
                i = at(x);
            }
        }
        i = self.arrows(id, i, n, n);
        *sel = Accent::ALL[i];

        let t = self.t;
        let (dark, skin, ..) = self.look;
        let hot = s.hover.then(|| at(self.mx));
        for (k, accent) in Accent::ALL.into_iter().enumerate() {
            let c = Theme::make(dark, true, skin, accent, 0);
            let (cx, cy) = (self.g.px(r.x + (k as f32 + 0.5) * step), self.g.px(r.cy()));
            let on = self.animate(id ^ SLIDE ^ k as u64, if k == i { 1.0 } else { 0.0 }, 20.0);
            let near = self.animate(id ^ HOVER ^ k as u64, if hot != Some(k) { 0.0 } else if s.held { -1.0 } else { 1.0 }, 22.0);
            let rad = 8.5 + 0.8 * near * (1.0 - on);
            self.g.circle(cx, cy, rad, self.dim(c.blue));
            if accent == Accent::Auto {
                // Farbe und Grundton der Farbwelt.
                self.g.half_disc(cx, cy, rad, self.dim(c.tint2.a(1.0).mix(t.text.a(1.0), 0.10)));
            }
            // Feine Kante, damit auch Gelb auf hellem und Grau auf dunklem Grund eine klare Form hat.
            let line = self.dim(if t.strong { t.edge_hi } else if t.dark { C::WHITE.a(0.22) } else { C::BLACK.a(0.14) });
            self.g.ring(cx, cy, rad - 0.4, 0.8, line);
            if on > 0.0 {
                self.g.ring(cx, cy, 12.4 - 1.4 * (1.0 - on), 2.0, self.dim(c.focus.fade(on)));
            }
            self.tip(R::new(cx - 12.0, cy - 12.0, 24.0, 24.0), hot == Some(k), names.get(k).copied().unwrap_or(""));
        }
        self.want_ring(id, R::new(r.x - 3.0, r.cy() - 17.0, r.w + 6.0, 34.0), 17.0);
        i != old
    }

    /// Pfeiltasten, Pos1 und Ende für eine Auswahl aus n Dingen in Reihen zu `cols`.
    fn arrows(&mut self, id: u64, mut i: usize, n: usize, cols: usize) -> usize {
        // In einer einzelnen Reihe wirken hoch und runter wie links und rechts.
        let row = if cols < n { cols } else { 1 };
        for e in self.take_inbox(id) {
            let to = match e {
                In::Key(VK_LEFT, _) => i.checked_sub(1),
                In::Key(VK_RIGHT, _) => Some(i + 1),
                In::Key(VK_UP, _) => i.checked_sub(row),
                In::Key(VK_DOWN, _) => Some(i + row),
                In::Key(VK_HOME, _) => Some(0),
                In::Key(VK_END, _) => Some(n - 1),
                _ => None,
            };
            i = to.filter(|&k| k < n).unwrap_or(i);
        }
        i
    }

    /// Spalten und Breite der Kärtchen: so viele, dass die Reihen gleich voll werden.
    fn skin_cols(w: f32) -> (usize, f32) {
        let fit = |c: usize| (w - (c - 1) as f32 * CARD_GAP) / c as f32;
        let cols = [8, 4, 2].into_iter().find(|&c| fit(c) >= 104.0).unwrap_or(1);
        (cols, fit(cols).max(1.0))
    }

    /// Höhe von `skins` bei dieser Breite.
    pub fn skins_height(w: f32) -> f32 {
        let rows = Skin::ALL.len().div_ceil(Self::skin_cols(w).0) as f32;
        rows * (CARD_H + CARD_NAME) + (rows - 1.0) * CARD_GAP
    }

    /// Farbwelten als Kärtchen, brechen bei wenig Breite um. `names` in der Reihenfolge von `Skin::ALL`.
    pub fn skins(&mut self, id: u64, r: R, names: &[&str], sel: &mut Skin) -> bool {
        let n = Skin::ALL.len();
        let (cols, w) = Self::skin_cols(r.w);
        let r = R::new(r.x, r.y, r.w, Self::skins_height(r.w));
        let s = self.spot(id, r, Act::Arrows);
        let cell = |k: usize| {
            let (cx, cy) = ((k % cols) as f32, (k / cols) as f32);
            R::new(r.x + cx * (w + CARD_GAP), r.y + cy * (CARD_H + CARD_NAME + CARD_GAP), w, CARD_H + CARD_NAME)
        };
        let at = |x: f32, y: f32| (0..n).find(|&k| cell(k).contains(x, y));
        let old = Skin::ALL.iter().position(|a| a == sel).unwrap_or(0);
        let mut i = old;
        if let Some((x, y)) = self.click_at(id).filter(|_| s.clicked) {
            if at(x, y) == at(self.press_at.0, self.press_at.1) {
                i = at(x, y).unwrap_or(i);
            }
        }
        i = self.arrows(id, i, n, cols);
        *sel = Skin::ALL[i];

        let t = self.t;
        let hot = if s.hover { at(self.mx, self.my) } else { None };
        for (k, skin) in Skin::ALL.into_iter().enumerate() {
            let all = cell(k);
            let on = self.animate(id ^ SLIDE ^ k as u64, if k == i { 1.0 } else { 0.0 }, 20.0);
            let near = self.animate(id ^ HOVER ^ k as u64, if hot == Some(k) { 1.0 } else { 0.0 }, 22.0);
            let mut card = R::new(self.g.px(all.x), self.g.px(all.y), all.w, CARD_H);
            if s.held && hot == Some(k) {
                card = card.inset(1.0);
            }
            self.skin_card(card, skin);
            if near > 0.0 && on < 1.0 {
                self.g.stroke(out(card, 1.0), CARD_R + 1.0, 1.0, self.dim(t.text.fade(0.45 * near * (1.0 - on))));
            }
            if on > 0.0 {
                self.g.stroke(out(card, 4.0), CARD_R + 4.0, 2.0, self.dim(t.focus.fade(on)));
            }
            let ink = self.dim(t.text2.mix(t.text, on.max(near)));
            let name = R::new(all.x, all.y + CARD_H + 8.0, all.w, CARD_NAME - 8.0);
            self.g.text(names.get(k).copied().unwrap_or(""), name, 12.0, if k == i { 600 } else { 400 }, ink, Al::C);
        }
        let r = cell(i);
        self.want_ring(id, out(R::new(self.g.px(r.x), self.g.px(r.y), r.w, CARD_H), 8.0), CARD_R + 8.0);
        i != old
    }

    /// Fenster im Kleinen: Seitenleiste, zwei Zeilen, Knopf im Akzent. Darunter ein Stück Schreibtisch.
    fn skin_card(&mut self, r: R, skin: Skin) {
        let (dark, _, accent, glass) = self.look;
        let t = Theme::make(dark, self.g.transparent(), skin, accent, glass);
        if self.off {
            self.g.push_opacity(r, 0.4);
        }
        self.g.shadow(r, CARD_R, 3.0, 1.5, C::BLACK.a(if self.t.dark { 0.34 } else { 0.16 }));
        self.g.fill_slant(r, CARD_R, C::hex(0x4F7FE0), C::hex(0xC2708E));
        self.g.glow(r, CARD_R, r.x + 0.10 * r.w, r.bottom(), 0.5 * r.w, C::hex(0x3FB6A8));
        self.g.glow(r, CARD_R, r.right(), r.y, 0.5 * r.w, C::hex(0xF0B070));
        self.ground(r, CARD_R, &t);
        let mut body = r.inset(6.0);
        let side = body.cut_left((body.w * 0.30).round());
        self.g.fill(side, 7.0, t.panel);
        self.g.edge(side, 7.0, t.edge_hi, t.edge_lo);
        for (k, w) in [0.62, 0.44].into_iter().enumerate() {
            let line = R::new(side.x + 7.0, side.y + 9.0 + k as f32 * 9.0, (side.w - 14.0) * w / 0.62, 3.0);
            self.g.fill(line, 1.5, t.text2.fade(0.8));
        }
        body.cut_left(8.0);
        for k in 0..2 {
            let row = R::new(body.x, body.y + 3.0 + k as f32 * 19.0, body.w - 1.0, 17.0);
            if k == 0 {
                self.g.fill(row, 5.0, t.blue.a(if t.dark { 0.34 } else { 0.22 }));
            }
            let tile = R::new(row.x + 4.0, row.cy() - 4.5, 9.0, 9.0);
            self.g.fill(tile, 2.5, if k == 0 { t.blue } else { t.gray });
            self.g.fill(R::new(tile.right() + 6.0, row.cy() - 1.5, (row.w - 24.0) * [0.72, 0.5][k], 3.0), 1.5, t.text.fade([1.0, 0.75][k]));
        }
        let dock = R::new(body.x, r.bottom() - 21.0, body.w - 1.0, 14.0);
        self.g.fill(dock, 7.0, t.menu.a(0.75));
        self.g.edge(dock, 7.0, t.edge_hi, t.edge_lo);
        self.g.circle(dock.x + 8.0, dock.cy(), 3.6, t.red);
        self.g.circle(dock.x + 18.0, dock.cy(), 3.6, t.blue);
        self.g.edge(r, CARD_R, t.edge_hi, t.edge_lo);
        if self.off {
            self.g.pop_opacity();
        }
    }

    pub fn slider(&mut self, id: u64, r: R, v: &mut f32, min: f32, max: f32) -> bool {
        let s = self.spot(id, r, Act::Arrows);
        let (rad, old) = (8.0, *v);
        let (x0, x1) = (r.x + rad, r.right() - rad);
        let span = (max - min).max(f32::EPSILON);
        if let Some((x, _)) = self.click_at(id).or(s.held.then_some((self.mx, 0.0))) {
            *v = min + ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0) * span;
        }
        for i in self.take_inbox(id) {
            let step = |m: Mods| span * if m.shift { 0.1 } else { 0.01 };
            match i {
                In::Key(VK_LEFT | VK_DOWN, m) => *v -= step(m),
                In::Key(VK_RIGHT | VK_UP, m) => *v += step(m),
                In::Key(VK_HOME, _) => *v = min,
                In::Key(VK_END, _) => *v = max,
                _ => {}
            }
        }
        *v = v.max(min).min(max);
        let t = self.t;
        let x = x0 + (x1 - x0) * (*v - min) / span;
        let track = R::new(r.x, r.cy() - 2.0, r.w, 4.0);
        let rail = if t.strong { t.text.a(0.45) } else if t.dark { C::WHITE.a(0.18) } else { C::BLACK.a(0.13) };
        self.g.fill(track, 2.0, self.dim(rail));
        self.g.fill(R::new(track.x, track.y, x - track.x, 4.0), 2.0, self.dim(t.blue));
        let grow = self.animate(id ^ HOVER, if s.held { 1.0 } else { 0.0 }, 24.0);
        let knob = R::new(self.g.px(x - rad), self.g.px(r.cy() - rad), 2.0 * rad, 2.0 * rad);
        self.g.shadow(knob, rad, 2.0, 1.0, C::BLACK.a(0.30));
        let c = if self.off { C::hex(0xB4B4B8) } else { C::WHITE };
        self.g.circle(knob.cx(), knob.cy(), rad + 0.8 * grow, c);
        self.want_ring(id, out(knob, 3.0), rad + 3.0);
        *v != old
    }

    pub fn dropdown(&mut self, id: u64, r: R, items: &[&str], sel: &mut usize) -> bool {
        let s = self.spot(id, r, Act::Press);
        let t = self.t;
        let radius = 9f32.min(r.h / 2.0);
        let hover = self.animate(id ^ HOVER, if s.hover { 1.0 } else { 0.0 }, 22.0);
        let open = self.menu.as_ref().is_some_and(|m| m.id == id);
        let bg = if open || s.held { t.press } else { t.field.mix(t.hover, hover) };
        self.g.fill(r, radius, self.dim(bg));
        self.g.edge(r, radius, self.dim(t.edge_lo), self.dim(t.edge_lo.fade(0.6)));
        let text = R::new(r.x + 10.0, r.y, (r.w - 32.0).max(0.0), r.h);
        self.g.text(items.get(*sel).copied().unwrap_or(""), text, 13.0, 400, self.dim(t.text), Al::L);
        // Doppelpfeil
        let (cx, cy) = (self.g.px(r.right() - 13.0), self.g.px(r.cy()));
        let c = self.dim(t.text2);
        for d in [-1.0, 1.0] {
            self.g.line(cx - 3.0, cy + d * 2.5, cx, cy + d * 5.5, 1.4, c);
            self.g.line(cx, cy + d * 5.5, cx + 3.0, cy + d * 2.5, 1.4, c);
        }
        self.want_ring(id, out(r, 2.0), radius + 2.0);
        self.drops.insert(id, self.frame);
        if s.clicked {
            let list = items.iter().enumerate();
            let list = list.map(|(i, x)| Item { checked: i == *sel, ..Item::new('\0', x) }).collect();
            self.show_menu(id, r, r.w, list);
            if let Some(m) = &mut self.menu {
                m.sel = Some(*sel).filter(|&i| i < m.items.len());
                m.reveal();
            }
        }
        match self.take_menu(id) {
            Some(i) if i != *sel && i < items.len() => {
                *sel = i;
                true
            }
            _ => false,
        }
    }

    // ---- Menü ----

    /// Öffnet ein Menü mit der linken oberen Ecke bei x, y und hält es im Fenster.
    pub fn open_menu(&mut self, id: u64, x: f32, y: f32, items: Vec<Item>) {
        self.show_menu(id, R::new(x, y, 0.0, 0.0), 0.0, items);
    }

    /// Menü klappt unter `anchor` auf, bei Platzmangel darüber. Mindestens `min_w` breit.
    pub fn show_menu(&mut self, id: u64, anchor: R, min_w: f32, items: Vec<Item>) {
        if items.iter().all(|i| i.text.is_empty()) {
            return;
        }
        let lead = menu_lead(&items);
        let mut w: f32 = 150.0f32.max(min_w);
        for i in &items {
            w = w.max(self.g.measure(&i.text, 13.0, 400) + lead + 2.0 * PAD + 22.0);
        }
        let (vw, vh) = self.g.size();
        let w = w.ceil().min(vw - 16.0);
        let content = items.iter().map(Item::height).sum::<f32>() + 2.0 * PAD;
        let h = content.min(vh - 16.0);
        let x = anchor.x.clamp(8.0, (vw - w - 8.0).max(8.0));
        let gap = if anchor.h > 0.0 { 4.0 } else { 0.0 };
        let mut y = anchor.bottom() + gap;
        if y + h > vh - 8.0 {
            let above = anchor.y - gap - h;
            y = if anchor.h > 0.0 && above >= 8.0 { above } else { vh - 8.0 - h };
        }
        let r = R::new(self.g.px(x), self.g.px(y.max(8.0)), w, h);
        self.pressed = None;
        self.hide_tip();
        self.menu =
            Some(Menu { id, items, r, sel: None, down: None, scroll: 0.0, content, born: Instant::now() });
    }

    /// Gewählter Eintrag, genau einmal nach der Auswahl.
    pub fn take_menu(&mut self, id: u64) -> Option<usize> {
        self.picked.take_if(|p| p.0 == id).map(|p| p.1)
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    fn draw_menu(&mut self) {
        let Some(m) = self.menu.take() else { return };
        // Gehört zu einer Auswahlliste, die nicht mehr da ist.
        if self.drops.get(&m.id).is_some_and(|f| *f != self.frame) {
            return;
        }
        let e = m.born.elapsed().as_secs_f32() / 0.13;
        let a = if self.motion && !self.calm && e < 1.0 {
            self.moving = true;
            1.0 - (1.0 - e).powi(3)
        } else {
            1.0
        };
        let t = self.t;
        self.floating(m.r, 11.0, a, 18.0);
        self.g.push_opacity(m.r, a);
        self.g.push_clip(m.r);
        let lead = menu_lead(&m.items);
        let checks = m.items.iter().any(|i| i.checked);
        for (i, item) in m.items.iter().enumerate() {
            let r = m.row(i);
            if item.text.is_empty() {
                let line = R::new(r.x + 8.0, r.cy(), r.w - 16.0, self.g.hair());
                self.g.fill(line, 0.0, t.text.a(0.12));
                continue;
            }
            let hot = m.sel == Some(i);
            let ink = match (hot, item.danger) {
                (true, true) => t.on_color,
                (true, _) => t.on_accent,
                (_, true) => self.ink(t.red),
                _ => t.text,
            };
            if hot {
                self.g.fill(r, 7.0, if item.danger { t.red } else { t.blue });
            }
            let mut x = r.x + 9.0;
            if checks {
                if item.checked {
                    self.g.icon(sym::CHECK, R::new(x - 1.0, r.y, 12.0, r.h), 12.0, ink);
                }
                x += 18.0;
            }
            if item.icon != '\0' {
                let c = if hot || item.danger { ink } else { t.text2 };
                self.g.icon(item.icon, R::new(x, r.y, 14.0, r.h), 14.0, c);
            }
            let x = r.x + 9.0 + lead;
            self.g.text(&item.text, R::new(x, r.y, r.right() - 8.0 - x, r.h), 13.0, 400, ink, Al::L);
        }
        self.g.pop_clip();
        self.g.pop_opacity();
        self.menu = Some(m);
    }

    // ---- Rollen ----

    /// Beginnt einen Rollbereich und liefert, wie weit gerollt ist (>= 0).
    /// Inhalt also bei `r.y + y - versatz` zeichnen.
    pub fn scroll_begin(&mut self, id: u64, r: R, content_h: f32) -> f32 {
        let max = (content_h - r.h).max(0.0);
        let (top, bottom) = self.uncovered(r);
        let s = self.scrolls.entry(id).or_insert_with(|| Scroll::new(self.now));
        s.max = max;
        if let Some((y, h)) = s.want.take() {
            if y - s.target < top - r.y {
                s.target = y - (top - r.y);
            } else if y + h - s.target > bottom - r.y {
                s.target = y + h - (bottom - r.y);
            }
        }
        let before = s.y;
        s.target = s.target.clamp(0.0, max);
        // Beim Ziehen am Balken und ohne Animationen direkt folgen.
        if !self.motion || self.calm || s.grab.is_some() || (s.target - s.y).abs() < 0.3 {
            s.y = s.target;
        } else {
            s.y += (s.target - s.y) * (1.0 - (-20.0 * self.dt).exp());
            self.moving = true;
        }
        if (s.y - before).abs() > 0.01 {
            s.moved = self.now;
        }
        let off = self.g.px(s.y);
        self.flush_ring();
        self.g.push_clip(r);
        self.next_views.push(View { id, r, layer: self.layer });
        self.scroll_stack.push((id, r, off));
        off
    }

    /// Teil von r, der nicht unter Kopfzeile oder Dock liegt.
    fn uncovered(&self, r: R) -> (f32, f32) {
        let (mut top, mut bottom) = (r.y, r.bottom());
        for (b, below) in &self.blocks {
            if self.layer < *below && b.x < r.right() && b.right() > r.x && b.h < r.h {
                if b.cy() > r.cy() {
                    bottom = bottom.min(b.y);
                } else {
                    top = top.max(b.bottom());
                }
            }
        }
        (top, bottom.max(top + 1.0))
    }

    pub fn scroll_end(&mut self) {
        let Some((id, r, off)) = self.scroll_stack.pop() else { return };
        self.flush_ring();
        let (max, moved) = self.scrolls.get(&id).map_or((0.0, self.now), |s| (s.max, s.moved));
        if max > 0.0 {
            let (top, bottom) = self.uncovered(r);
            let bar = id ^ BAR;
            let lane = R::new(r.right() - 11.0, top + 3.0, 11.0, (bottom - top - 6.0).max(1.0));
            let len = (lane.h * r.h / (r.h + max)).max(28.0).min(lane.h);
            let travel = (lane.h - len).max(1.0);
            let y = lane.y + travel * off / max;
            let s = self.spot(bar, lane, Act::Bar);
            let (my, press_y) = (self.my, self.press_at.1);
            if let Some(sc) = self.scrolls.get_mut(&id) {
                if s.held {
                    let (gy, start) = *sc.grab.get_or_insert_with(|| {
                        // Neben den Griff geklickt: Griff springt mittig zur Maus.
                        let on = press_y >= y && press_y < y + len;
                        (press_y, if on { off } else { (press_y - len / 2.0 - lane.y) / travel * max })
                    });
                    let t = (start + (my - gy) / travel * max).clamp(0.0, max);
                    if sc.target != t {
                        sc.target = t;
                        self.moving = true;
                    }
                    sc.moved = self.now;
                } else {
                    sc.grab = None;
                }
            }
            let show = s.held || s.hover || self.now - moved < BAR_REST;
            let a = self.animate(bar ^ SLIDE, if show { 1.0 } else { 0.0 }, 10.0);
            let fat = self.animate(bar ^ HOVER, if s.held || s.hover { 1.0 } else { 0.0 }, 18.0);
            let w = 4.0 + 2.0 * fat;
            let c = self.t.text.a((0.30 + 0.12 * fat) * a);
            self.g.fill(R::new(r.right() - 3.0 - w, y, w, len), w / 2.0, c);
        }
        self.g.pop_clip();
    }

    /// Sorgt dafür, dass der Bereich y..y+h (Koordinaten im Inhalt) sichtbar wird, auch oberhalb des Docks.
    pub fn scroll_to(&mut self, id: u64, y: f32, h: f32) {
        let now = self.now;
        self.scrolls.entry(id).or_insert_with(|| Scroll::new(now)).want = Some((y, h));
        self.moving = true;
    }

    /// Um dy weiterrollen, etwa wenn beim Ziehen der Rand erreicht ist.
    pub fn scroll_by(&mut self, id: u64, dy: f32) {
        if let Some(s) = self.scrolls.get_mut(&id) {
            s.target = (s.target + dy).clamp(0.0, s.max);
            self.moving = true;
        }
    }

    /// Ganz nach oben springen, etwa nach dem Wechsel des Inhalts.
    pub fn scroll_reset(&mut self, id: u64) {
        self.scrolls.remove(&id);
    }

    // ---- Tastatur ----

    /// Taste gedrückt (auch Wiederholung). Nur wenn kein Textfeld aktiv ist.
    pub fn key_pressed(&mut self, vk: u16) -> bool {
        if self.editing() {
            return false;
        }
        let i = self.keys.iter().position(|k| k.0 == vk);
        i.map(|i| self.keys.remove(i)).is_some()
    }

    /// Tastenkürzel mit genau diesen Zusatztasten, wirkt auch neben einem aktiven Textfeld.
    /// Kürzel vor `key_pressed` derselben Taste abfragen.
    pub fn shortcut(&mut self, vk: u16, mods: Mods) -> bool {
        let i = self.keys.iter().position(|k| *k == (vk, mods));
        i.map(|i| self.keys.remove(i)).is_some()
    }

    pub fn editing(&self) -> bool {
        self.focus.is_some_and(|f| self.act_of(f) == Some(Act::Edit))
    }

    pub fn blur(&mut self) {
        self.set_focus(None, false);
    }

    /// Fokus setzen, Textfelder markieren dabei alles.
    pub fn focus(&mut self, id: u64) {
        self.set_focus(None, false);
        self.set_focus(Some(id), true);
        self.ring = false;
        self.moving = true;
    }

    /// Nächste gedrückte Taste einfangen statt sie wirken zu lassen, auch Esc. Ein Mausklick bricht ab.
    pub fn capture_key(&mut self, id: u64) {
        self.set_focus(None, false);
        self.capture = Some(id);
        self.captured = None;
        self.cap_mod = None;
    }

    pub fn capturing(&self) -> Option<u64> {
        self.capture
    }

    pub fn take_key(&mut self, id: u64) -> Option<(Key, Mods)> {
        self.captured.take_if(|c| c.0 == id).map(|c| (c.1, c.2))
    }

    fn take_inbox(&mut self, id: u64) -> Vec<In> {
        let mut out = vec![];
        self.inbox.retain(|(i, e, _)| {
            if *i == id {
                out.push(*e);
            }
            *i != id
        });
        out
    }

    // ---- Textfelder ----

    pub fn field(&mut self, id: u64, r: R, v: &mut String, hint: &str) -> bool {
        self.spot(id, r, Act::Edit);
        self.field_box(id, r, 1.0);
        let tr = R::new(r.x + 9.0, r.y, (r.w - 18.0).max(8.0), r.h);
        let changed = self.edit(id, tr, v, 13.0, 400, None).0;
        if v.is_empty() {
            self.g.text(hint, tr, 13.0, 400, self.dim(self.t.text3), Al::L);
        }
        changed
    }

    /// Überschrift, die sich bearbeiten lässt. Der Kasten erscheint erst beim Zeigen, der Text beginnt bei r.x + 8.
    pub fn title_field(&mut self, id: u64, r: R, v: &mut String, size: f32) -> bool {
        let s = self.spot(id, r, Act::Edit);
        let on = s.hover || self.focus == Some(id);
        let a = self.animate(id ^ HOVER, if on { 1.0 } else { 0.0 }, 20.0);
        self.field_box(id, r, a);
        self.edit(id, R::new(r.x + 8.0, r.y, (r.w - 16.0).max(8.0), r.h), v, size, 600, None).0
    }

    fn field_box(&mut self, id: u64, r: R, a: f32) {
        let t = self.t;
        self.g.fill(r, 9.0, self.dim(t.field.fade(a)));
        if self.focus == Some(id) {
            self.g.stroke(out(r, 2.0), 11.0, 2.0, t.focus.a(0.35));
            self.g.stroke(r, 9.0, 1.5, t.focus);
        } else {
            self.g.edge(r, 9.0, self.dim(t.edge_lo.fade(a * 0.6)), self.dim(t.edge_lo.fade(a)));
        }
    }

    /// Zahl mit Komma. Werte im erlaubten Bereich gelten sofort, begrenzt wird erst beim Verlassen.
    /// `id` sollte sich ändern, wenn das Feld einen anderen Wert zeigt (etwa den nächsten Schritt).
    #[allow(clippy::too_many_arguments)]
    pub fn number(&mut self, id: u64, r: R, v: &mut f64, min: f64, max: f64, step: f64, unit: &str) -> bool {
        self.spot(id, r, Act::Edit);
        self.field_box(id, r, 1.0);
        let before = *v;
        // Das Feld zeigt plötzlich einen anderen Wert, gehört also zu etwas anderem: Getipptes verwerfen.
        if self.edits.contains_key(&id) && self.numbers.get(&id).is_some_and(|n| n.0 != *v) {
            self.inbox.retain(|i| i.0 != id);
            self.edits.remove(&id);
        }
        let mut text = self.edits.get(&id).and_then(|e| e.buf.clone()).unwrap_or_else(|| format_number(*v));
        let unit_w = if unit.is_empty() { 0.0 } else { self.g.measure(unit, 12.0, 400) + 5.0 };
        let tr = R::new(r.x + 9.0, r.y, (r.w - 18.0 - unit_w).max(8.0), r.h);
        let (_, leave, steps) = self.edit(id, tr, &mut text, 13.0, 400, Some(min < 0.0));
        // Unverändert gelassener Text soll gerundete Nachkommastellen nicht festschreiben.
        let typed = parse_number(&text).filter(|_| text != format_number(*v));
        if steps != 0 {
            let n = typed.unwrap_or(*v) + step * steps as f64;
            *v = ((n * 1e6).round() / 1e6).max(min).min(max);
            text = format_number(*v);
        } else if leave.is_some() {
            if let Some(n) = typed {
                *v = n.max(min).min(max);
            }
        } else if let Some(n) = typed.filter(|n| *n >= min && *n <= max && self.edits.contains_key(&id)) {
            *v = n;
        }
        match self.edits.get_mut(&id) {
            Some(e) => {
                if steps != 0 {
                    (e.anchor, e.caret) = (0, text.len());
                }
                e.buf = Some(text.clone());
            }
            None => text = format_number(*v),
        }
        self.numbers.insert(id, (*v, self.frame));
        if unit_w > 0.0 {
            let w = self.g.measure(&text, 13.0, 400).min(tr.w);
            let at = R::new(tr.x + w + 4.0, r.y, unit_w + 4.0, r.h);
            self.g.text(unit, at, 12.0, 400, self.dim(self.t.text2), Al::L);
        }
        *v != before
    }

    /// Bearbeitet und zeichnet eine Textzeile. Liefert (geändert, verlassen, Schritte hoch/runter).
    /// `num`: Zahlenfeld, Some(true) erlaubt ein Minus.
    fn edit(
        &mut self,
        id: u64,
        tr: R,
        s: &mut String,
        size: f32,
        weight: u16,
        num: Option<bool>,
    ) -> (bool, Option<Leave>, i32) {
        let evs = self.take_inbox(id);
        let (mut changed, mut leave, mut steps) = (false, None, 0);
        if self.focus == Some(id) || !evs.is_empty() {
            let fresh =
                |s: &str| Edit { orig: s.into(), caret: s.len(), anchor: s.len(), ..Default::default() };
            let mut e = self.edits.remove(&id).unwrap_or_else(|| fresh(s));
            let before = s.clone();
            for ev in evs {
                e.fix(s);
                self.blink = self.now;
                let left = tr.x - e.scroll;
                let at = |g: &mut Gfx, s: &str, x: f32| nearest(&g.stops(s, size, weight), x - left);
                match ev {
                    In::Focus(all) => {
                        e = fresh(s);
                        if all {
                            e.anchor = 0;
                        }
                        // Der erste Klick in ein Zahlenfeld markiert alles.
                        e.hold = num.is_some().then_some(f32::NAN);
                    }
                    In::Down(x, _) if e.hold.is_some_and(f32::is_nan) => {
                        (e.anchor, e.caret, e.hold) = (0, s.len(), Some(x));
                    }
                    In::Down(x, shift) => {
                        e.hold = None;
                        e.go(at(&mut self.g, s, x), shift);
                    }
                    In::Drag(x) => {
                        let i = at(&mut self.g, s, x);
                        match e.hold {
                            Some(h) if (x - h).abs() <= 4.0 => {}
                            Some(h) => {
                                e.anchor = at(&mut self.g, s, h);
                                (e.caret, e.hold) = (i, None);
                            }
                            None => e.go(i, true),
                        }
                    }
                    In::Word(x) => {
                        e.hold = None;
                        (e.anchor, e.caret) = word_at(s, at(&mut self.g, s, x));
                    }
                    In::All => (e.anchor, e.caret) = (0, s.len()),
                    In::Char(c) => {
                        if num.map_or(true, |minus| c.is_ascii_digit() || ",.".contains(c) || minus && c == '-') {
                            e.insert(s, c.encode_utf8(&mut [0; 4]), true);
                        }
                    }
                    In::Key(VK_UP | VK_DOWN, m) if num.is_some() => {
                        let k = if m.shift { 10 } else { 1 };
                        steps += if ev == In::Key(VK_UP, m) { k } else { -k };
                    }
                    In::Key(vk, m) => leave = self.edit_key(&mut e, s, vk, m, size, weight, num),
                    In::Blur => leave = Some(Leave::Commit),
                }
                if leave.is_some() {
                    break;
                }
            }
            if leave == Some(Leave::Cancel) {
                *s = e.orig.clone();
            }
            if leave.is_some() && self.focus == Some(id) {
                self.focus = None;
                self.tab_from = Some(id);
            }
            changed = *s != before;
            if self.focus == Some(id) {
                e.fix(s);
                self.edits.insert(id, e);
            }
        }
        self.edit_draw(id, tr, s, size, weight);
        (changed, leave, steps)
    }

    #[allow(clippy::too_many_arguments)]
    fn edit_key(
        &mut self,
        e: &mut Edit,
        s: &mut String,
        vk: u16,
        m: Mods,
        size: f32,
        weight: u16,
        num: Option<bool>,
    ) -> Option<Leave> {
        let (a, b) = e.sel();
        let some = a != b;
        let mut next = |s: &str, left: bool| match (m.ctrl, left) {
            (true, true) => word_left(s, e.caret),
            (true, false) => word_right(s, e.caret),
            _ => beside(&self.g.stops(s, size, weight), e.caret, left),
        };
        match vk {
            VK_ENTER => return Some(Leave::Commit),
            VK_ESC => return Some(Leave::Cancel),
            // Ohne Umschalt springt die Marke an den Rand der Auswahl.
            VK_LEFT if some && !m.shift && !m.ctrl => e.go(a, false),
            VK_RIGHT if some && !m.shift && !m.ctrl => e.go(b, false),
            VK_LEFT | VK_RIGHT => {
                let to = next(s, vk == VK_LEFT);
                e.go(to, m.shift);
            }
            VK_HOME | VK_UP => e.go(0, m.shift),
            VK_END | VK_DOWN => e.go(s.len(), m.shift),
            VK_BACK | VK_DELETE => {
                if !some {
                    e.anchor = next(s, vk == VK_BACK);
                }
                if e.anchor != e.caret {
                    e.insert(s, "", false);
                }
            }
            0x41 => (e.anchor, e.caret) = (0, s.len()),
            // Beim Ausschneiden nur löschen, wenn der Text wirklich in der Zwischenablage liegt.
            0x43 | 0x58 if some => {
                if clip_set(&s[a..b]) && vk == 0x58 {
                    e.insert(s, "", false);
                }
            }
            0x56 => {
                let line = |c: char| if matches!(c, '\n' | '\t') { ' ' } else { c };
                let ok = |c: &char| !c.is_control() && (num.is_none() || c.is_ascii_digit() || ",.-".contains(*c));
                if let Some(t) = clip_get() {
                    let t: String = t.trim_end_matches(['\r', '\n']).chars().map(line).filter(ok).collect();
                    e.insert(s, &t, false);
                }
            }
            0x5A => e.back(s, m.shift),
            0x59 => e.back(s, true),
            _ => {}
        }
        None
    }

    fn edit_draw(&mut self, id: u64, tr: R, s: &str, size: f32, weight: u16) {
        let t = self.t;
        let ink = self.dim(t.text);
        let Some(mut e) = self.edits.remove(&id) else {
            return self.g.text(s, tr, size, weight, ink, Al::L);
        };
        let stops = self.g.stops(s, size, weight);
        let x_of = |i: usize| stops.iter().rev().find(|p| p.0 <= i).map_or(0.0, |p| p.1);
        let total = stops.last().map_or(0.0, |p| p.1);
        let cx = x_of(e.caret);
        // Einfügemarke immer sichtbar halten, aber nie über das Textende hinaus rollen.
        let room = tr.w - 2.0;
        e.scroll = e.scroll.max(cx - room).min(cx).min((total - room).max(0.0)).max(0.0);
        let x0 = tr.x - self.g.px(e.scroll);
        let (a, b) = e.sel();
        self.g.push_clip(R::new(tr.x - 1.5, tr.y, tr.w + 3.0, tr.h));
        let h = (size * 1.45).round().min(tr.h - 4.0);
        let y = tr.cy() - h / 2.0;
        if a != b {
            let sel = R::new(x0 + x_of(a), y, x_of(b) - x_of(a), h);
            self.g.fill(sel, 3.0, t.blue.a(if t.dark { 0.45 } else { 0.25 }));
        }
        self.g.text(s, R::new(x0, tr.y, total + 40.0, tr.h), size, weight, ink, Al::L);
        if a == b && (self.now - self.blink).as_millis() / BLINK % 2 == 0 {
            let w = (1.5 * self.g.scale()).round().max(1.0) / self.g.scale();
            self.g.fill(R::new(self.g.px(x0 + cx) - w / 2.0, y, w, h), 0.0, t.focus);
        }
        self.g.pop_clip();
        self.edits.insert(id, e);
    }
}

impl Edit {
    fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    /// Der Text kann sich von außen geändert haben: Marken auf gültige Stellen schieben.
    fn fix(&mut self, s: &str) {
        for p in [&mut self.caret, &mut self.anchor] {
            *p = (*p).min(s.len());
            while !s.is_char_boundary(*p) {
                *p -= 1;
            }
        }
    }
    fn go(&mut self, to: usize, keep: bool) {
        self.caret = to;
        if !keep {
            self.anchor = to;
        }
        self.typing = false;
    }
    /// Auswahl durch `ins` ersetzen. Fortlaufendes Tippen eines Wortes wird zu einem Rückgängig-Schritt.
    fn insert(&mut self, s: &mut String, ins: &str, typing: bool) {
        let (a, b) = self.sel();
        if !(typing && self.typing && a == b && ins != " ") {
            self.undo.push((s.clone(), self.caret));
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        s.replace_range(a..b, ins);
        self.go(a + ins.len(), false);
        self.typing = typing;
    }
    fn back(&mut self, s: &mut String, redo: bool) {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some((t, c)) = from.pop() {
            to.push((std::mem::replace(s, t), self.caret));
            self.go(c, false);
            self.fix(s);
        }
    }
}

/// Mausposition außerhalb des Fensters.
const FAR: f32 = -1e6;
// Trennen die verschiedenen Bewegungen desselben Elements.
const HOVER: u64 = 0x9E37_79B9_7F4A_7C15;
const SLIDE: u64 = 0xC2B2_AE3D_27D4_EB4F;
const BAR: u64 = 0x1656_67B1_9E37_79F9;
const TIPFADE: u64 = 0x27D4_EB2F_1656_67C5;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_ENTER: u16 = 0x0D;
pub const VK_ESC: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;

/// Tasten, die ein aktives Textfeld selbst verarbeitet. Der Rest bleibt für Kürzel der App.
fn edit_wants(vk: u16, m: Mods) -> bool {
    let moves = matches!(vk, VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_BACK | VK_DELETE);
    if m.win || m.alt && !m.ctrl {
        false
    } else if m.ctrl && !m.alt {
        moves || matches!(vk, 0x41 | 0x43 | 0x56 | 0x58..=0x5A)
    } else {
        moves || matches!(vk, VK_ENTER | VK_ESC | VK_UP | VK_DOWN)
    }
}

/// Umschalt, Strg und Alt in linke und rechte Taste aufteilen, so wie sie auch beim Aufnehmen gemeldet werden.
fn sided(k: Key) -> Key {
    let vk = match (k.vk, k.ext) {
        (0x10, _) if k.scan == 0x36 => 0xA1,
        (0x10, _) => 0xA0,
        (0x11, false) => 0xA2,
        (0x11, true) => 0xA3,
        (0x12, false) => 0xA4,
        (0x12, true) => 0xA5,
        (v, _) => v,
    };
    Key { vk, ..k }
}

/// Rechteck um d vergrößern.
fn out(r: R, d: f32) -> R {
    R::new(r.x - d, r.y - d, r.w + 2.0 * d, r.h + 2.0 * d)
}

fn menu_lead(items: &[Item]) -> f32 {
    let check = if items.iter().any(|i| i.checked) { 18.0 } else { 0.0 };
    check + if items.iter().any(|i| i.icon != '\0') { 23.0 } else { 0.0 }
}

fn nearest(stops: &[(usize, f32)], x: f32) -> usize {
    stops.iter().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map_or(0, |s| s.0)
}

/// Nächste Stelle links oder rechts, zusammengesetzte Zeichen gelten als eins.
fn beside(stops: &[(usize, f32)], at: usize, left: bool) -> usize {
    let hit = if left { stops.iter().rev().find(|s| s.0 < at) } else { stops.iter().find(|s| s.0 > at) };
    hit.map_or(at, |s| s.0)
}

fn class(c: char) -> u8 {
    match c {
        c if c.is_whitespace() => 0,
        c if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

fn word_left(s: &str, at: usize) -> usize {
    let mut it = s[..at].char_indices().rev().skip_while(|c| class(c.1) == 0).peekable();
    let Some(k) = it.peek().map(|c| class(c.1)) else { return 0 };
    it.take_while(|c| class(c.1) == k).last().map_or(0, |c| c.0)
}

fn word_right(s: &str, at: usize) -> usize {
    let mut it = s[at..].char_indices().peekable();
    if let Some(k) = it.peek().map(|c| class(c.1)).filter(|k| *k != 0) {
        while it.next_if(|c| class(c.1) == k).is_some() {}
    }
    while it.next_if(|c| class(c.1) == 0).is_some() {}
    it.peek().map_or(s.len(), |c| at + c.0)
}

/// Wort (oder Lücke) an dieser Stelle als (Anfang, Ende).
fn word_at(s: &str, at: usize) -> (usize, usize) {
    let before = s[..at].chars().next_back().map(class);
    let after = s[at..].chars().next().map(class);
    // Am Wortende geklickt: das Wort davor, nicht die Lücke danach.
    let Some(k) = (if before == Some(1) { before } else { after.or(before) }) else { return (0, 0) };
    let a = s[..at].char_indices().rev().take_while(|c| class(c.1) == k).last().map_or(at, |c| c.0);
    let b = s[at..].char_indices().find(|c| class(c.1) != k).map_or(s.len(), |c| at + c.0);
    (a, b)
}

/// Höchstens drei Nachkommastellen, mit Komma.
pub fn format_number(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.replace('.', ",")
    }
}

/// Komma oder Punkt als Dezimalzeichen. Kommt beides vor, gilt das letzte, das andere trennt Tausender.
pub fn parse_number(s: &str) -> Option<f64> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let s = match (s.rfind(','), s.rfind('.')) {
        (Some(a), Some(b)) if a > b => s.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => s.replace(',', ""),
        _ => s.replace(',', "."),
    };
    // "inf", "nan" und "1e5" sind für Rust Zahlen, für uns nicht.
    if s.contains(|c: char| c.is_alphabetic()) {
        return None;
    }
    s.parse().ok().filter(|v: &f64| v.is_finite())
}

fn motion_on() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    on.as_bool()
}

#[cfg(not(test))]
use clipboard::{clip_get, clip_set};

#[cfg_attr(test, allow(dead_code))]
mod clipboard {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

    /// CF_UNICODETEXT
    const TEXT: u32 = 13;

    /// Andere Programme halten die Zwischenablage oft für einen Moment fest.
    fn open() -> bool {
        (0..6).any(|i| {
            std::thread::sleep(std::time::Duration::from_millis(i * 4));
            unsafe { OpenClipboard(GetFocus()).is_ok() }
        })
    }

    pub fn clip_get() -> Option<String> {
        if !open() {
            return None;
        }
        unsafe {
            let read = || {
                let h = HGLOBAL(GetClipboardData(TEXT).ok()?.0);
                let p = GlobalLock(h) as *const u16;
                if p.is_null() {
                    return None;
                }
                let all = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
                let n = all.iter().position(|&c| c == 0).unwrap_or(all.len());
                let s = String::from_utf16_lossy(&all[..n]);
                let _ = GlobalUnlock(h);
                Some(s)
            };
            let s = read();
            let _ = CloseClipboard();
            s
        }
    }

    pub fn clip_set(s: &str) -> bool {
        let u: Vec<u16> = s.encode_utf16().chain([0]).collect();
        unsafe {
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) else { return false };
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(h);
                return false;
            }
            std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
            let _ = GlobalUnlock(h);
            if !open() {
                let _ = GlobalFree(h);
                return false;
            }
            // Nach Erfolg gehört der Speicher Windows.
            let ok = EmptyClipboard().is_ok() && SetClipboardData(TEXT, HANDLE(h.0)).is_ok();
            if !ok {
                let _ = GlobalFree(h);
            }
            let _ = CloseClipboard();
            ok
        }
    }
}

#[cfg(test)]
thread_local!(static CLIP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) });

/// In Tests nur im Speicher, die echte Zwischenablage gehört der Person am PC.
#[cfg(test)]
fn clip_get() -> Option<String> {
    CLIP.with(|c| c.borrow().clone())
}
#[cfg(test)]
fn clip_set(s: &str) -> bool {
    CLIP.with(|c| *c.borrow_mut() = Some(s.into()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, win: false };
    const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, win: false };
    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };
    const BOX: R = R::new(20.0, 20.0, 200.0, 30.0);

    fn ui() -> Ui {
        let mut u = Ui::new(Gfx::offscreen(400, 300, 1.0).unwrap(), true);
        u.motion = false;
        u
    }

    fn frame<T>(u: &mut Ui, f: impl FnOnce(&mut Ui) -> T) -> T {
        u.begin();
        let t = f(u);
        u.end().unwrap();
        t
    }

    fn key(u: &mut Ui, vk: u16, mods: Mods) {
        for down in [true, false] {
            u.event(Ev::Key { vk, scan: 0, ext: false, down, mods });
        }
    }

    fn click(u: &mut Ui, x: f32, y: f32) {
        u.event(Ev::Move(x, y));
        u.event(Ev::Down(x, y));
        u.event(Ev::Up(x, y));
    }

    fn typed(u: &mut Ui, s: &str) {
        s.chars().for_each(|c| u.event(Ev::Char(c)));
    }

    /// Ein Textfeld mit aktivem Fokus und dem Text s.
    fn field(s: &str) -> (Ui, String) {
        let (mut u, mut v) = (ui(), s.to_string());
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        click(&mut u, 210.0, 35.0);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert!(u.editing());
        (u, v)
    }

    #[test]
    fn click_needs_press_and_release_on_same_element() {
        let mut u = ui();
        let (a, b) = (R::new(0.0, 0.0, 50.0, 50.0), R::new(60.0, 0.0, 50.0, 50.0));
        let draw = |u: &mut Ui| (u.hit(1, a), u.hit(2, b));
        frame(&mut u, draw);
        // Drücken und Loslassen zwischen zwei Bildern geht nicht verloren.
        click(&mut u, 10.0, 10.0);
        let (x, y) = frame(&mut u, draw);
        assert!(x.clicked && !y.clicked);
        assert!(!frame(&mut u, draw).0.clicked, "Klick zählt nur einmal");
        // Auf a drücken, auf b loslassen: nichts.
        u.event(Ev::Down(10.0, 10.0));
        assert!(frame(&mut u, draw).0.held);
        u.event(Ev::Move(70.0, 10.0));
        let (x, y) = frame(&mut u, draw);
        assert!(x.held && !x.hover && !y.hover, "beim Ziehen reagiert nur das gedrückte Element");
        u.event(Ev::Up(70.0, 10.0));
        let (x, y) = frame(&mut u, draw);
        assert!(!x.clicked && !y.clicked && y.hover);
        // Doppelklick meldet sich beim zweiten Drücken.
        u.event(Ev::Double(70.0, 10.0));
        assert!(frame(&mut u, draw).1.double);
        u.event(Ev::Up(70.0, 10.0));
        assert!(frame(&mut u, draw).1.clicked);
    }

    #[test]
    fn inner_button_wins_but_row_keeps_hover() {
        let mut u = ui();
        let draw = |u: &mut Ui| {
            (u.hit(1, R::new(0.0, 0.0, 200.0, 40.0)), u.icon_button(2, R::new(160.0, 5.0, 30.0, 30.0), sym::DELETE, ""))
        };
        frame(&mut u, draw);
        click(&mut u, 170.0, 20.0);
        let (row, button) = frame(&mut u, draw);
        assert!(row.hover && !row.clicked && button);
        u.event(Ev::RightDown(170.0, 20.0));
        assert!(frame(&mut u, draw).0.right);
    }

    #[test]
    fn layers_and_blocks() {
        let mut u = ui();
        let dock = R::new(0.0, 100.0, 400.0, 60.0);
        let draw = |u: &mut Ui| {
            u.block(dock);
            u.scroll_begin(9, R::new(0.0, 0.0, 400.0, 160.0), 1000.0);
            let row = u.hit(1, R::new(0.0, 80.0, 400.0, 70.0));
            u.scroll_end();
            u.layer(1);
            let d = u.hit(2, R::new(300.0, 110.0, 40.0, 40.0));
            u.layer(0);
            (row, d)
        };
        frame(&mut u, draw);
        // Freie Stelle im Dock: weder Zeile noch Rollen.
        click(&mut u, 50.0, 120.0);
        u.event(Ev::Wheel(-3.0));
        let (row, d) = frame(&mut u, draw);
        assert!(!row.clicked && !row.hover && !d.clicked);
        assert_eq!(u.scrolls[&9].target, 0.0);
        click(&mut u, 310.0, 120.0);
        let (row, d) = frame(&mut u, draw);
        assert!(!row.clicked && !row.hover && d.clicked && d.hover);
        // Über dem Dock ist die Zeile normal bedienbar und rollbar.
        click(&mut u, 50.0, 90.0);
        u.event(Ev::Wheel(-3.0));
        assert!(frame(&mut u, draw).0.clicked);
        assert!(u.scrolls[&9].target > 100.0);
    }

    #[test]
    fn scroll_keeps_rows_above_dock_and_clips_clicks() {
        let mut u = ui();
        let view = R::new(0.0, 20.0, 400.0, 200.0);
        let draw = |u: &mut Ui| {
            u.block(R::new(20.0, 160.0, 300.0, 60.0));
            let off = u.scroll_begin(9, view, 2000.0);
            let r = u.hit(1, R::new(0.0, view.y + 300.0 - off, 380.0, 40.0));
            u.scroll_end();
            (off, r)
        };
        frame(&mut u, draw);
        u.scroll_to(9, 300.0, 40.0);
        let (off, _) = frame(&mut u, draw);
        // Unterkante der Zeile sitzt genau auf der Oberkante des Docks (140 unter dem Anfang).
        assert_eq!(off, 200.0);
        // Inhalt schrumpft: Rollweg wird begrenzt.
        frame(&mut u, |u| {
            assert_eq!(u.scroll_begin(9, view, 100.0), 0.0);
            u.scroll_end();
        });
        // Was aus dem Bereich gerollt ist, bekommt keine Klicks.
        frame(&mut u, draw);
        click(&mut u, 50.0, 330.0 - 20.0);
        assert!(!frame(&mut u, draw).1.clicked);
    }

    #[test]
    fn menu_locks_everything_and_stays_inside() {
        let mut u = ui();
        let items = || vec![Item::new('\0', "Alpha"), Item::line(), Item::new('\0', "Beta"), Item::new('\0', "Gamma")];
        let row = R::new(0.0, 0.0, 400.0, 300.0);
        frame(&mut u, |u| {
            u.hit(1, row);
            u.open_menu(5, 390.0, 290.0, items());
        });
        let r = u.menu.as_ref().unwrap().r;
        assert!(r.x >= 8.0 && r.y >= 8.0 && r.right() <= 392.0 && r.bottom() <= 292.0, "{r:?}");
        // Klick daneben schließt nur.
        click(&mut u, 5.0, 5.0);
        assert!(!frame(&mut u, |u| u.hit(1, row).clicked) && !u.menu_open());
        assert_eq!(u.take_menu(5), None);
        // Klick auf einen Eintrag liefert ihn genau einmal, die Zeile darunter merkt nichts.
        frame(&mut u, |u| u.open_menu(5, 10.0, 10.0, items()));
        let b = u.menu.as_ref().unwrap().row(2);
        click(&mut u, b.cx(), b.cy());
        let (hit, got) = frame(&mut u, |u| (u.hit(1, row), u.take_menu(5)));
        assert!(!hit.clicked);
        assert_eq!(got, Some(2));
        assert_eq!(u.take_menu(5), None);
        // Tastatur überspringt Trennlinien und läuft um.
        frame(&mut u, |u| u.open_menu(5, 10.0, 10.0, items()));
        for vk in [VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN, VK_UP] {
            key(&mut u, vk, NONE);
        }
        key(&mut u, VK_ENTER, NONE);
        assert_eq!(frame(&mut u, |u| u.take_menu(5)), Some(3));
        frame(&mut u, |u| u.open_menu(5, 10.0, 10.0, items()));
        key(&mut u, VK_ESC, NONE);
        assert!(!u.menu_open());
        assert!(!frame(&mut u, |u| u.key_pressed(VK_ESC)), "Esc gehört dem Menü");
        // Nur Trennlinien oder nichts öffnet kein Menü.
        frame(&mut u, |u| u.open_menu(5, 10.0, 10.0, vec![Item::line()]));
        assert!(!u.menu_open());
        // Mehr Einträge als Platz: rollbar statt abgeschnitten.
        frame(&mut u, |u| u.open_menu(5, 10.0, 10.0, (0..40).map(|i| Item::new('\0', &format!("Nr. {i}"))).collect()));
        key(&mut u, VK_END, NONE);
        frame(&mut u, |_| ());
        let m = u.menu.as_ref().unwrap();
        assert!(m.r.h <= 284.0 && m.row(39).bottom() <= m.r.bottom() && m.scroll > 0.0);
    }

    #[test]
    fn dropdown_changes_selection() {
        let mut u = ui();
        let mut sel = 0;
        let items = ["Eins", "Zwei", "Drei"];
        frame(&mut u, |u| u.dropdown(3, BOX, &items, &mut sel));
        click(&mut u, 50.0, 35.0);
        frame(&mut u, |u| u.dropdown(3, BOX, &items, &mut sel));
        assert!(u.menu.as_ref().unwrap().items[0].checked);
        key(&mut u, VK_DOWN, NONE);
        key(&mut u, VK_ENTER, NONE);
        assert!(frame(&mut u, |u| u.dropdown(3, BOX, &items, &mut sel)));
        assert_eq!(sel, 1);
        // Verschwindet die Liste, verschwindet auch ihr Menü.
        click(&mut u, 50.0, 35.0);
        frame(&mut u, |u| u.dropdown(3, BOX, &items, &mut sel));
        assert!(u.menu_open());
        frame(&mut u, |_| ());
        assert!(!u.menu_open());
    }

    #[test]
    fn field_types_selects_and_undoes() {
        let (mut u, mut v) = field("");
        typed(&mut u, "Grüße aus Köln");
        assert!(frame(&mut u, |u| u.field(1, BOX, &mut v, "")));
        assert_eq!(v, "Grüße aus Köln");
        key(&mut u, VK_BACK, CTRL);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "Grüße aus ");
        key(&mut u, 0x5A, CTRL);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "Grüße aus Köln");
        // Alles markieren, ausschneiden, zweimal einfügen.
        for vk in [0x41, 0x58, 0x56, 0x56] {
            key(&mut u, vk, CTRL);
        }
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "Grüße aus KölnGrüße aus Köln");
        key(&mut u, VK_HOME, NONE);
        key(&mut u, VK_RIGHT, Mods { ctrl: true, ..SHIFT });
        typed(&mut u, "X");
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "Xaus KölnGrüße aus Köln");
        // Esc stellt den Text vom Anfang wieder her und verlässt das Feld.
        key(&mut u, VK_ESC, NONE);
        assert!(frame(&mut u, |u| u.field(1, BOX, &mut v, "")));
        assert_eq!(v, "");
        assert!(!u.editing());
    }

    #[test]
    fn pasted_lines_become_one() {
        let (mut u, mut v) = field("a");
        clip_set("eins\r\nzwei\tdrei\r\n");
        key(&mut u, 0x56, CTRL);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "aeins zwei drei");
    }

    #[test]
    fn emoji_never_break() {
        // Zusammengesetzte Emoji, Hautton, Kombinationszeichen, Flagge, Schrift von rechts nach links.
        let hard = "a👩‍👩‍👧‍👦👍🏽e\u{301}🇩🇪שלום\u{200D}ß";
        let (mut u, mut v) = field(hard);
        let keys = [VK_LEFT, VK_RIGHT, VK_BACK, VK_DELETE, VK_HOME, VK_END, 0x41, 0x58, 0x56, 0x5A, 0x59];
        let mut n = 7usize;
        for i in 0..600 {
            n = n.wrapping_mul(1103515245).wrapping_add(12345);
            let m = [NONE, SHIFT, CTRL, Mods { ctrl: true, ..SHIFT }][(n >> 9) % 4];
            key(&mut u, keys[(n >> 16) % keys.len()], m);
            if i % 5 == 0 {
                typed(&mut u, "👨‍💻ü");
            }
            let x = (n >> 5) as f32 % 260.0;
            u.event(if i % 3 == 0 { Ev::Double(x, 35.0) } else { Ev::Down(x, 35.0) });
            u.event(Ev::Move(260.0 - x, 35.0));
            u.event(Ev::Up(260.0 - x, 35.0));
            frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
            // Von außen gekürzter Text darf die Marken nicht ins Leere zeigen lassen.
            if i % 50 == 0 {
                v = "é👍🏽".into();
            }
        }
        // Eine Familie ist ein Zeichen: einmal Rücktaste löscht sie ganz.
        let (mut u, mut v) = field("a👩‍👩‍👧‍👦");
        key(&mut u, VK_END, NONE);
        key(&mut u, VK_BACK, NONE);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "a");
    }

    #[test]
    fn mouse_selects_words_and_ranges() {
        let (mut u, mut v) = field("eins zwei drei");
        let x = BOX.x + 9.0 + u.g.measure("eins zw", 13.0, 400);
        u.event(Ev::Double(x, 35.0));
        u.event(Ev::Up(x, 35.0));
        typed(&mut u, "2");
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "eins 2 drei");
        let to = BOX.x + 9.0 + u.g.measure("eins", 13.0, 400);
        u.event(Ev::Down(BOX.x + 2.0, 35.0));
        u.event(Ev::Move(to, 35.0));
        u.event(Ev::Up(to, 35.0));
        typed(&mut u, "1");
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(v, "1 2 drei");
    }

    #[test]
    fn long_text_scrolls_with_caret() {
        let (mut u, mut v) = field(&"breit ".repeat(30));
        key(&mut u, VK_END, NONE);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        let e = u.edits[&1].clone();
        let end = u.g.measure(&v, 13.0, 400);
        assert!(e.scroll > 0.0 && (end - e.scroll) <= 182.0, "{} {}", e.scroll, end);
        key(&mut u, VK_HOME, NONE);
        frame(&mut u, |u| u.field(1, BOX, &mut v, ""));
        assert_eq!(u.edits[&1].scroll, 0.0);
    }

    #[test]
    fn number_rules() {
        let mut u = ui();
        let mut v = 250.0;
        let draw = |u: &mut Ui, v: &mut f64| u.number(1, BOX, v, 10.0, 5000.0, 0.5, "ms");
        frame(&mut u, |u| draw(u, &mut v));
        // Erster Klick markiert alles, Tippen ersetzt.
        click(&mut u, 40.0, 35.0);
        typed(&mut u, "12,5");
        assert!(frame(&mut u, |u| draw(u, &mut v)));
        assert_eq!(v, 12.5);
        // Unter der Grenze gilt noch nichts, beim Verlassen wird begrenzt.
        key(&mut u, 0x41, CTRL);
        typed(&mut u, "3");
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 12.5);
        click(&mut u, 300.0, 200.0);
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 10.0);
        // Hoch und runter, mit Umschalt zehnfach.
        click(&mut u, 40.0, 35.0);
        key(&mut u, VK_UP, NONE);
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 10.5);
        key(&mut u, VK_UP, SHIFT);
        key(&mut u, VK_DOWN, NONE);
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 15.0);
        // Leer oder unsinnig: letzter gültiger Wert.
        for bad in ["", ",", "-", "1,,2"] {
            click(&mut u, 40.0, 35.0);
            key(&mut u, 0x41, CTRL);
            key(&mut u, VK_BACK, NONE);
            typed(&mut u, bad);
            key(&mut u, VK_ENTER, NONE);
            frame(&mut u, |u| draw(u, &mut v));
            assert_eq!(v, 15.0, "{bad:?}");
            assert!(!u.editing());
        }
        // Buchstaben kommen gar nicht erst an, Punkt geht auch, zu groß wird begrenzt.
        click(&mut u, 40.0, 35.0);
        typed(&mut u, "a7b7.25");
        key(&mut u, VK_ENTER, NONE);
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 77.25);
        click(&mut u, 40.0, 35.0);
        typed(&mut u, "99999");
        key(&mut u, VK_TAB, NONE);
        frame(&mut u, |u| draw(u, &mut v));
        assert_eq!(v, 5000.0);
    }

    #[test]
    fn number_does_not_leak_into_other_value() {
        let mut u = ui();
        let (mut a, mut b) = (100.0, 900.0);
        let draw = |u: &mut Ui, v: &mut f64| u.number(1, BOX, v, 50.0, 5000.0, 1.0, "");
        frame(&mut u, |u| draw(u, &mut a));
        click(&mut u, 40.0, 35.0);
        typed(&mut u, "7");
        frame(&mut u, |u| draw(u, &mut a));
        // Ohne die Felder zu verlassen zeigt dasselbe Feld nun b.
        click(&mut u, 300.0, 200.0);
        frame(&mut u, |u| draw(u, &mut b));
        assert_eq!((a, b), (100.0, 900.0));
        // Bloßes Anklicken und Verlassen rundet nichts weg.
        let mut c = 1.0 / 3.0;
        let draw = |u: &mut Ui, v: &mut f64| u.number(2, BOX, v, 0.0, 9.0, 1.0, "");
        frame(&mut u, |u| draw(u, &mut c));
        click(&mut u, 40.0, 35.0);
        frame(&mut u, |u| draw(u, &mut c));
        key(&mut u, VK_ENTER, NONE);
        frame(&mut u, |u| draw(u, &mut c));
        assert_eq!(c, 1.0 / 3.0);
    }

    #[test]
    fn numbers_parse_and_format() {
        for (s, v) in [("1,5", 1.5), ("1.5", 1.5), ("1.234,5", 1234.5), ("1,234.5", 1234.5), (" 7 ", 7.0), ("-3", -3.0), (",5", 0.5)] {
            assert_eq!(parse_number(s), Some(v), "{s}");
        }
        for s in ["", ",", "-", "abc", "nan", "inf", "1e5", "1-2"] {
            assert_eq!(parse_number(s), None, "{s}");
        }
        for (v, s) in [(250.0, "250"), (0.1 + 0.2, "0,3"), (1.25, "1,25"), (-0.0, "0"), (100.0, "100")] {
            assert_eq!(format_number(v), s);
        }
    }

    #[test]
    fn tab_walks_and_activates() {
        let mut u = ui();
        let mut text = String::from("abc");
        let mut draw = |u: &mut Ui| {
            let a = u.button(1, R::new(0.0, 0.0, 80.0, 30.0), None, "A", Kind::Plain);
            u.off = true;
            u.button(2, R::new(0.0, 40.0, 80.0, 30.0), None, "B", Kind::Plain);
            u.off = false;
            u.field(3, R::new(0.0, 80.0, 80.0, 30.0), &mut text, "");
            (a, u.key_pressed(VK_SPACE))
        };
        frame(&mut u, &mut draw);
        key(&mut u, VK_TAB, NONE);
        key(&mut u, VK_SPACE, NONE);
        assert_eq!(frame(&mut u, &mut draw), (true, false), "Leertaste drückt den Knopf und sonst nichts");
        assert!(u.ring && u.focused(1));
        // Ausgegrautes wird übersprungen.
        key(&mut u, VK_TAB, NONE);
        frame(&mut u, &mut draw);
        assert!(u.editing() && u.focused(3));
        // Im Textfeld gelten Tasten nicht als Kürzel, Strg-Kürzel der App schon.
        key(&mut u, VK_SPACE, NONE);
        key(&mut u, 0x53, CTRL);
        assert_eq!(frame(&mut u, &mut draw), (false, false));
        key(&mut u, 0x53, CTRL);
        assert!(frame(&mut u, |u| {
            draw(u);
            u.shortcut(0x53, CTRL)
        }));
        key(&mut u, VK_TAB, SHIFT);
        frame(&mut u, &mut draw);
        assert!(u.focused(1));
        // Mausklick zeigt keinen Ring und nimmt den Fokus weg.
        click(&mut u, 10.0, 10.0);
        assert!(frame(&mut u, &mut draw).0);
        assert!(!u.ring && !u.focused(1));
        key(&mut u, VK_SPACE, NONE);
        assert_eq!(frame(&mut u, &mut draw), (false, true));
    }

    #[test]
    fn disabled_swallows_clicks() {
        let mut u = ui();
        let draw = |u: &mut Ui| {
            let row = u.hit(1, R::new(0.0, 0.0, 200.0, 40.0));
            u.off = true;
            let b = u.button(2, R::new(100.0, 5.0, 80.0, 30.0), None, "Aus", Kind::Primary);
            (row.clicked, b)
        };
        frame(&mut u, draw);
        click(&mut u, 120.0, 20.0);
        assert_eq!(frame(&mut u, draw), (false, false));
    }

    #[test]
    fn capture_takes_one_key() {
        let mut u = ui();
        let ev = |vk, scan, ext, down, mods| Ev::Key { vk, scan, ext, down, mods };
        frame(&mut u, |u| u.capture_key(7));
        assert_eq!(u.capturing(), Some(7));
        // Loslassen der Taste, die das Einfangen gestartet hat, zählt nicht.
        u.event(ev(VK_ENTER, 28, false, false, NONE));
        u.event(ev(0x11, 29, false, true, CTRL));
        u.event(ev(VK_DELETE, 83, true, true, CTRL));
        assert_eq!(u.take_key(7), Some((Key { vk: VK_DELETE, scan: 83, ext: true }, CTRL)));
        assert_eq!(u.capturing(), None);
        // Gehaltene Taste darf danach nichts auslösen, erst der nächste echte Druck.
        u.event(ev(VK_DELETE, 83, true, true, NONE));
        assert!(!frame(&mut u, |u| u.key_pressed(VK_DELETE)));
        u.event(ev(VK_DELETE, 83, true, false, NONE));
        u.event(ev(VK_DELETE, 83, true, true, NONE));
        assert!(frame(&mut u, |u| u.key_pressed(VK_DELETE)));
        // Umschalt allein ist selbst die Taste, aufgeteilt nach links und rechts. Esc ist eine Taste wie jede andere.
        u.capture_key(7);
        u.event(ev(0x10, 0x36, false, true, SHIFT));
        u.event(ev(0x10, 0x36, false, false, NONE));
        assert_eq!(u.take_key(7).map(|k| (k.0.vk, k.1)), Some((0xA1, NONE)));
        u.capture_key(7);
        u.event(ev(VK_ESC, 1, false, true, NONE));
        assert_eq!(u.take_key(7).map(|k| k.0.vk), Some(VK_ESC));
        // Mausklick bricht ab.
        u.capture_key(7);
        click(&mut u, 5.0, 5.0);
        assert_eq!(u.capturing(), None);
    }

    #[test]
    fn controls_by_mouse_and_keys() {
        let mut u = ui();
        let (mut seg, mut on, mut val) = (0, false, 0.5);
        let mut draw = |u: &mut Ui| {
            let a = u.segmented(1, R::new(0.0, 0.0, 300.0, 30.0), &["A", "B", "C"], &mut seg);
            let b = u.toggle(2, R::new(0.0, 40.0, 300.0, 30.0), &mut on);
            let c = u.slider(3, R::new(0.0, 80.0, 216.0, 20.0), &mut val, 0.0, 1.0);
            ((a, seg), (b, on), (c, val))
        };
        frame(&mut u, &mut draw);
        click(&mut u, 250.0, 15.0);
        assert_eq!(frame(&mut u, &mut draw).0, (true, 2));
        // Zwischen zwei Segmenten verrutscht: keine Auswahl.
        u.event(Ev::Down(50.0, 15.0));
        u.event(Ev::Up(150.0, 15.0));
        assert_eq!(frame(&mut u, &mut draw).0, (false, 2));
        click(&mut u, 20.0, 55.0);
        assert_eq!(frame(&mut u, &mut draw).1, (true, true));
        // Regler folgt der Maus auch außerhalb seiner Fläche.
        u.event(Ev::Down(108.0, 90.0));
        frame(&mut u, &mut draw);
        u.event(Ev::Move(900.0, 250.0));
        assert_eq!(frame(&mut u, &mut draw).2, (true, 1.0));
        u.event(Ev::Up(900.0, 250.0));
        frame(&mut u, &mut draw);
        for _ in 0..3 {
            key(&mut u, VK_TAB, NONE);
        }
        key(&mut u, VK_HOME, NONE);
        // Der letzte Fokuswechsel beginnt hinter dem Regler wieder von vorn: A, Schalter, Regler.
        assert_eq!(frame(&mut u, &mut draw).2, (true, 0.0));
    }

    #[test]
    fn look_pickers_by_mouse_and_keys() {
        let mut u = ui();
        let (mut skin, mut accent) = (Skin::Glass, Accent::Auto);
        // 380 breit ergibt zwei Spalten.
        let w = 380.0;
        let (cols, card) = Ui::skin_cols(w);
        assert_eq!(cols, 2);
        let mut draw = |u: &mut Ui| {
            let a = u.swatches(1, R::new(0.0, 0.0, Ui::SWATCHES_W, 30.0), &["A"], &mut accent);
            let b = u.skins(2, R::new(0.0, 40.0, w, 0.0), &["B"], &mut skin);
            ((a, accent), (b, skin))
        };
        frame(&mut u, &mut draw);
        click(&mut u, 2.5 * 28.0, 15.0);
        assert_eq!(frame(&mut u, &mut draw).0, (true, Accent::Purple));
        assert_eq!(frame(&mut u, &mut draw).0, (false, Accent::Purple));
        // Auf einem anderen Punkt losgelassen: keine Auswahl.
        u.event(Ev::Down(14.0, 15.0));
        u.event(Ev::Up(100.0, 15.0));
        assert_eq!(frame(&mut u, &mut draw).0, (false, Accent::Purple));
        u.focus(1);
        for (vk, want) in [(VK_RIGHT, Accent::Pink), (VK_HOME, Accent::Auto), (VK_LEFT, Accent::Auto), (VK_END, Accent::Graphite), (VK_DOWN, Accent::Graphite)] {
            key(&mut u, vk, NONE);
            assert_eq!(frame(&mut u, &mut draw).0 .1, want);
        }

        click(&mut u, card + CARD_GAP + 20.0, 60.0);
        assert_eq!(frame(&mut u, &mut draw).1, (true, Skin::Midnight));
        // Zwischen zwei Kärtchen liegt nichts.
        click(&mut u, card + CARD_GAP / 2.0, 60.0);
        assert_eq!(frame(&mut u, &mut draw).1, (false, Skin::Midnight));
        u.focus(2);
        for (vk, want) in [(VK_DOWN, Skin::Forest), (VK_LEFT, Skin::Ocean), (VK_UP, Skin::Glass), (VK_UP, Skin::Glass), (VK_END, Skin::Contrast), (VK_DOWN, Skin::Contrast)] {
            key(&mut u, vk, NONE);
            assert_eq!(frame(&mut u, &mut draw).1 .1, want);
        }
        assert_eq!([800.0, 500.0, 230.0, 100.0].map(|w| Ui::skin_cols(w).0), [4, 4, 2, 1]);
    }

    #[test]
    fn new_look_fades_in_but_dark_mode_jumps() {
        let mut u = ui();
        u.motion = true;
        frame(&mut u, |_| ());
        let old = u.t.blue;
        u.set_look(true, Skin::Forest, Accent::Auto, 0);
        let want = Theme::make(true, u.g.transparent(), Skin::Forest, Accent::Auto, 0).blue;
        assert_eq!(u.t.blue, old);
        u.begin();
        assert!(u.end().unwrap(), "bleibt mitten im Übergang stehen");
        std::thread::sleep(Duration::from_secs_f32(FADE + 0.05));
        frame(&mut u, |_| ());
        assert_eq!(u.t.blue, want);
        frame(&mut u, |_| ());
        assert!(!u.moving && u.fade.is_none());
        // Hell und Dunkel springen und behalten die Farbwelt.
        u.set_dark(false);
        assert_eq!(u.t.blue, Theme::make(false, u.g.transparent(), Skin::Forest, Accent::Auto, 0).blue);
        assert!(u.fade.is_none());
    }

    #[test]
    fn animation_settles_and_sleeps() {
        let mut u = ui();
        u.motion = true;
        frame(&mut u, |u| assert_eq!(u.animate(1, 0.0, 20.0), 0.0));
        let mut n = 0;
        loop {
            u.begin();
            let v = u.animate(1, 1.0, 20.0);
            let more = u.end().unwrap();
            n += 1;
            assert!(n < 200, "kommt nie an");
            if !more {
                assert_eq!(v, 1.0);
                break;
            }
            assert!(v < 1.0);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(n > 5, "springt statt zu gleiten: {n}");
        assert_eq!(u.wake_in(), None);
        // Ohne Animationen sofort am Ziel.
        u.motion = false;
        u.begin();
        assert_eq!(u.animate(1, 0.0, 20.0), 0.0);
        assert!(!u.end().unwrap());
    }

    #[test]
    fn tip_and_caret_ask_for_wakeup() {
        let mut u = ui();
        let b = R::new(0.0, 0.0, 30.0, 30.0);
        u.event(Ev::Move(5.0, 5.0));
        frame(&mut u, |u| u.icon_button(1, b, sym::ADD, "Neu"));
        let w = u.wake_in().unwrap();
        assert!((400..=501).contains(&w), "{w}");
        u.event(Ev::Leave);
        frame(&mut u, |u| u.icon_button(1, b, sym::ADD, "Neu"));
        assert_eq!(u.wake_in(), None);
        let (u, _) = field("x");
        assert!(u.wake_in().unwrap() <= 531);
    }

    #[test]
    fn focus_from_app_and_vanishing_elements() {
        let mut u = ui();
        let mut v = String::from("Neues Makro");
        // Fokus schon setzen, bevor das Feld zum ersten Mal erscheint.
        frame(&mut u, |u| u.focus(4));
        frame(&mut u, |u| u.field(4, BOX, &mut v, ""));
        typed(&mut u, "Alles ersetzt");
        frame(&mut u, |u| u.field(4, BOX, &mut v, ""));
        assert_eq!(v, "Alles ersetzt");
        // Feld verschwindet: Fokus weg, Tasten gehören wieder der App.
        frame(&mut u, |_| ());
        frame(&mut u, |_| ());
        assert!(!u.editing());
        key(&mut u, VK_DELETE, NONE);
        assert!(frame(&mut u, |u| u.key_pressed(VK_DELETE)));
    }

    /// Eigener Prozess, weil sonst der Speicher der anderen Tests mitzählt.
    #[test]
    fn hours_of_frames_do_not_grow() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ui::tests::frames_run", "--ignored", "--nocapture"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{text}");
        assert!(out.status.success() && text.contains("1 passed"), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// 5000 Bilder mit wechselnden Texten, Größen und Bildern dürfen weder Speicher noch Handles ansammeln.
    #[test]
    #[ignore = "hours_of_frames_do_not_grow startet ihn im eigenen Prozess"]
    fn frames_run() {
        use windows::Win32::System::Threading::*;
        let usage = || unsafe {
            let p = GetCurrentProcess();
            let mut handles = 0;
            let _ = GetProcessHandleCount(p, &mut handles);
            (private_bytes(), GetGuiResources(p, GR_GDIOBJECTS), GetGuiResources(p, GR_USEROBJECTS), handles)
        };
        let dir = std::env::temp_dir().join(format!("lazyloop-gfx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shots: Vec<_> = (0..12)
            .map(|i| {
                let p = dir.join(format!("{i}.png"));
                let px = vec![(i * 20) as u8; 200 * 120 * 4];
                crate::vision::Frame { x: 0, y: 0, w: 200, h: 120, px }.save_png(&p).unwrap();
                p
            })
            .collect();
        let mut u = ui();
        u.motion = true;
        let (mut n, mut on, mut text) = (0.0, false, String::new());
        let mut warm = None;
        for i in 0..5000usize {
            if i % 10 == 0 {
                let (w, h) = (300 + (i * 7) % 500, 200 + (i * 3) % 400);
                u.g.resize(w as u32, h as u32, [1.0, 1.25, 1.5, 2.0][i / 10 % 4]).unwrap();
            }
            u.event(Ev::Move((i % 300) as f32, (i % 200) as f32));
            u.event(Ev::Wheel(if i / 50 % 2 == 0 { -0.3 } else { 0.3 }));
            u.begin();
            let (w, h) = u.g.size();
            let all = R::new(0.0, 0.0, w, h);
            u.g.glass(all, 26.0);
            u.g.edge(all, 26.0, C::WHITE.a((i % 997) as f32 / 997.0), C::WHITE.a(0.1));
            let off = u.scroll_begin(1, all, 2000.0);
            for k in 0..8 {
                let r = R::new(4.0, 4.0 + k as f32 * 40.0 - off, w - 8.0, 36.0);
                u.hit(id("zeile", k), r);
                u.g.text(&format!("Bild {i}, Zeile {k} mit wechselndem Text"), r, 11.0 + (i % 40) as f32 * 0.25, 400, C::WHITE, Al::L);
            }
            u.g.image(&shots[i / 40 % shots.len()], R::new(10.0, 10.0, 90.0, 60.0), 8.0);
            u.scroll_end();
            u.g.shadow(R::new(20.0, 20.0, 100.0 + (i % 200) as f32, 50.0), 10.0, 8.0, 3.0, C::BLACK);
            u.g.frost(R::new(10.0, 60.0, 120.0 + (i % 150) as f32, 50.0), 16.0, 15.0, C::BLACK.a(0.3));
            u.g.para(&format!("Umbruch {}", i / 3), R::new(0.0, 0.0, 80.0, 0.0), 12.0, 400, C::WHITE, Al::L);
            n = i as f64;
            u.number(id("zahl", 0), R::new(5.0, 100.0, 90.0, 30.0), &mut n, 0.0, 1e9, 1.0, "ms");
            on ^= i % 30 == 0;
            u.toggle(id("an", 0), R::new(5.0, 140.0, 90.0, 24.0), &mut on);
            text = format!("Text {i}");
            u.field(id("text", i % 700), R::new(5.0, 170.0, 90.0, 24.0), &mut text, "");
            u.tip(R::new(0.0, 0.0, 9.0, 9.0), i % 90 < 50, "Hinweis");
            u.end().unwrap();
            // Treiber und Zwischenspeicher haben sich bis hierhin eingependelt.
            if i == 1500 {
                warm = Some(usage());
            }
        }
        assert!(n > 0.0 && !text.is_empty());
        let (a, b) = (warm.unwrap(), usage());
        println!("nach 1500: {a:?}, nach 5000: {b:?} (Bytes, GDI, USER, Handles)");
        assert!(b.0 < a.0 + 24 * 1024 * 1024, "Speicher wächst: {a:?} -> {b:?}");
        assert!(b.1 <= a.1 + 2 && b.2 <= a.2 + 2 && b.3 <= a.3 + 20, "Handles wachsen: {a:?} -> {b:?}");
        assert!(u.anims.len() < 400 && u.numbers.len() < 4 && u.scrolls.len() < 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Belegter eigener Speicher des Prozesses. K32GetProcessMemoryInfo direkt, damit kein Crate-Feature dazukommt.
    fn private_bytes() -> usize {
        #[link(name = "kernel32")]
        extern "system" {
            fn K32GetProcessMemoryInfo(p: *mut std::ffi::c_void, c: *mut usize, cb: u32) -> i32;
        }
        // PROCESS_MEMORY_COUNTERS_EX: cb und PageFaultCount (je u32), dann neun usize, zuletzt PrivateUsage.
        let mut c = [0usize; 10];
        unsafe { K32GetProcessMemoryInfo(-1isize as _, c.as_mut_ptr(), std::mem::size_of_val(&c) as u32) };
        c[9]
    }
}