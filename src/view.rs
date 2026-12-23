//! Zeichnen aller Ansichten: Hauptfenster, Inspektor, Dock, Bilder, Protokoll, Einstellungen, Pille.

use crate::app::*;
use crate::configs::stem;
use crate::describe;
use crate::doc::{broken, depths, join_hms, new_track, split_hms};
use crate::gfx::{Al, C, R};
use crate::input;
use crate::lang::{self, percent, plural, tr};
use crate::model::*;
use crate::ocr;
use crate::phone;
use crate::player::{seconds_today, until_clock};
use crate::stats::{self, Day};
use crate::ui::{id, Item, Kind, Theme, Ui};
use crate::update::{self, Update};
use crate::window;
use std::time::Instant;

const PAD: f32 = 10.0;
const SIDE_W: f32 = 208.0;
const INSP_W: f32 = 272.0;
const DOCK_H: f32 = 64.0;
const ROW: f32 = 50.0;
/// So weit rückt der Inhalt einer Schleife in der Liste ein, und so viele Stufen gibt es höchstens.
const INDENT: f32 = 22.0;
const DEEPEST: usize = 5;

const SPEEDS: [f32; 7] = [0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0];

/// Zeichen aus Segoe Fluent Icons, soweit gfx::sym sie nicht schon kennt.
mod ic {
    pub use crate::gfx::sym::*;
    pub const FULL: char = '\u{E740}';
    pub const SHIELD: char = '\u{E7EF}';
    pub const TARGET: char = '\u{E81D}';
    pub const HISTORY: char = '\u{E81C}';
    pub const TURN: char = '\u{E89E}';
    pub const PATH: char = '\u{EDC6}';
    pub const PHONE: char = '\u{E8EA}';
    pub const NUMBER: char = '\u{E8EF}';
    pub const CHART: char = '\u{E9D2}';
    pub const TUNE: char = '\u{E9E9}';
    pub const SEND: char = '\u{E724}';
    pub const LIBRARY: char = '\u{E8F1}';
    pub const FLAG: char = '\u{E7C1}';
}

/// Montag bis Sonntag, kurz.
fn weekdays() -> [&'static str; 7] {
    [tr("Mo"), tr("Di"), tr("Mi"), tr("Do"), tr("Fr"), tr("Sa"), tr("So")]
}

fn mouse_buttons() -> [(&'static str, Button); 5] {
    [
    (tr("Links"), Button::Left),
    (tr("Rechts"), Button::Right),
    (tr("Mitte"), Button::Middle),
    (tr("Zurück"), Button::X1),
    (tr("Vorwärts"), Button::X2),
    ]
}

/// Was mit einem Treffer passieren kann.
fn on_found() -> [(&'static str, Found); 5] {
    [
        (tr("Anklicken"), Found::Click),
        (tr("Doppelklicken"), Found::DoubleClick),
        (tr("Rechtsklicken"), Found::RightClick),
        (tr("Maus hinbewegen"), Found::Move),
        (tr("Nichts, nur warten"), Found::Nothing),
    ]
}

fn rgb(c: [u8; 3]) -> C {
    C(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0)
}

fn item(icon: char, text: &str) -> Item {
    Item { icon, text: text.into(), danger: false, checked: false }
}

fn danger(text: &str) -> Item {
    Item { icon: ic::DELETE, text: text.into(), danger: true, checked: false }
}

fn look_of(a: &Action, t: &Theme) -> (char, C) {
    match a {
        Action::Click { .. } => (ic::MOUSE, t.mouse),
        Action::Drag { .. } => (ic::DRAG, t.mouse),
        Action::Path { .. } => (ic::PATH, t.mouse),
        Action::Scroll { .. } => (ic::SCROLL, t.mouse),
        Action::Look { .. } => (ic::TURN, t.mouse),
        Action::Key { .. } => (ic::KEYBOARD, t.gray),
        Action::Text { .. } => (ic::TEXT, t.teal),
        Action::Wait { .. } => (ic::WAIT, t.orange),
        Action::Image(_) => (ic::IMAGES, t.purple),
        Action::Color(_) => (ic::PALETTE, t.purple),
        Action::Branch(_) => (ic::BRANCH, t.green),
        Action::Notify { .. } => (ic::PHONE, t.teal),
        Action::Find(_) => (ic::SEARCH, t.purple),
        Action::Loop { .. } => (ic::REPEAT, t.green),
        Action::LoopEnd => (ic::UNDO, t.green),
        Action::Count(_) => (ic::FLAG, t.green),
    }
}

fn tile(ui: &mut Ui, r: R, a: &Action) {
    let (glyph, c) = look_of(a, &ui.t);
    let on = ui.t.on_color;
    ui.g.fill(r, 8.0, c);
    ui.g.icon(glyph, r, 15.0, on);
    if let Action::Color(s) = a {
        let (x, y) = (r.right() - 1.0, r.bottom() - 1.0);
        ui.g.circle(x, y, 7.0, C::hex(0xFFFFFF));
        ui.g.circle(x, y, 5.5, rgb(s.rgb));
    }
}

fn panel(ui: &mut Ui, r: R) {
    let (panel, hi, lo) = (ui.t.panel, ui.t.edge_hi, ui.t.edge_lo);
    ui.g.fill(r, 16.0, panel);
    ui.g.edge(r, 16.0, hi, lo);
}

/// Kleine Tastenkappe, rechtsbündig. Liefert ihre Breite.
fn keycap(ui: &mut Ui, right: f32, cy: f32, name: &str, c: C) -> f32 {
    let w = (ui.g.measure(name, 11.0, 600) + 14.0).max(24.0);
    let r = R::new(right - w, cy - 10.0, w, 20.0);
    let field = ui.t.field;
    ui.g.fill(r, 6.0, field);
    ui.g.stroke(r, 6.0, 1.0, c.a(0.3));
    ui.g.text(name, r, 11.0, 600, c, Al::C);
    w
}

/// Feld, das eine Taste zeigt und nach einem Klick die nächste gedrückte Taste nimmt.
fn key_field(ui: &mut Ui, kid: u64, r: R, name: &str, bad: bool) -> Option<(Key, Mods)> {
    let resp = ui.hit(kid, r);
    let live = ui.capturing() == Some(kid);
    let (blue, red, text, text2) = (ui.t.blue, ui.t.red, ui.t.text, ui.t.text2);
    let back = if resp.hover { ui.t.hover } else { ui.t.field };
    ui.g.fill(r, 9.0, back);
    if live {
        ui.g.stroke(r, 9.0, 2.0, blue);
        ui.g.text(tr("Drück eine Taste"), r, 13.0, 400, text2, Al::C);
    } else {
        if bad {
            ui.g.stroke(r, 9.0, 1.0, red);
        }
        ui.g.text(name, r.inset(6.0), 13.0, 600, text, Al::C);
        ui.tip(r, resp.hover, tr("Klick und drück dann die neue Taste"));
    }
    if resp.clicked && !live {
        ui.capture_key(kid);
    }
    ui.take_key(kid)
}

fn open_add_menu(ui: &mut Ui, x: f32, y: f32) {
    let items = vec![
        item(ic::MOUSE, tr("Mausklick")),
        item(ic::DRAG, tr("Ziehen")),
        item(ic::SCROLL, tr("Scrollen")),
        item(ic::KEYBOARD, tr("Taste")),
        item(ic::TEXT, tr("Text tippen")),
        item(ic::WAIT, tr("Warten")),
        item(ic::IMAGES, tr("Bild suchen")),
        item(ic::SEARCH, tr("Text suchen")),
        item(ic::PALETTE, tr("Farbe abwarten")),
        item(ic::NUMBER, tr("Zahl lesen")),
        item(ic::BRANCH, tr("Wenn-dann")),
        item(ic::REPEAT, tr("Schleife")),
        item(ic::FLAG, tr("Zähler")),
        item(ic::PHONE, tr("Nachricht aufs Handy")),
    ];
    ui.open_menu(id("addmenu", 0), x, y, items);
}

/// Beginnt einen Scrollbereich. Liefert die y-Position, an der der Inhalt anfängt.
fn scroll(ui: &mut Ui, sid: u64, r: R, content: f32) -> f32 {
    r.y - ui.scroll_begin(sid, r, content)
}

/// Beschriftete Felder untereinander. `hit` merkt sich, welches Feld geändert wurde.
struct Form<'a> {
    ui: &'a mut Ui,
    x: f32,
    w: f32,
    y: f32,
    seed: usize,
    hit: u64,
    /// Es gibt Schleifen, die man verlassen kann.
    loops: bool,
}

impl Form<'_> {
    fn id(&self, name: &str) -> u64 {
        id(name, self.seed)
    }

    fn row(&mut self, h: f32) -> R {
        let r = R::new(self.x, self.y, self.w, h);
        self.y += h + 12.0;
        r
    }

    fn halves(&mut self, h: f32) -> (R, R) {
        let r = self.row(h);
        let w = (r.w - 8.0) / 2.0;
        (R::new(r.x, r.y, w, h), R::new(r.x + w + 8.0, r.y, w, h))
    }

    fn label(&mut self, s: &str) {
        let c = self.ui.t.text2;
        self.ui.g.text(s, R::new(self.x, self.y, self.w, 16.0), 12.0, 400, c, Al::L);
        self.y += 20.0;
    }

    fn head(&mut self, s: &str) {
        let c = self.ui.t.text;
        self.ui.g.text(s, R::new(self.x, self.y, self.w, 18.0), 13.0, 600, c, Al::L);
        self.y += 28.0;
    }

    fn note(&mut self, s: &str, c: C) {
        let h = self.ui.g.para(s, R::new(self.x, self.y, self.w, 200.0), 12.0, 400, c, Al::L);
        self.y += h + 12.0;
    }

    fn rule(&mut self) {
        let c = self.ui.t.edge_lo;
        self.ui.g.fill(R::new(self.x, self.y + 2.0, self.w, 1.0), 0.0, c);
        self.y += 16.0;
    }

    fn mark(&mut self, name: &str, changed: bool) -> bool {
        if changed {
            self.hit = self.id(name);
        }
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn number(&mut self, name: &str, r: R, v: &mut f64, min: f64, max: f64, step: f64, unit: &str) -> bool {
        let n = self.id(name);
        let c = self.ui.number(n, r, v, min, max, step, unit);
        self.mark(name, c)
    }

    /// Zwei ganze Zahlen nebeneinander, X und Y.
    fn point(&mut self, name: &str, label: &str, x: &mut i32, y: &mut i32) {
        self.label(label);
        let (a, b) = self.halves(30.0);
        let (mut fx, mut fy) = (*x as f64, *y as f64);
        if self.number(&format!("{name}x"), a, &mut fx, -32768.0, 32767.0, 1.0, "X") {
            *x = fx.round() as i32;
        }
        if self.number(&format!("{name}y"), b, &mut fy, -32768.0, 32767.0, 1.0, "Y") {
            *y = fy.round() as i32;
        }
    }

    fn secs(&mut self, name: &str, label: &str, ms: &mut u64, max: f64) {
        self.label(label);
        let r = self.row(30.0);
        let mut v = *ms as f64 / 1000.0;
        if self.number(name, r, &mut v, 0.0, max, 0.1, tr("s")) {
            *ms = (v * 1000.0).round().max(0.0) as u64;
        }
    }

    fn choose<T: Copy + PartialEq>(&mut self, name: &str, label: &str, opts: &[(&str, T)], v: &mut T) {
        self.label(label);
        let r = self.row(30.0);
        let names: Vec<&str> = opts.iter().map(|o| o.0).collect();
        let mut sel = opts.iter().position(|o| o.1 == *v).unwrap_or(0);
        let n = self.id(name);
        let c = self.ui.dropdown(n, r, &names, &mut sel);
        if self.mark(name, c) {
            *v = opts[sel.min(opts.len() - 1)].1;
        }
    }

    fn seg<T: Copy + PartialEq>(&mut self, name: &str, label: &str, opts: &[(&str, T)], v: &mut T) -> bool {
        self.label(label);
        let r = self.row(30.0);
        let names: Vec<&str> = opts.iter().map(|o| o.0).collect();
        let mut sel = opts.iter().position(|o| o.1 == *v).unwrap_or(0);
        let n = self.id(name);
        let c = self.ui.segmented(n, r, &names, &mut sel);
        if self.mark(name, c) {
            *v = opts[sel.min(opts.len() - 1)].1;
        }
        c
    }

    /// Überschrift eines Abschnitts mit Schalter.
    fn switch(&mut self, name: &str, label: &str, v: &mut bool) -> bool {
        let mut r = self.row(24.0);
        let t = r.cut_right(40.0);
        let (n, c) = (self.id(name), self.ui.t.text);
        self.ui.g.text(label, r, 13.0, 600, c, Al::L);
        let ch = self.ui.toggle(n, t, v);
        self.y -= 4.0;
        self.mark(name, ch)
    }

    /// Uhrzeit in zwei Feldern.
    fn clock(&mut self, name: &str, label: &str, minute: &mut u32) {
        self.label(label);
        let (a, b) = self.halves(30.0);
        let (mut h, mut m) = ((*minute / 60) as f64, (*minute % 60) as f64);
        let one = self.number(&format!("{name}h"), a, &mut h, 0.0, 23.0, 1.0, tr("h"));
        let two = self.number(&format!("{name}m"), b, &mut m, 0.0, 59.0, 1.0, tr("min"));
        if one || two {
            *minute = (h.round() as u32).min(23) * 60 + (m.round() as u32).min(59);
        }
    }

    /// Sieben kleine Knöpfe für die Wochentage, Montag ist Bit 0.
    fn days(&mut self, name: &str, days: &mut u8) {
        let r = self.row(30.0);
        let w = (r.w - 6.0 * 4.0) / 7.0;
        let (blue, field, hover, text, on) = (self.ui.t.blue, self.ui.t.field, self.ui.t.hover, self.ui.t.text, self.ui.t.on_accent);
        for (i, day) in weekdays().into_iter().enumerate() {
            let b = R::new(r.x + i as f32 * (w + 4.0), r.y, w, r.h);
            let n = format!("{name}{i}");
            let resp = self.ui.hit(self.id(&n), b);
            let set = *days >> i & 1 == 1;
            self.ui.g.fill(b, 9.0, if set { blue } else if resp.hover { hover } else { field });
            self.ui.g.text(day, b, 12.0, 600, if set { on } else { text }, Al::C);
            if resp.clicked {
                *days ^= 1 << i;
                self.mark(&n, true);
            }
        }
    }

    fn toggle(&mut self, name: &str, label: &str, v: &mut bool) -> bool {
        let mut r = self.row(24.0);
        let t = r.cut_right(40.0);
        let (n, c) = (self.id(name), self.ui.t.text);
        self.ui.g.text(label, r, 13.0, 400, c, Al::L);
        let ch = self.ui.toggle(n, t, v);
        self.mark(name, ch)
    }

    fn share(&mut self, name: &str, label: &str, v: &mut f32, min: f32, max: f32) -> bool {
        let r = R::new(self.x, self.y, self.w, 16.0);
        let (c, c2) = (self.ui.t.text, self.ui.t.text2);
        self.ui.g.text(label, r, 12.0, 400, c2, Al::L);
        self.ui.g.text(&percent(*v), r, 12.0, 600, c, Al::R);
        self.y += 20.0;
        let r = self.row(20.0);
        let n = self.id(name);
        let ch = self.ui.slider(n, r, v, min, max);
        self.mark(name, ch)
    }

    fn button(&mut self, name: &str, icon: char, label: &str) -> bool {
        let r = self.row(32.0);
        let n = self.id(name);
        self.ui.button(n, r, Some(icon), label, Kind::Plain)
    }

    fn buttons(&mut self, a: (&str, char, &str), b: (&str, char, &str)) -> (bool, bool) {
        let (ra, rb) = self.halves(32.0);
        let (ia, ib) = (self.id(a.0), self.id(b.0));
        let icon = |c: char| (c != '\0').then_some(c);
        (self.ui.button(ia, ra, icon(a.1), a.2, Kind::Plain), self.ui.button(ib, rb, icon(b.1), b.2, Kind::Plain))
    }

    /// Wie lange gewartet wird und was danach ohne Treffer passiert.
    fn waiting(&mut self, timeout: &mut Option<u64>, missing: &mut Missing, otherwise: &str) {
        let mut limited = timeout.is_some();
        if self.seg("lim", tr("Wartezeit"), &[(tr("Höchstens"), true), (tr("Unbegrenzt"), false)], &mut limited) {
            *timeout = limited.then_some(10_000);
        }
        let Some(ms) = timeout else { return };
        self.y -= 4.0;
        let r = self.row(30.0);
        let mut v = *ms as f64 / 1000.0;
        if self.number("limit", r, &mut v, 0.0, 86_400.0, 1.0, tr("s")) {
            *ms = (v * 1000.0).round().max(0.0) as u64;
        }
        self.next(missing, otherwise, tr("Makro stoppen"));
    }

    /// Auswahl, wie es weitergeht.
    fn next(&mut self, missing: &mut Missing, label: &str, stop: &str) {
        const KINDS: [Missing; 5] = [Missing::Continue, Missing::Skip(1), Missing::NextRound, Missing::Stop, Missing::LeaveLoop];
        let was = match missing {
            Missing::Continue => 0,
            Missing::Skip(_) => 1,
            Missing::NextRound => 2,
            Missing::Stop => 3,
            Missing::LeaveLoop => 4,
        };
        let mut kind = was;
        let mut opts = vec![(tr("Einfach weitermachen"), 0), (tr("Schritte überspringen"), 1), (tr("Von vorn beginnen"), 2), (stop, 3)];
        if self.loops || was == 4 {
            opts.push((tr("Schleife verlassen"), 4));
        }
        self.choose("miss", label, &opts, &mut kind);
        if kind != was {
            *missing = KINDS[kind];
        }
        if let Missing::Skip(n) = missing {
            self.label(tr("So viele Schritte überspringen"));
            let r = self.row(30.0);
            let mut v = *n as f64;
            if self.number("skip", r, &mut v, 1.0, 999.0, 1.0, "") {
                *n = v.round().max(1.0) as u32;
            }
        }
    }

    /// Welcher Ablauf dann einmal läuft. true: Es soll ein neuer entstehen.
    fn run_choice(&mut self, name: &str, run: &mut Option<String>, targets: &[(String, String)]) -> bool {
        let lost = run.as_ref().is_some_and(|r| !targets.iter().any(|t| t.0 == *r));
        let mut names: Vec<&str> = targets.iter().map(|t| t.1.as_str()).collect();
        names.extend([tr("Nichts, einfach weiter"), tr("Neuer Ablauf …")]);
        let mut sel = match &run {
            None => targets.len(),
            Some(r) => targets.iter().position(|t| t.0 == **r).unwrap_or(targets.len() + 2),
        };
        if lost {
            names.push(tr("Gelöschter Ablauf"));
        }
        self.label(tr("Dann startet"));
        let r = self.row(30.0);
        let rid = self.id(name);
        let changed = self.ui.dropdown(rid, r, &names, &mut sel);
        let mut fresh = false;
        if self.mark(name, changed) {
            if sel < targets.len() {
                *run = Some(targets[sel].0.clone());
            } else if sel == targets.len() {
                *run = None;
            } else {
                fresh = sel == targets.len() + 1;
            }
        }
        if lost {
            let red = self.ui.t.red;
            self.y -= 4.0;
            let y = self.y;
            self.note(tr("Diesen Ablauf gibt es nicht mehr. Wähl einen anderen."), red);
            self.y = y + 46.0;
        }
        fresh
    }

    fn tolerance(&mut self, name: &str, v: &mut u8) {
        let mut share = *v as f32 / 255.0;
        if self.share(name, tr("Erlaubte Abweichung"), &mut share, 0.0, 0.5) {
            *v = (share * 255.0).round() as u8;
        }
    }
}

/// Breite eines Reiters, von dem nur das Symbol übrig ist.
const TAB_ICON: f32 = 34.0;

/// Reiter zeigen ihren Namen ganz oder gar nicht, ein Rest wie "Ne…" hilft niemandem.
/// Hauptablauf und offener Reiter behalten ihn am längsten.
fn tab_widths(want: &[f32], open: usize, space: f32) -> Vec<f32> {
    let keeps = |i: usize| i == 0 || i == open;
    let mut w: Vec<f32> = want.iter().enumerate().map(|(i, w)| if keeps(i) { *w } else { w.min(TAB_ICON) }).collect();
    let mut left = space - w.iter().sum::<f32>();
    for i in 0..w.len() {
        let more = want[i] - w[i];
        if more <= left {
            (w[i], left) = (want[i], left - more);
        }
    }
    let k = (space / w.iter().sum::<f32>()).min(1.0);
    w.iter().map(|x| x * k).collect()
}

/// Zeilen einer Einstellungsgruppe.
struct Page {
    x: f32,
    w: f32,
    y: f32,
    row: f32,
    first: bool,
}

impl Page {
    /// Überschrift, Knopf zum Zurücksetzen und die Fläche für n Zeilen.
    fn group(&mut self, ui: &mut Ui, n: usize, title: &str, rows: usize) -> bool {
        let c = ui.t.text2;
        ui.g.text(title, R::new(self.x + 16.0, self.y, 300.0, 24.0), 12.0, 600, c, Al::L);
        let reset = ui.button(id("setreset", n), R::new(self.x + self.w - 104.0, self.y - 1.0, 104.0, 26.0), None, tr("Zurücksetzen"), Kind::Quiet);
        self.y += 28.0;
        panel(ui, R::new(self.x, self.y, self.w, rows as f32 * 54.0));
        self.row = self.y;
        self.first = true;
        self.y += rows as f32 * 54.0 + 18.0;
        reset
    }

    /// Titel und Erklärung links, liefert rechts Platz für ein Bedienelement.
    fn line(&mut self, ui: &mut Ui, title: &str, sub: &str, w: f32, h: f32) -> R {
        let r = R::new(self.x + 16.0, self.row, self.w - 32.0, 54.0);
        let (text, text2, lo) = (ui.t.text, ui.t.text2, ui.t.edge_lo);
        if !std::mem::take(&mut self.first) {
            ui.g.fill(R::new(r.x, r.y, r.w, 1.0), 0.0, lo);
        }
        self.row += 54.0;
        let l = r.w - w - 14.0;
        ui.g.text(title, R::new(r.x, r.y + 9.0, l, 19.0), 13.0, 600, text, Al::L);
        ui.g.text(sub, R::new(r.x, r.y + 27.0, l, 17.0), 12.0, 400, text2, Al::L);
        R::new(r.right() - w, r.cy() - h / 2.0, w, h)
    }

    fn toggle(&mut self, ui: &mut Ui, name: &str, title: &str, sub: &str, v: &mut bool) -> bool {
        let r = self.line(ui, title, sub, 40.0, 24.0);
        ui.toggle(id(name, 0), r, v)
    }

    #[allow(clippy::too_many_arguments)]
    fn number(&mut self, ui: &mut Ui, name: &str, title: &str, sub: &str, v: &mut f64, min: f64, max: f64, step: f64, unit: &str) -> bool {
        let r = self.line(ui, title, sub, 96.0, 30.0);
        ui.number(id(name, 0), r, v, min, max, step, unit)
    }

    fn seg<T: Copy + PartialEq>(&mut self, ui: &mut Ui, name: &str, title: &str, sub: &str, opts: &[(&str, T)], v: &mut T) -> bool {
        let r = self.line(ui, title, sub, 210.0, 30.0);
        let names: Vec<&str> = opts.iter().map(|o| o.0).collect();
        let mut sel = opts.iter().position(|o| o.1 == *v).unwrap_or(0);
        let c = ui.segmented(id(name, 0), r, &names, &mut sel);
        *v = opts[sel.min(opts.len() - 1)].1;
        c
    }
}

impl App {
    pub fn frame(&mut self, ui: &mut Ui, w: f32, h: f32) {
        self.again = false;
        self.solid.clear();
        for p in std::mem::take(&mut self.stale) {
            ui.g.forget_image(&p);
        }
        self.tick();
        let before = self.look();
        match self.shape {
            Shape::Main => self.main_view(ui, w, h),
            Shape::Pill => self.pill_view(ui, w, h),
            Shape::Small => self.small_view(ui, w, h),
        }
        // Ein Klick kann etwas ändern, das in diesem Bild schon gezeichnet ist.
        self.again |= before != self.look();
        self.watch_changes();
    }

    /// Alles, was eine Bedienung ändern kann und woanders zu sehen ist.
    fn look(&self) -> impl PartialEq {
        let d = &self.doc;
        let toast = self.toast.as_ref().map(|t| t.until);
        let rest = (self.options, self.span, self.autostart, self.config.clone());
        (d.version, d.cur, d.track, d.sel.clone(), self.view, toast, self.rename, self.pic.clone(), self.reveal, self.settings.clone(), rest)
    }

    fn main_view(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let full = R::new(0.0, 0.0, w, h);
        let rad = self.shape.radius();
        ui.backdrop(full, rad);

        self.keys(ui);
        let mut body = full.inset(PAD);
        let side = body.cut_left(SIDE_W);
        body.cut_left(PAD);
        let dock_w = body.w.min(700.0);
        let dock = R::new(body.cx() - dock_w / 2.0, body.bottom() - 4.0 - DOCK_H, dock_w, DOCK_H);
        let editing = self.view == View::Macro;
        if editing {
            ui.block(dock);
        }
        let toast = self.toast_rect(ui, body, if editing { dock.y } else { body.bottom() });
        if let Some(r) = toast {
            ui.block(r);
        }

        self.sidebar(ui, side);
        match self.view {
            View::Macro => self.editor(ui, body, dock),
            View::Configs => self.configs_view(ui, body),
            View::Pics => self.pics_view(ui, body),
            View::Stats => self.stats_view(ui, body),
            View::Log => self.log_view(ui, body),
            View::Settings => self.settings_view(ui, body),
        }

        ui.layer(1);
        if editing {
            self.dock(ui, dock);
        }
        if let Some(r) = toast {
            self.toast_view(ui, r);
        }
        let (hi, lo) = (ui.t.edge_hi, ui.t.edge_lo);
        ui.g.edge(full, rad, hi, lo);
    }

    fn keys(&mut self, ui: &mut Ui) {
        if self.view != View::Macro || self.rename.is_some() || ui.editing() || ui.capturing().is_some() {
            return;
        }
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        if ui.shortcut(b'Z' as u16, ctrl) {
            self.undo();
        }
        if ui.shortcut(b'Y' as u16, ctrl) || ui.shortcut(b'Z' as u16, Mods { shift: true, ..ctrl }) {
            self.redo();
        }
        if ui.shortcut(b'D' as u16, ctrl) {
            self.doc.duplicate_selected();
            self.reveal = self.doc.sel.last().copied();
        }
        if ui.shortcut(b'A' as u16, ctrl) {
            self.doc.select_all();
        }
        let shift = ui.mods.shift;
        for (vk, d) in [(0x26, -1), (0x28, 1)] {
            if ui.key_pressed(vk) {
                self.reveal = self.doc.arrow(d, shift).or(self.reveal);
            }
        }
        if ui.key_pressed(0x2E) && self.doc.remove_selected() > 0 {
            self.reveal = self.doc.sel.first().copied();
        }
        if ui.key_pressed(0x1B) {
            self.doc.clear_sel();
            self.options = false;
        }
    }

    fn undo(&mut self) {
        self.doc.undo();
        self.toast = None;
    }

    fn redo(&mut self) {
        self.doc.redo();
        self.toast = None;
    }

    // Seitenleiste

    fn lights(&mut self, ui: &mut Ui, x: f32, y: f32) {
        let zone = R::new(x - 4.0, y - 4.0, 64.0, 22.0);
        self.solid.push(zone);
        let over = zone.contains(ui.mx, ui.my);
        let idle = ui.t.press;
        let sign = C::hex(0x000000).a(0.6);
        let all = [(0xFF5F57, tr("Schließen"), Cmd::Close), (0xFEBC2E, tr("Minimieren"), Cmd::Minimize), (0x28C840, tr("Als Pille zeigen"), Cmd::Pill(true))];
        for (i, (c, name, cmd)) in all.into_iter().enumerate() {
            let r = R::new(x + i as f32 * 20.0 - 4.0, y - 4.0, 20.0, 20.0);
            let resp = ui.hit(id("light", i), r);
            let (cx, cy) = (r.cx(), r.cy());
            ui.g.circle(cx, cy, 6.0, if self.active || over { C::hex(c) } else { idle });
            if over {
                match i {
                    0 => {
                        ui.g.line(cx - 2.4, cy - 2.4, cx + 2.4, cy + 2.4, 1.3, sign);
                        ui.g.line(cx - 2.4, cy + 2.4, cx + 2.4, cy - 2.4, 1.3, sign);
                    }
                    1 => ui.g.line(cx - 3.0, cy, cx + 3.0, cy, 1.4, sign),
                    _ => ui.g.fill(R::new(cx - 3.5, cy - 1.5, 7.0, 3.0), 1.5, sign),
                }
            }
            ui.tip(r, resp.hover, name);
            if resp.clicked {
                self.cmds.push(cmd);
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, r: R) {
        let (text, text2, press, hover) = (ui.t.text, ui.t.text2, ui.t.press, ui.t.hover);
        panel(ui, r);
        self.lights(ui, r.x + 14.0, r.y + 14.0);

        let mut c = r;
        c.cut_top(44.0);
        let mut head = c.cut_top(32.0);
        head.cut_left(16.0);
        head.cut_right(8.0);
        let plus = head.cut_right(28.0).center(28.0, 28.0);
        self.solid.push(plus);
        ui.g.text(tr("Makros"), head, 12.0, 600, text2, Al::L);
        if ui.icon_button(id("newmacro", 0), plus, ic::ADD, tr("Neues Makro oder importieren")) {
            let items = vec![item(ic::ADD, tr("Neues Makro")), item(ic::IMPORT, tr("Aus Datei importieren"))];
            ui.open_menu(id("newmenu", 0), plus.x, plus.bottom() + 4.0, items);
        }
        match ui.take_menu(id("newmenu", 0)) {
            Some(0) => {
                ui.blur();
                self.doc.new_macro();
                self.open_view(View::Macro);
            }
            Some(1) => self.cmds.push(Cmd::ImportMacro),
            _ => {}
        }

        let mut foot = c.cut_bottom(5.0 * 36.0 + 12.0);
        foot.cut_top(4.0);
        if let Update::Ready(v) = &self.update {
            let b = c.cut_bottom(40.0);
            let b = R::new(b.x + 8.0, b.y + 4.0, b.w - 16.0, 32.0);
            if ui.button(id("update", 0), b, Some(ic::REFRESH), &tf!("Auf {} aktualisieren", v), Kind::Primary) {
                self.cmds.push(Cmd::Restart);
            }
        }
        c.cut_top(4.0);
        let n = self.doc.macros.len();
        let sid = id("macros", 0);
        let y0 = scroll(ui, sid, c, n as f32 * 48.0 + 8.0);
        let mut open = None;
        for i in 0..n {
            let row = R::new(c.x + 8.0, y0 + i as f32 * 48.0, c.w - 16.0, 46.0);
            if row.bottom() < c.y || row.y > c.bottom() {
                continue;
            }
            let resp = ui.hit(id("macro", i), row);
            let on = i == self.doc.cur && self.view == View::Macro;
            if on {
                ui.g.fill(row, 12.0, press);
            } else if resp.hover {
                ui.g.fill(row, 12.0, hover);
            }
            let m = &self.doc.macros[i];
            let mut t = R::new(row.x + 10.0, row.y + 5.0, row.w - 20.0, 19.0);
            if let Some(vk) = m.hotkey {
                let c = if self.hot_failed.contains(&vk) { ui.t.red } else { text2 };
                let used = keycap(ui, t.right(), row.cy(), &vk_name(vk), c);
                t.w -= used + 8.0;
            }
            let name = if m.name.trim().is_empty() { tr("Ohne Namen") } else { &m.name };
            ui.g.text(name, t, 13.0, if on { 600 } else { 400 }, text, Al::L);
            let steps = m.tracks[0].steps.len();
            let mut line = if steps == 0 { tr("Noch leer").into() } else { plural(steps, "Schritt|Schritte") };
            if side_count(m) > 0 {
                line += &tf!(", {} nebenbei", side_count(m));
            }
            ui.g.text(&line, t.offset(0.0, 18.0), 11.0, 400, text2, Al::L);
            if resp.clicked {
                open = Some(i);
            }
            if resp.right {
                self.menu_at = i;
                let items = vec![
                    item(ic::COPY, tr("Duplizieren")),
                    item(ic::SAVE, tr("In den Configs speichern")),
                    item(ic::EXPORT, tr("Exportieren")),
                    danger(tr("Löschen")),
                ];
                ui.open_menu(id("macromenu", 0), ui.mx, ui.my, items);
            }
        }
        ui.scroll_end();
        if let Some(i) = open {
            ui.blur();
            self.doc.open(i);
            self.open_view(View::Macro);
        }
        match ui.take_menu(id("macromenu", 0)) {
            Some(0) => {
                self.doc.duplicate_macro(self.menu_at);
                ui.scroll_to(sid, self.doc.cur as f32 * 48.0, 48.0);
                self.open_view(View::Macro);
            }
            Some(1) => {
                ui.blur();
                self.save_config(self.menu_at);
            }
            Some(2) => self.cmds.push(Cmd::Export(self.menu_at)),
            Some(3) if self.menu_at < self.doc.macros.len() => {
                let name = self.doc.macros[self.menu_at].name.clone();
                self.doc.delete_macro(self.menu_at);
                self.show(Tone::Info, tf!("„{}“ gelöscht.", name), Some((tr("Rückgängig"), Act::Undo)));
            }
            _ => {}
        }

        let all = [
            (View::Configs, ic::LIBRARY, tr("Configs")),
            (View::Pics, ic::IMAGES, tr("Bilder")),
            (View::Stats, ic::CHART, tr("Statistik")),
            (View::Log, ic::HISTORY, tr("Protokoll")),
            (View::Settings, ic::SETTINGS, tr("Einstellungen")),
        ];
        for (i, (v, glyph, name)) in all.into_iter().enumerate() {
            let row = R::new(foot.x + 8.0, foot.y + i as f32 * 36.0, foot.w - 16.0, 34.0);
            let resp = ui.hit(id("nav", i), row);
            if self.view == v {
                ui.g.fill(row, 12.0, press);
            } else if resp.hover {
                ui.g.fill(row, 12.0, hover);
            }
            ui.g.icon(glyph, R::new(row.x + 8.0, row.y, 20.0, row.h), 15.0, text2);
            ui.g.text(name, R::new(row.x + 36.0, row.y, row.w - 44.0, row.h), 13.0, if self.view == v { 600 } else { 400 }, text, Al::L);
            if resp.clicked {
                ui.blur();
                self.open_view(if self.view == v { View::Macro } else { v });
            }
        }
    }

    // Kopfzeile, Reiter und Liste

    fn editor(&mut self, ui: &mut Ui, mut r: R, dock: R) {
        let head = r.cut_top(HEAD_H);
        self.header(ui, head);
        self.options &= self.doc.sel.is_empty();
        let insp = (self.options || !self.doc.sel.is_empty()).then(|| {
            let mut p = r.cut_right(INSP_W);
            r.cut_right(PAD);
            p.h = dock.y - PAD - p.y;
            p
        });
        let tabs = r.cut_top(32.0);
        self.tabs(ui, tabs);
        if self.doc.track > 0 {
            let line = match self.doc.trk().mode {
                TrackMode::Side => tr("Läuft in Dauerschleife, solange der Hauptablauf läuft."),
                TrackMode::OnCall => tr("Läuft einmal durch, wenn ein Wenn-dann-Schritt ihn startet."),
            };
            let c = ui.t.text2;
            let mut t = r.cut_top(26.0);
            t.cut_left(12.0);
            ui.g.text(line, t, 12.0, 400, c, Al::L);
        }
        r.cut_top(6.0);
        if self.doc.steps().is_empty() {
            r.h = dock.y - r.y;
            self.empty(ui, r);
        } else {
            self.list(ui, r, dock);
        }
        self.add_menu(ui);
        if let Some(p) = insp {
            match self.doc.sel.len() {
                0 => self.options_panel(ui, p),
                1 => self.inspector(ui, p),
                _ => self.inspector_many(ui, p),
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, r: R) {
        let (text2, text3) = (ui.t.text2, ui.t.text3);
        let cur = self.doc.cur;
        let mut a = R::new(r.x, r.y + 4.0, r.w, 34.0);
        let label = tr("Schritt hinzufügen");
        let add = a.cut_right(ui.g.measure(label, 13.0, 600) + 46.0);
        a.cut_right(8.0);
        let redo = a.cut_right(34.0);
        let undo = a.cut_right(34.0);
        a.cut_right(8.0);
        self.solid.extend([add, redo, undo]);
        self.macro_key(ui, &mut a);

        // Titel nur so breit wie nötig, der Rest der Kopfzeile bewegt das Fenster.
        let mut name = self.doc.mac().name.clone();
        let tid = id("title", cur);
        let title = R::new(a.x, a.y, (ui.g.measure(&name, 22.0, 600) + 34.0).clamp(140.0, a.w.max(140.0)), 34.0);
        self.solid.push(title);
        if ui.title_field(tid, title, &mut name, 22.0) {
            self.doc.change(tid, |m| m.name = name);
        }

        let chip = self.target_chip(ui, R::new(r.x + 4.0, r.y + 41.0, 260.0, 24.0));
        let line = summary(self.doc.trk(), self.doc.mac().repeat.speed);
        let mut tools = R::new(r.x, chip.y, r.w, chip.h);
        let (opts, options, hover) = self.tool(ui, &mut tools, "options", ic::TUNE, tr("Optionen"), self.options);
        let (exp, export, _) = self.tool(ui, &mut tools, "export", ic::EXPORT, tr("Exportieren"), false);
        ui.g.text(&line, R::new(chip.right() + 8.0, chip.y, exp.x - chip.right() - 16.0, chip.h), 12.0, 400, text2, Al::L);
        // Ein Punkt heißt: Hier ist etwas eingeschaltet, das man sonst nicht sieht.
        let m = self.doc.mac();
        if m.guard.on || m.plan.on || m.next.is_some() || m.fit.is_some_and(|f| f.mode != FitMode::Off) {
            let blue = ui.t.blue;
            ui.g.circle(opts.x + 23.0, opts.y + 7.0, 3.0, blue);
        }
        ui.tip(opts, hover, tr("Hilfe beim Festhängen, Fenstergröße, Zeitplan"));
        if options {
            ui.blur();
            self.options = !self.options;
            self.doc.clear_sel();
        }
        if export {
            ui.blur();
            let items = vec![
                item(ic::EXPORT, tr("Als Datei speichern")),
                item(ic::SAVE, tr("In den Configs speichern")),
                item(ic::FOLDER, tr("Alle Makros exportieren")),
            ];
            ui.open_menu(id("exportmenu", 0), exp.x, exp.bottom() + 6.0, items);
        }
        match ui.take_menu(id("exportmenu", 0)) {
            Some(0) => self.cmds.push(Cmd::Export(cur)),
            Some(1) => self.save_config(cur),
            Some(2) => self.cmds.push(Cmd::ExportAll),
            _ => {}
        }

        let history = [
            (undo, ic::UNDO, tr("Rückgängig (Strg + Z)"), self.doc.can_undo()),
            (redo, ic::REDO, tr("Wiederholen (Strg + Y)"), self.doc.can_redo()),
        ];
        for (i, (rc, glyph, tip, on)) in history.into_iter().enumerate() {
            if !on {
                ui.g.icon(glyph, rc, 14.0, text3.a(text3.3 * 0.6));
            } else if ui.icon_button(id("history", i), rc, glyph, tip) {
                ui.blur();
                if i == 0 { self.undo() } else { self.redo() }
            }
        }
        if ui.button(id("add", 0), add, Some(ic::ADD), label, Kind::Plain) {
            open_add_menu(ui, add.x, add.bottom() + 6.0);
        }
    }

    /// Kleiner Knopf der zweiten Kopfzeile am rechten Rand von `a`. Liefert Platz, Klick und ob die Maus darauf steht.
    fn tool(&mut self, ui: &mut Ui, a: &mut R, name: &str, icon: char, label: &str, on: bool) -> (R, bool, bool) {
        let b = a.cut_right(ui.g.measure(label, 12.0, 600) + 38.0);
        a.cut_right(4.0);
        self.solid.push(b);
        let resp = ui.hit(id(name, 0), b);
        if on || resp.hover {
            let c = if on { ui.t.press } else { ui.t.hover };
            ui.g.fill(b, 9.0, c);
        }
        let c = if on { ui.t.text } else { ui.t.text2 };
        ui.g.icon(icon, R::new(b.x + 8.0, b.y, 14.0, b.h), 12.0, c);
        ui.g.text(label, R::new(b.x + 28.0, b.y, b.w - 30.0, b.h), 12.0, 600, c, Al::L);
        (b, resp.clicked, resp.hover)
    }

    /// Eigene globale Taste des Makros, am rechten Rand von `a`.
    fn macro_key(&mut self, ui: &mut Ui, a: &mut R) {
        let cur = self.doc.cur;
        let hot = self.doc.mac().hotkey;
        let kid = id("mackey", cur);
        let live = ui.capturing() == Some(kid);
        let name = hot.map_or(tr("Eigene Taste").to_string(), vk_name);
        let kw = if live { 132.0 } else { (ui.g.measure(&name, 13.0, 600) + 28.0).clamp(44.0, 132.0) };
        let key = a.cut_right(kw).center(kw, 30.0);
        a.cut_right(12.0);
        self.solid.push(key);
        if hot.is_some() && !live {
            let failed = hot.is_some_and(|vk| self.hot_failed.contains(&vk));
            let resp = ui.hit(id("mackeyset", cur), key);
            let (c, back) = (if failed { ui.t.red } else { ui.t.text }, if resp.hover { ui.t.hover } else { ui.t.field });
            ui.g.fill(key, 9.0, back);
            ui.g.stroke(key, 9.0, 1.0, c.a(0.25));
            ui.g.text(&name, key.inset(6.0), 13.0, 600, c, Al::C);
            let tip = if failed { tr("Diese Taste gehört schon einem anderen Programm") } else { tr("Startet und stoppt dieses Makro von überall") };
            ui.tip(key, resp.hover, tip);
            if resp.clicked {
                let items = vec![item(ic::EDIT, tr("Andere Taste")), danger(tr("Taste entfernen"))];
                ui.open_menu(id("mackeymenu", 0), key.x, key.bottom() + 6.0, items);
            }
        } else if let Some((k, _)) = key_field(ui, kid, key, &name, false) {
            let own = Hot::Macro(self.doc.mac().id.clone());
            if self.accept_hotkey(k.vk, &own) {
                self.doc.change(0, |m| m.hotkey = Some(k.vk));
                self.say(Tone::Good, tf!("{} startet und stoppt jetzt dieses Makro, auch wenn LazyLoop zu ist.", vk_name(k.vk)));
            }
        }
        match ui.take_menu(id("mackeymenu", 0)) {
            Some(0) => ui.capture_key(kid),
            Some(1) => {
                self.doc.change(0, |m| m.hotkey = None);
            }
            _ => {}
        }
    }

    /// Wofür das Makro gilt: ganzer Bildschirm oder ein Fenster. Liefert die belegte Fläche.
    fn target_chip(&mut self, ui: &mut Ui, r: R) -> R {
        let (text2, hover) = (ui.t.text2, ui.t.hover);
        let now = self.doc.mac().target.clone();
        let (glyph, name) = match &now {
            Some(t) => (ic::WINDOW, tf!("Nur „{}“", target_name(t))),
            None => (ic::SCREEN, tr("Ganzer Bildschirm").to_string()),
        };
        let mut c = r;
        c.w = (ui.g.measure(&name, 12.0, 600) + 52.0).min(r.w);
        self.solid.push(c);
        let resp = ui.hit(id("target", 0), c);
        if resp.hover {
            ui.g.fill(c, 9.0, hover);
        }
        ui.g.icon(glyph, R::new(c.x + 8.0, c.y, 14.0, c.h), 12.0, text2);
        ui.g.text(&name, R::new(c.x + 28.0, c.y, c.w - 48.0, c.h), 12.0, 600, text2, Al::L);
        ui.g.icon(ic::CHEVRON_DOWN, R::new(c.right() - 18.0, c.y + 1.0, 10.0, c.h), 8.0, text2);
        ui.tip(c, resp.hover, tr("Wähl, wo gesucht und geklickt wird"));
        if resp.clicked {
            ui.blur();
            self.targets = window::list();
            self.targets.truncate(14);
            let mut items = vec![Item { icon: ic::SCREEN, text: tr("Ganzer Bildschirm").into(), danger: false, checked: now.is_none() }];
            for t in &self.targets {
                let checked = now.as_ref().is_some_and(|n| n.exe.eq_ignore_ascii_case(&t.exe) && n.title == t.title);
                items.push(Item { icon: ic::WINDOW, text: target_name(t), danger: false, checked });
            }
            ui.open_menu(id("targetmenu", 0), c.x, c.bottom() + 6.0, items);
        }
        if let Some(n) = ui.take_menu(id("targetmenu", 0)) {
            let new = n.checked_sub(1).and_then(|n| self.targets.get(n).cloned());
            self.set_target(new);
        }
        c
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        let Some(n) = ui.take_menu(id("addmenu", 0)) else { return };
        ui.blur();
        match n {
            0 => self.cmds.push(Cmd::Pick(Pick::NewClick)),
            1 => self.cmds.push(Cmd::Pick(Pick::NewDrag)),
            2 => self.add(Action::Scroll { notches: -3, horizontal: false, at: None }),
            3 => self.add_key(),
            4 => {
                self.add(Action::Text { text: String::new(), per_char_ms: 30 });
                self.after = Some(After::Type);
            }
            5 => self.add(Action::Wait { ms: 1000, random_ms: 0 }),
            6 => self.cmds.push(Cmd::Pick(Pick::NewImage)),
            7 => self.add_find(),
            8 => self.cmds.push(Cmd::Pick(Pick::NewColor)),
            9 => self.cmds.push(Cmd::Pick(Pick::NewNumber)),
            10 => self.add_branch(),
            11 => self.add_loop(true),
            12 => self.add_count(),
            _ => self.add_notify(),
        }
    }

    fn tabs(&mut self, ui: &mut Ui, r: R) {
        let (text, text2, press, hover) = (ui.t.text, ui.t.text2, ui.t.press, ui.t.hover);
        let names: Vec<(String, TrackMode)> = self.doc.mac().tracks.iter().map(|t| (t.name.clone(), t.mode)).collect();
        let want: Vec<f32> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (ui.g.measure(&n.0, 13.0, 600) + if i == 0 { 26.0 } else { 46.0 }).min(190.0))
            .collect();
        // Wird es eng, verliert zuerst der Plus-Knopf seine Beschriftung.
        let (all, gaps) = (want.iter().sum::<f32>(), 4.0 * names.len() as f32);
        let full = ui.g.measure(tr("Ablauf"), 13.0, 600) + 44.0;
        let wide = all + gaps + full <= r.w;
        let plus_w = if wide { full } else { 38.0 };
        let widths = tab_widths(&want, self.doc.track, r.w - plus_w - gaps);
        let mut x = r.x;
        for (i, (name, mode)) in names.iter().enumerate() {
            let t = R::new(x, r.y, widths[i], 30.0);
            x += t.w + 4.0;
            if let Some((n, started)) = self.rename.filter(|x| x.0 == i) {
                self.rename_field(ui, R::new(t.x, t.y, t.w.max(130.0), t.h), n, started);
                x = x.max(t.x + 134.0);
                continue;
            }
            let resp = ui.hit(id("tab", i), t);
            let on = i == self.doc.track;
            if on {
                ui.g.fill(t, 15.0, press);
            } else if resp.hover {
                ui.g.fill(t, 15.0, hover);
            }
            let c = if on { text } else { text2 };
            let weight = if on { 600 } else { 400 };
            if i > 0 && t.w <= TAB_ICON {
                ui.g.icon(if *mode == TrackMode::Side { ic::REPEAT } else { ic::BOLT }, t, 12.0, c);
                ui.tip(t, resp.hover, name);
            } else if i > 0 {
                let mut l = t;
                l.cut_left(12.0);
                let g = l.cut_left(14.0);
                l.cut_left(6.0);
                l.cut_right(8.0);
                ui.g.icon(if *mode == TrackMode::Side { ic::REPEAT } else { ic::BOLT }, g, 12.0, c);
                ui.g.text(name, l, 13.0, weight, c, Al::L);
            } else {
                ui.g.text(name, t, 13.0, weight, c, Al::C);
            }
            if resp.clicked {
                ui.blur();
                self.doc.open_track(i);
            }
            if resp.right && i > 0 {
                self.menu_at = i;
                let other = match mode {
                    TrackMode::Side => item(ic::BOLT, tr("Auf Abruf umstellen")),
                    TrackMode::OnCall => item(ic::REPEAT, tr("Nebenbei laufen lassen")),
                };
                ui.open_menu(id("tabmenu", 0), ui.mx, ui.my, vec![item(ic::EDIT, tr("Umbenennen")), other, danger(tr("Löschen"))]);
            }
        }
        let plus = R::new(x + 2.0, r.y, plus_w - 6.0, 30.0);
        let add = if wide {
            ui.button(id("addtrack", 0), plus, Some(ic::ADD), tr("Ablauf"), Kind::Quiet)
        } else {
            ui.icon_button(id("addtrack", 0), plus.center(30.0, 30.0), ic::ADD, tr("Ablauf hinzufügen"))
        };
        if add {
            let items = vec![item(ic::REPEAT, tr("Nebenbei, läuft ständig mit")), item(ic::BOLT, tr("Auf Abruf, für Wenn-dann"))];
            ui.open_menu(id("trackmenu", 0), plus.x, plus.bottom() + 6.0, items);
        }
        if let Some(n) = ui.take_menu(id("trackmenu", 0)) {
            ui.blur();
            self.doc.add_track(if n == 0 { TrackMode::Side } else { TrackMode::OnCall });
        }
        match ui.take_menu(id("tabmenu", 0)) {
            Some(0) => self.rename = Some((self.menu_at, false)),
            Some(1) => self.doc.switch_track(self.menu_at),
            Some(2) => {
                let name = names.get(self.menu_at).map_or(String::new(), |n| n.0.clone());
                self.doc.delete_track(self.menu_at);
                self.show(Tone::Info, tf!("„{}“ gelöscht.", name), Some((tr("Rückgängig"), Act::Undo)));
            }
            _ => {}
        }
    }

    fn rename_field(&mut self, ui: &mut Ui, r: R, i: usize, started: bool) {
        let fid = id("rename", i);
        let mut name = self.doc.mac().tracks[i].name.clone();
        if !started {
            ui.focus(fid);
            self.rename = Some((i, true));
        }
        if ui.field(fid, r, &mut name, tr("Name")) {
            self.doc.change(fid, |m| m.tracks[i].name = name);
        }
        if started && !ui.editing() {
            self.rename = None;
            if self.doc.mac().tracks[i].name.trim().is_empty() {
                self.doc.change(fid, |m| m.tracks[i].name = new_track(m, m.tracks[i].mode).name);
            }
        }
        self.again |= !started;
    }

    fn empty(&mut self, ui: &mut Ui, r: R) {
        let (text, text2, text3, hover, press) = (ui.t.text, ui.t.text2, ui.t.text3, ui.t.hover, ui.t.press);
        let key = vk_name(self.settings.record_vk);
        // Vorlagen nur im ganz leeren Makro.
        let fresh = self.doc.track == 0 && self.doc.mac().tracks.len() == 1;
        let (icon, head, body) = match (self.doc.track, self.doc.trk().mode) {
            (0, _) => (
                ic::MOUSE,
                tr("Mach es einmal vor"),
                tf!("Drück {0} und führ aus, was sich wiederholen soll. Mit {0} beendest du die Aufnahme. Oder füg die Schritte einzeln hinzu.", key),
            ),
            (_, TrackMode::Side) => (
                ic::REPEAT,
                tr("Was soll nebenbei laufen?"),
                tf!("Zum Beispiel jede Sekunde E drücken, während der Hauptablauf auf ein Bild wartet. Füg eine Taste hinzu oder nimm mit {} auf.", key),
            ),
            (_, TrackMode::OnCall) => (
                ic::BOLT,
                tr("Was soll dann passieren?"),
                tf!("Zum Beispiel ein Fenster schließen, sobald es auftaucht. Füg Schritte hinzu oder nimm sie mit {} auf. Den Start legt ein Wenn-dann-Schritt fest.", key),
            ),
        };
        let w = r.w.min(400.0);
        let x = r.cx() - w / 2.0;
        let mut y = if fresh { (r.cy() - 178.0).max(r.y + 4.0) } else { r.cy() - 104.0 };
        ui.g.icon(icon, R::new(x, y, w, 36.0), 30.0, text3);
        y += 48.0;
        ui.g.text(head, R::new(x, y, w, 22.0), 15.0, 600, text, Al::C);
        y += 28.0;
        y += ui.g.para(&body, R::new(x, y, w, 80.0), 13.0, 400, text2, Al::C) + 18.0;
        let bw = 176.0_f32.min(r.w / 2.0 - 8.0);
        let a = R::new(r.cx() - bw - 5.0, y, bw, 34.0);
        let b = R::new(r.cx() + 5.0, y, bw, 34.0);
        if ui.button(id("emptyrec", 0), a, None, &tf!("Aufnehmen ({})", key), Kind::Primary) {
            self.cmds.push(Cmd::Record);
        }
        if ui.button(id("emptyadd", 0), b, Some(ic::ADD), tr("Schritt hinzufügen"), Kind::Plain) {
            open_add_menu(ui, b.x, b.bottom() + 6.0);
        }
        if !fresh {
            return;
        }
        y += 34.0 + 26.0;
        ui.g.text(tr("Oder fang mit einer Vorlage an"), R::new(r.x, y, r.w, 18.0), 12.0, 400, text2, Al::C);
        y += 28.0;
        let cards = [
            (ic::KEYBOARD, tr("Taste ständig wiederholen"), tr("Drückt jede Sekunde dieselbe Taste.")),
            (ic::IMAGES, tr("Auf ein Bild warten und klicken"), tr("Klickt, sobald es zu sehen ist.")),
            (ic::REPEAT, tr("Beides gleichzeitig"), tr("Wartet auf ein Bild und drückt dabei eine Taste.")),
        ];
        let cw = ((r.w - 20.0) / 3.0).min(236.0);
        let x0 = r.cx() - (cw * 3.0 + 20.0) / 2.0;
        for (i, (glyph, title, sub)) in cards.into_iter().enumerate() {
            let c = R::new(x0 + i as f32 * (cw + 10.0), y, cw, 112.0);
            let resp = ui.hit(id("starter", i), c);
            panel(ui, c);
            if resp.held || resp.hover {
                ui.g.fill(c, 16.0, if resp.held { press } else { hover });
            }
            ui.g.icon(glyph, R::new(c.x + 14.0, c.y + 12.0, 18.0, 18.0), 16.0, text2);
            let h = ui.g.para(title, R::new(c.x + 14.0, c.y + 38.0, c.w - 24.0, 36.0), 13.0, 600, text, Al::L);
            ui.g.para(sub, R::new(c.x + 14.0, c.y + 40.0 + h, c.w - 24.0, 40.0), 12.0, 400, text2, Al::L);
            if resp.clicked {
                match i {
                    0 => self.starter_key(),
                    _ => self.cmds.push(Cmd::Pick(Pick::Starter(i == 2))),
                }
            }
        }
    }

    fn list(&mut self, ui: &mut Ui, mut r: R, dock: R) {
        // Zeilen verschwinden unter dem Dock und kommen darunter nicht wieder hervor.
        r.h = dock.cy() - r.y;
        let n = self.doc.steps().len();
        let below = r.bottom() - dock.y + 12.0;
        let seed = self.doc.cur * 64 + self.doc.track;
        let lid = id("list", seed);
        if let Some(i) = self.reveal.take() {
            ui.scroll_to(lid, i as f32 * ROW, ROW);
        }
        let y0 = scroll(ui, lid, r, n as f32 * ROW + below);

        let mut clicked = None;
        let mut menu = None;
        let deep = depths(self.doc.steps());
        for i in 0..n {
            let row = R::new(r.x, y0 + i as f32 * ROW, r.w, ROW - 2.0);
            let dragged = self.drag.as_ref().is_some_and(|d| d.row == i);
            if (row.bottom() < r.y || row.y > r.bottom()) && !dragged {
                continue;
            }
            let resp = ui.hit(id("step", seed * 100_000 + i), row);
            if resp.held && self.drag.is_none() {
                self.drag = Some(Drag { row: i, y0: ui.my, on: false, to: i, alone: false });
            }
            if let Some(d) = self.drag.as_mut().filter(|d| d.row == i) {
                if resp.held {
                    if !d.on && (ui.my - d.y0).abs() > 5.0 {
                        d.on = true;
                        if !self.doc.sel.contains(&i) {
                            self.doc.select_only(i);
                        }
                        d.alone = self.doc.sel.len() == 1;
                        self.doc.grab();
                    }
                    d.to = ((ui.my - y0) / ROW).round().clamp(0.0, n as f32) as usize;
                } else if let Some(d) = self.drag.take().filter(|d| d.on) {
                    self.doc.move_selected(d.to);
                    // Von einer ganzen Schleife bleibt nur ihr Anfang gewählt.
                    if let Some(first) = self.doc.sel.first().copied().filter(|_| d.alone) {
                        self.doc.select_only(first);
                    }
                    self.again = true;
                    break;
                }
            }
            let dragging = self.drag.as_ref().is_some_and(|d| d.on);
            if resp.clicked && !dragging {
                clicked = Some(i);
            }
            if resp.right {
                menu = Some(i);
            }
            self.step_row(ui, row, i, deep[i], resp.hover && !dragging, dragging && self.doc.sel.contains(&i));
        }

        if let Some(d) = self.drag.as_ref().filter(|d| d.on) {
            let blue = ui.t.blue;
            let y = y0 + d.to as f32 * ROW - 1.0;
            ui.g.circle(r.x + 5.0, y, 4.0, blue);
            ui.g.fill(R::new(r.x + 5.0, y - 1.0, r.w - 10.0, 2.0), 1.0, blue);
            // Am Rand der Liste mitscrollen.
            if ui.my < r.y + 20.0 && d.to > 0 {
                ui.scroll_to(lid, (d.to - 1) as f32 * ROW, ROW);
            } else if ui.my > dock.y - 10.0 && d.to < n {
                ui.scroll_to(lid, d.to as f32 * ROW, ROW);
            }
        }
        // Ein Klick unter die letzte Zeile hebt die Auswahl auf.
        let end = y0 + n as f32 * ROW;
        if end < dock.y && ui.hit(id("listrest", 0), R::new(r.x, end, r.w, dock.y - end)).clicked {
            ui.blur();
            self.doc.clear_sel();
        }
        ui.scroll_end();

        if let Some(i) = clicked {
            ui.blur();
            self.doc.click(i, ui.mods.shift, ui.mods.ctrl);
            self.again = true;
        }
        if let Some(i) = menu {
            if !self.doc.sel.contains(&i) {
                self.doc.select_only(i);
            }
            let flip = if self.doc.any_enabled() { item(ic::EYE_OFF, tr("Ausschalten")) } else { item(ic::EYE, tr("Einschalten")) };
            let all = vec![item(ic::COPY, tr("Duplizieren")), item(ic::REPEAT, tr("In Schleife packen")), flip, danger(tr("Löschen"))];
            ui.open_menu(id("stepmenu", 0), ui.mx, ui.my, all);
        }
        match ui.take_menu(id("stepmenu", 0)) {
            Some(0) => self.doc.duplicate_selected(),
            Some(1) => self.add_loop(false),
            Some(2) => self.doc.toggle_selected(),
            Some(3) => {
                self.doc.remove_selected();
            }
            _ => {}
        }
    }

    fn step_row(&mut self, ui: &mut Ui, row: R, i: usize, depth: usize, hover: bool, lifted: bool) {
        let (text, text2, text3) = (ui.t.text, ui.t.text2, ui.t.text3);
        if self.doc.sel.contains(&i) {
            let c = ui.t.select;
            ui.g.fill(row, 12.0, c);
        } else if hover {
            let c = ui.t.hover;
            ui.g.fill(row, 12.0, c);
        }
        let s = &self.doc.steps()[i];
        let faded = !s.enabled || lifted;
        if faded {
            ui.g.push_opacity(row, if lifted { 0.5 } else { 0.38 });
        }
        let mut c = row;
        let num = c.cut_left(36.0);
        ui.g.text(&(i + 1).to_string(), num, 12.0, 400, text3, Al::C);
        let depth = depth.min(DEEPEST);
        let line = ui.t.green.a(0.45);
        let rail = |d: usize| num.right() + d as f32 * INDENT + 14.0;
        for d in 0..depth {
            ui.g.fill(R::new(rail(d) - 1.0, row.y, 2.0, ROW), 0.0, line);
        }
        c.cut_left(depth as f32 * INDENT);
        let t = c.cut_left(28.0).center(28.0, 28.0);
        match s.action {
            Action::Loop { .. } => ui.g.fill(R::new(rail(depth) - 1.0, t.bottom(), 2.0, row.y + ROW - t.bottom()), 0.0, line),
            Action::LoopEnd => ui.g.fill(R::new(rail(depth) - 1.0, row.y, 2.0, t.y - row.y), 0.0, line),
            _ => {}
        }
        tile(ui, t, &s.action);
        c.cut_left(12.0);
        c.cut_right(14.0);
        if s.delay_ms > 0 {
            let p = tf!("nach {}", describe::secs(s.delay_ms));
            let w = ui.g.measure(&p, 12.0, 400) + 2.0;
            ui.g.text(&p, c.cut_right(w), 12.0, 400, text2, Al::R);
            c.cut_right(10.0);
        }
        ui.g.text(&describe::title(&s.action), R::new(c.x, c.y + 6.0, c.w, 19.0), 13.0, 600, text, Al::L);
        let line = R::new(c.x, c.y + 24.0, c.w, 17.0);
        let begin = if s.action == Action::LoopEnd { self.loop_start(i) } else { None };
        let bad = match &s.action {
            a if broken(self.doc.mac(), a) => Some(tr("Ein Ablauf fehlt")),
            Action::LoopEnd if begin.is_none() => Some(tr("Der Anfang fehlt")),
            _ => None,
        };
        if let Some(bad) = bad {
            let red = ui.t.readable(ui.t.red);
            ui.g.icon(ic::WARNING, R::new(line.x, line.y, 14.0, line.h), 12.0, red);
            ui.g.text(bad, R::new(line.x + 18.0, line.y, line.w - 18.0, line.h), 12.0, 400, red, Al::L);
        } else {
            let mut detail = describe::detail(&s.action);
            if let Action::Image(im) = &s.action {
                detail = format!("{}, {detail}", bare(&im.file));
            }
            if let Some(a) = begin {
                detail = tf!("zurück zu Schritt {}", a + 1);
            }
            ui.g.text(&detail, line, 12.0, 400, text2, Al::L);
        }
        if faded {
            ui.g.pop_opacity();
        }
    }

    /// Anfang der Schleife, die bei diesem Schritt endet.
    fn loop_start(&self, end: usize) -> Option<usize> {
        loops(self.doc.steps()).into_iter().find(|l| l.1 == end).map(|l| l.0)
    }

    /// Gibt es im Makro eine Schleife?
    fn any_loop(&self) -> bool {
        self.doc.mac().tracks.iter().flat_map(|t| &t.steps).any(|s| matches!(s.action, Action::Loop { .. }))
    }

    /// Abläufe, die ein Schritt starten kann, als Id und Name.
    fn callable(&self) -> Vec<(String, String)> {
        self.doc.mac().tracks.iter().skip(1).map(|t| (t.id.clone(), t.name.clone())).collect()
    }

    /// Neuer Ablauf auf Abruf für einen Fall oder Zähler, mit Meldung.
    fn new_call(&mut self) -> Track {
        let t = new_track(self.doc.mac(), TrackMode::OnCall);
        let text = tf!("„{}“ ist angelegt. Jetzt fehlen noch seine Schritte.", t.name);
        self.show(Tone::Good, text, Some((tr("Öffnen"), Act::Track(t.id.clone()))));
        t
    }

    // Inspektor

    fn inspector_many(&mut self, ui: &mut Ui, r: R) {
        panel(ui, r);
        let n = self.doc.sel.len();
        let (t, sel) = (self.doc.track, self.doc.sel.clone());
        let delays: Vec<u64> = sel.iter().map(|i| self.doc.steps()[*i].delay_ms).collect();
        let same = delays.windows(2).all(|w| w[0] == w[1]);
        let mut ms = delays[0];
        let mut f = Form { ui, x: r.x + 16.0, w: r.w - 32.0, y: r.y + 16.0, seed: 900_000 + n, hit: 0, loops: false };
        f.head(&tf!("{} Schritte ausgewählt", n));
        f.secs("delays", if same { tr("Pause davor") } else { tr("Pause davor, bisher verschieden") }, &mut ms, 86_400.0);
        let wrap = f.button("wrap", ic::REPEAT, tr("In Schleife packen"));
        let (hit, br) = (f.hit, f.row(32.0));
        if wrap {
            self.add_loop(false);
        } else if ui.button(id("delmany", 0), br, Some(ic::DELETE), &tf!("{} Schritte löschen", n), Kind::Danger) {
            self.doc.remove_selected();
        } else if hit != 0 {
            self.doc.change(hit, |m| {
                for i in sel {
                    m.tracks[t].steps[i].delay_ms = ms;
                }
            });
        }
    }

    fn inspector(&mut self, ui: &mut Ui, r: R) {
        panel(ui, r);
        let Some(&i) = self.doc.sel.first() else { return };
        let t = self.doc.track;
        let Some(old) = self.doc.steps().get(i).cloned() else { return };
        let mut s = old.clone();
        let mut born = None;
        let mut jump = None;

        // Die Kennung enthält Makro, Ablauf und Schritt, damit kein Feld fremde Werte übernimmt.
        let seed = (self.doc.cur * 64 + t) * 100_000 + i;
        let clip = R::new(r.x, r.y + 1.0, r.w, r.h - 2.0);
        let y0 = scroll(ui, id("insp", seed), clip, self.insp_h);
        let (text, text2) = (ui.t.text, ui.t.text2);
        let x = r.x + 16.0;
        let w = r.w - 32.0;
        tile(ui, R::new(x, y0 + 15.0, 28.0, 28.0), &s.action);
        ui.g.text(&describe::title(&s.action), R::new(x + 38.0, y0 + 12.0, w - 38.0, 19.0), 13.0, 600, text, Al::L);
        ui.g.text(&tf!("Schritt {}", i + 1), R::new(x + 38.0, y0 + 29.0, w - 38.0, 16.0), 11.0, 400, text2, Al::L);

        let mut f = Form { ui, x, w, y: y0 + 60.0, seed, hit: 0, loops: self.any_loop() };
        match &mut s.action {
            Action::Click { button, press, double, x, y, at_cursor } => {
                f.choose("btn", tr("Maustaste"), &mouse_buttons(), button);
                let mut kind = match press {
                    Press::Tap if *double => 1,
                    Press::Tap => 0,
                    Press::Down => 2,
                    Press::Up => 3,
                };
                f.choose("press", tr("Aktion"), &[(tr("Klicken"), 0), (tr("Doppelklicken"), 1), (tr("Gedrückt halten"), 2), (tr("Loslassen"), 3)], &mut kind);
                *press = [Press::Tap, Press::Tap, Press::Down, Press::Up][kind];
                *double = kind == 1;
                f.toggle("cur", tr("An der Mausposition"), at_cursor);
                if !*at_cursor {
                    f.point("pos", tr("Position"), x, y);
                    if f.button("pick", ic::TARGET, tr("Auf Bildschirm wählen")) {
                        self.cmds.push(Cmd::Pick(Pick::Point(i)));
                    }
                }
            }
            Action::Drag { button, x1, y1, x2, y2, ms } => {
                f.choose("btn", tr("Maustaste"), &mouse_buttons(), button);
                f.point("from", tr("Start"), x1, y1);
                f.point("to", tr("Ziel"), x2, y2);
                f.label(tr("Auf Bildschirm wählen"));
                let (a, b) = f.buttons(("pfrom", ic::TARGET, tr("Start")), ("pto", ic::TARGET, tr("Ziel")));
                if a {
                    self.cmds.push(Cmd::Pick(Pick::DragFrom(i)));
                }
                if b {
                    self.cmds.push(Cmd::Pick(Pick::DragTo(i)));
                }
                f.secs("dur", tr("Dauer"), ms, 600.0);
            }
            Action::Path { points } => {
                let ms = points.last().map_or(0, |p| p.0 as u64);
                f.note(&tf!("Dieser Weg wurde aufgenommen und dauert {}. Zum Ändern nimm ihn neu auf.", describe::secs(ms)), text2);
            }
            Action::Look { moves } => {
                let ms = moves.last().map_or(0, |p| p.0 as u64);
                let (dx, dy) = moves.iter().fold((0i64, 0i64), |a, m| (a.0 + m.1 as i64, a.1 + m.2 as i64));
                f.note(tr("So hast du die Maus bewegt, während das Programm den Zeiger versteckt hat."), text2);
                f.label(tr("Dauer"));
                f.head(&describe::secs(ms));
                f.label(tr("Gesamtweg"));
                f.head(&tf!("{} nach {}", dx.abs(), if dx < 0 { tr("links") } else { tr("rechts") }));
                f.y -= 8.0;
                f.head(&tf!("{} nach {}", dy.abs(), if dy < 0 { tr("oben") } else { tr("unten") }));
            }
            Action::Scroll { notches, horizontal, at } => {
                let mut dir = (*horizontal, *notches > 0);
                let dirs = [(tr("Hoch"), (false, true)), (tr("Runter"), (false, false)), (tr("Links##Richtung"), (true, false)), (tr("Rechts##Richtung"), (true, true))];
                f.choose("dir", tr("Richtung"), &dirs, &mut dir);
                f.label(tr("Rasten am Mausrad"));
                let nr = f.row(30.0);
                let mut n = notches.unsigned_abs().max(1) as f64;
                f.number("notch", nr, &mut n, 1.0, 500.0, 1.0, "");
                *horizontal = dir.0;
                *notches = n.round() as i32 * if dir.1 { 1 } else { -1 };
                let mut here = at.is_none();
                if f.toggle("cur", tr("An der Mausposition"), &mut here) {
                    *at = if here {
                        None
                    } else {
                        let (x, y) = input::cursor();
                        Some(self.place().map_or((x, y), |p| p.back((x, y))))
                    };
                }
                if let Some((x, y)) = at {
                    f.point("pos", tr("Position"), x, y);
                    if f.button("pick", ic::TARGET, tr("Auf Bildschirm wählen")) {
                        self.cmds.push(Cmd::Pick(Pick::Point(i)));
                    }
                }
            }
            Action::Key { key, mods, press, hold_ms } => {
                f.label(tr("Taste"));
                let kr = f.row(34.0);
                let kid = f.id("key");
                if self.after == Some(After::Capture) {
                    self.after = None;
                    f.ui.capture_key(kid);
                }
                if let Some((k, m)) = key_field(f.ui, kid, kr, &input::combo_name(*key, *mods), false) {
                    (*key, *mods) = (k, m);
                }
                f.choose("press", tr("Aktion"), &[(tr("Drücken"), Press::Tap), (tr("Gedrückt halten"), Press::Down), (tr("Loslassen"), Press::Up)], press);
                if *press == Press::Tap {
                    f.secs("hold", tr("So lange gedrückt"), hold_ms, 3600.0);
                } else if *press == Press::Down {
                    f.note(tr("Die Taste bleibt unten, bis ein Schritt sie loslässt oder die Runde endet."), text2);
                }
            }
            Action::Text { text, per_char_ms } => {
                f.label(tr("Text"));
                let field = f.row(30.0);
                let tid = f.id("text");
                if self.after == Some(After::Type) {
                    self.after = None;
                    f.ui.focus(tid);
                }
                let c = f.ui.field(tid, field, text, tr("Hier tippen"));
                f.mark("text", c);
                f.label(tr("Pause je Zeichen"));
                let pr = f.row(30.0);
                let mut v = *per_char_ms as f64;
                if f.number("per", pr, &mut v, 0.0, 2000.0, 5.0, tr("ms")) {
                    *per_char_ms = v.round().max(0.0) as u64;
                }
            }
            Action::Wait { ms, random_ms } => {
                f.secs("ms", tr("Dauer"), ms, 86_400.0);
                f.secs("rnd", tr("Zufällig bis zu so viel länger"), random_ms, 86_400.0);
            }
            Action::Image(im) => self.image_form(&mut f, i, im),
            Action::Color(c) => self.color_form(&mut f, i, c),
            Action::Branch(b) => born = self.branch_form(&mut f, i, b),
            Action::Find(x) => self.find_form(&mut f, i, x),
            Action::Loop { times } => {
                let mut often = times.is_some();
                if f.seg("often", tr("Wiederholen"), &[(tr("So oft"), true), (tr("Endlos"), false)], &mut often) {
                    *times = often.then_some(5);
                }
                if let Some(n) = times {
                    f.y -= 4.0;
                    let nr = f.row(30.0);
                    let mut v = *n as f64;
                    if f.number("times", nr, &mut v, 1.0, 1_000_000.0, 1.0, "×") {
                        *n = v.round().max(1.0) as u32;
                    }
                    f.note(tr("Alles bis zum Ende der Schleife läuft so oft, erst dann geht es weiter."), text2);
                } else {
                    f.note(tr("Läuft, bis ein Schritt darin „Schleife verlassen“ auslöst. Das kannst du bei Bildern, Texten, Farben, Wenn-dann und Zählern einstellen."), text2);
                }
                f.note(tr("Zum Ändern der Länge zieh Schritte hinein oder verschieb das Ende der Schleife."), text2);
            }
            Action::LoopEnd => match self.loop_start(i) {
                Some(a) => {
                    f.note(tr("Hier geht es zurück an den Anfang der Schleife, bis sie oft genug gelaufen ist."), text2);
                    if f.button("tostart", ic::UP, tr("Zum Anfang der Schleife")) {
                        jump = Some(a);
                    }
                }
                None => {
                    let red = f.ui.t.readable(f.ui.t.red);
                    f.note(tr("Zu diesem Ende gibt es keinen Anfang, es tut nichts. Du kannst es löschen."), red);
                }
            },
            Action::Count(c) => {
                f.note(tr("Zählt mit, wie oft das Makro hier vorbeikommt."), text2);
                f.label(tr("Löst aus nach so vielen Malen"));
                let nr = f.row(30.0);
                let mut v = c.every.max(1) as f64;
                if f.number("every", nr, &mut v, 1.0, 1_000_000.0, 1.0, "×") {
                    c.every = v.round().max(1.0) as u32;
                }
                let targets = self.callable();
                if f.run_choice("crun", &mut c.run, &targets) {
                    let t = self.new_call();
                    c.run = Some(t.id.clone());
                    born = Some(t);
                }
                f.next(&mut c.then, tr("Und danach"), tr("Makro beenden"));
                f.label(tr("Name"));
                let field = f.row(30.0);
                let cid = f.id("cname");
                let changed = f.ui.field(cid, field, &mut c.name, tr("Zähler"));
                f.mark("cname", changed);
                f.note(tr("Zähler mit demselben Namen zählen gemeinsam. Bei jedem Start fangen sie bei null an."), text2);
            }
            Action::Notify { text, shot } => {
                f.label(tr("Text"));
                let field = f.row(30.0);
                let tid = f.id("note");
                if self.after == Some(After::Type) {
                    self.after = None;
                    f.ui.focus(tid);
                }
                let c = f.ui.field(tid, field, text, tr("Zum Beispiel: Geschafft!"));
                f.mark("note", c);
                f.toggle("shot", tr("Bild vom Fenster mitschicken"), shot);
                if *shot && self.doc.mac().target.is_none() {
                    f.note(tr("Dafür muss das Makro an ein Fenster gebunden sein. Das geht oben unter dem Namen."), text2);
                }
                match phone::service(&self.settings.phone.url) {
                    Some(name) => {
                        f.note(&tf!("Geht an {}.", name), text2);
                        if f.button("try", ic::SEND, tr("Probenachricht schicken")) {
                            self.cmds.push(Cmd::PhoneTest);
                        }
                    }
                    None => {
                        let red = f.ui.t.readable(f.ui.t.red);
                        f.note(tr("Es fehlt noch die Adresse, an die LazyLoop schreiben soll."), red);
                        if f.button("addr", ic::SETTINGS, tr("In den Einstellungen eintragen")) {
                            self.open_view(View::Settings);
                        }
                    }
                }
            }
        }
        f.rule();
        f.secs("delay", tr("Pause davor"), &mut s.delay_ms, 86_400.0);
        f.toggle("on", tr("Aktiv"), &mut s.enabled);
        let (hit, end) = (f.hit, f.y);
        ui.scroll_end();
        let h = end - y0 + 4.0;
        if (h - self.insp_h).abs() > 0.5 {
            self.insp_h = h;
            self.again = true;
        }
        if s != old || born.is_some() {
            let group = if born.is_some() { 0 } else { hit };
            // Anfang und Ende einer Schleife gelten nur zusammen.
            let (on, pair) = (s.enabled, if s.enabled != old.enabled { self.doc.with_partners() } else { Default::default() });
            self.doc.change(group, |m| {
                m.tracks[t].steps[i] = s;
                pair.into_iter().for_each(|j| m.tracks[t].steps[j].enabled = on);
                m.tracks.extend(born);
            });
        }
        if let Some(a) = jump {
            self.doc.select_only(a);
            self.reveal = Some(a);
            self.again = true;
        }
    }

    /// Was für das ganze Makro gilt: Festhängen, Fenstergröße, Zeitplan und was danach kommt.
    fn options_panel(&mut self, ui: &mut Ui, r: R) {
        panel(ui, r);
        let old = self.doc.mac().clone();
        let mut m = old.clone();
        let (text2, red) = (ui.t.text2, ui.t.readable(ui.t.red));
        let clip = R::new(r.x, r.y + 1.0, r.w, r.h - 2.0);
        let y0 = scroll(ui, id("opts", self.doc.cur), clip, self.opts_h);
        let mut f = Form { ui, x: r.x + 16.0, w: r.w - 32.0, y: y0 + 16.0, seed: 700_000 + self.doc.cur, hit: 0, loops: false };

        f.switch("guard", tr("Hilfe beim Festhängen"), &mut m.guard.on);
        f.note(tr("Klickt das Makro immer wieder dasselbe an, ohne dass sich etwas tut, versucht es etwas anderes."), text2);
        if m.guard.on {
            f.label(tr("Eingreifen nach so vielen Klicks"));
            let nr = f.row(30.0);
            let mut v = m.guard.tries as f64;
            if f.number("tries", nr, &mut v, 2.0, 99.0, 1.0, tr("Mal")) {
                m.guard.tries = v.round().clamp(2.0, 99.0) as u32;
            }
            f.label(tr("Auch ohne Treffer nach, 0 heißt nie"));
            let nr = f.row(30.0);
            let mut v = m.guard.idle_min as f64;
            if f.number("idle", nr, &mut v, 0.0, 1440.0, 1.0, tr("min")) {
                m.guard.idle_min = v.round().clamp(0.0, 1440.0) as u32;
            }
            // Nur Abläufe auf Abruf, die anderen laufen sowieso schon.
            let tracks: Vec<(String, String)> =
                m.tracks.iter().skip(1).filter(|t| t.mode == TrackMode::OnCall).map(|t| (t.id.clone(), t.name.clone())).collect();
            let mut names = vec![tr("Nichts, nur von vorn beginnen")];
            names.extend(tracks.iter().map(|t| t.1.as_str()));
            f.label(tr("Dann startet"));
            let dr = f.row(30.0);
            let n = f.id("rescue");
            let mut sel = m.guard.run.as_ref().and_then(|r| tracks.iter().position(|t| t.0 == *r)).map_or(0, |p| p + 1);
            let c = f.ui.dropdown(n, dr, &names, &mut sel);
            if f.mark("rescue", c) {
                m.guard.run = sel.checked_sub(1).and_then(|i| tracks.get(i)).map(|t| t.0.clone());
            }
        }

        f.rule();
        f.head(tr("Fenstergröße"));
        f.y -= 8.0;
        let mut fresh = false;
        let was = m.fit.map_or(FitMode::Off, |x| x.mode);
        let mut mode = was;
        if m.target.is_none() {
            f.note(tr("Wähl oben unter dem Namen ein Fenster. Dann kommt das Makro auch mit anderen Größen zurecht."), text2);
        } else {
            f.note(tr("Was passieren soll, wenn das Fenster eine andere Größe hat als beim Einrichten."), text2);
            f.y -= 4.0;
            let opts = [(tr("Nichts"), FitMode::Off), (tr("Mitwachsen"), FitMode::Scale), (tr("Anpassen"), FitMode::Resize)];
            f.y -= 20.0;
            f.seg("fit", "", &opts, &mut mode);
            let line = match mode {
                FitMode::Off => "",
                FitMode::Scale => tr("Positionen, Bereiche und Bilder wachsen mit dem Fenster."),
                FitMode::Resize => tr("Beim Start bekommt das Fenster wieder die alte Größe."),
            };
            if !line.is_empty() {
                f.note(line, text2);
            }
            if let Some(x) = m.fit {
                f.note(&tf!("Eingerichtet bei {} × {}.", x.w, x.h), text2);
                fresh = f.button("fitnow", ic::REPEAT, tr("Jetzige Größe übernehmen"));
            }
        }

        f.rule();
        f.switch("plan", tr("Zeitplan"), &mut m.plan.on);
        f.note(tr("Startet dieses Makro von allein, solange LazyLoop läuft."), text2);
        if m.plan.on {
            f.clock("at", tr("Uhrzeit"), &mut m.plan.minute);
            f.days("day", &mut m.plan.days);
            if m.plan.days & 0x7F == 0 {
                f.note(tr("Wähl mindestens einen Tag."), red);
            }
        }

        f.rule();
        let others: Vec<(String, String)> = self.doc.macros.iter().map(|o| (o.id.clone(), o.name.clone())).collect();
        let mut names = vec![tr("Nichts")];
        names.extend(others.iter().map(|o| if o.0 == old.id { tr("Dieses Makro noch einmal") } else { o.1.as_str() }));
        f.head(tr("Wenn es fertig ist"));
        f.y -= 8.0;
        f.label(tr("Danach startet"));
        let dr = f.row(30.0);
        let n = f.id("next");
        let mut sel = m.next.as_ref().and_then(|x| others.iter().position(|o| o.0 == *x)).map_or(0, |p| p + 1);
        let c = f.ui.dropdown(n, dr, &names, &mut sel);
        if f.mark("next", c) {
            m.next = sel.checked_sub(1).and_then(|i| others.get(i)).map(|o| o.0.clone());
        }
        if m.next.is_some() && m.repeat.mode == RepeatMode::Endless {
            f.note(tr("Dieses Makro läuft endlos. Stell unten eine Anzahl, Dauer oder Uhrzeit ein, damit es fertig wird."), text2);
        }

        let (hit, end) = (f.hit, f.y);
        ui.scroll_end();
        let h = end - y0 + 4.0;
        if (h - self.opts_h).abs() > 0.5 {
            self.opts_h = h;
            self.again = true;
        }
        if m != old {
            self.doc.change(hit, |x| *x = m);
        }
        if mode != was || fresh {
            self.set_fit(mode, fresh);
        }
    }

    fn image_form(&mut self, f: &mut Form, i: usize, s: &mut ImageStep) {
        let (text2, blue, field) = (f.ui.t.text2, f.ui.t.blue, f.ui.t.field);
        let clicks = s.wait_for == WaitFor::Appear && s.found != Found::Nothing;
        let box_r = f.row(112.0);
        f.y -= 4.0;
        f.ui.g.fill(box_r, 9.0, field);
        let shown = f.ui.g.image(&self.store.image(&s.file), box_r.inset(8.0), 4.0);
        match (shown, self.image_size(&s.file)) {
            (Some(p), Some((iw, ih))) if p.w > 0.0 && p.h > 0.0 => {
                if clicks {
                    let pid = f.id("preview");
                    let resp = f.ui.hit(pid, p);
                    let k = (iw as f32 / p.w, ih as f32 / p.h);
                    if resp.clicked && p.contains(f.ui.mx, f.ui.my) {
                        s.offset = (((f.ui.mx - p.cx()) * k.0).round() as i32, ((f.ui.my - p.cy()) * k.1).round() as i32);
                        f.mark("preview", true);
                    }
                    let mx = (p.cx() + s.offset.0 as f32 / k.0).clamp(p.x, p.right());
                    let my = (p.cy() + s.offset.1 as f32 / k.1).clamp(p.y, p.bottom());
                    f.ui.g.ring(mx, my, 7.0, 4.0, C::hex(0xFFFFFF));
                    f.ui.g.ring(mx, my, 7.0, 2.0, blue);
                    f.ui.g.circle(mx, my, 2.0, blue);
                    f.note(tr("Klick ins Bild, um den Klickpunkt zu setzen."), text2);
                }
            }
            _ => {
                let red = f.ui.t.red;
                f.ui.g.text(tr("Das Bild fehlt"), box_r, 13.0, 400, red, Al::C);
            }
        }
        let (a, b) = f.buttons(("shoot", '\0', tr("Neu aufnehmen")), ("test", '\0', tr("Jetzt testen")));
        if a {
            self.cmds.push(Cmd::Pick(Pick::Image(i)));
        }
        if b {
            self.cmds.push(Cmd::Test(i));
        }
        self.pic_choice(f, "file", tr("Aus Bildern wählen"), &mut s.file, Some(&mut s.offset));
        f.share("acc", tr("Genauigkeit"), &mut s.accuracy, 0.5, 1.0);
        f.seg("wait", tr("Warten, bis das Bild"), &[(tr("erscheint"), WaitFor::Appear), (tr("weg ist"), WaitFor::Vanish)], &mut s.wait_for);
        if s.wait_for == WaitFor::Appear {
            f.choose("found", tr("Was dann passiert"), &on_found(), &mut s.found);
            if s.found != Found::Nothing {
                f.toggle("all", tr("Alle Treffer anklicken"), &mut s.all);
            }
        }
        f.toggle("size", tr("Auch in anderer Größe"), &mut s.any_size);
        self.area_choice(f, i, &mut s.area);
        let otherwise = if s.wait_for == WaitFor::Appear { tr("Wenn nicht gefunden") } else { tr("Wenn es nicht verschwindet") };
        f.waiting(&mut s.timeout_ms, &mut s.missing, otherwise);
    }

    /// Ganzes Fenster oder nur ein Bereich davon.
    fn area_choice(&mut self, f: &mut Form, i: usize, area: &mut Option<Area>) {
        let whole_name = if self.doc.mac().target.is_some() { tr("Ganzes Fenster") } else { tr("Ganzer Schirm") };
        let mut whole = area.is_none();
        if f.seg("area", tr("Suchbereich"), &[(whole_name, true), (tr("Bereich"), false)], &mut whole) {
            if whole {
                *area = None;
            } else {
                self.cmds.push(Cmd::Pick(Pick::Area(i)));
            }
        }
        if let Some(a) = *area {
            f.y -= 4.0;
            if f.button("pickarea", ic::CROP, &tf!("{} × {} bei {}, {}", a.w, a.h, a.x, a.y)) {
                self.cmds.push(Cmd::Pick(Pick::Area(i)));
            }
        }
    }

    fn find_form(&mut self, f: &mut Form, i: usize, s: &mut FindStep) {
        let text2 = f.ui.t.text2;
        f.label(tr("Gesuchter Text"));
        let field = f.row(30.0);
        let tid = f.id("want");
        if self.after == Some(After::Type) {
            self.after = None;
            f.ui.focus(tid);
        }
        let c = f.ui.field(tid, field, &mut s.text, tr("So, wie er dort steht"));
        f.mark("want", c);
        if ocr::available() {
            f.note(tr("Groß- und Kleinschreibung ist egal. Bei sehr verspielter Schrift nimm lieber ein Bild."), text2);
        } else {
            let red = f.ui.t.readable(f.ui.t.red);
            f.note(tr(crate::text::NO_READER), red);
        }
        if f.button("test", ic::SEARCH, tr("Jetzt testen")) {
            self.cmds.push(Cmd::Test(i));
        }
        f.seg("wait", tr("Warten, bis der Text"), &[(tr("erscheint"), WaitFor::Appear), (tr("weg ist"), WaitFor::Vanish)], &mut s.wait_for);
        if s.wait_for == WaitFor::Appear {
            f.choose("found", tr("Was dann passiert"), &on_found(), &mut s.found);
            if s.found != Found::Nothing {
                f.toggle("all", tr("Alle Treffer anklicken"), &mut s.all);
            }
        }
        self.area_choice(f, i, &mut s.area);
        let otherwise = if s.wait_for == WaitFor::Appear { tr("Wenn nicht gefunden") } else { tr("Wenn er nicht verschwindet") };
        f.waiting(&mut s.timeout_ms, &mut s.missing, otherwise);
    }

    /// Auswahlfeld mit allen Bildern der Sammlung.
    fn pic_choice(&mut self, f: &mut Form, name: &str, label: &str, file: &mut String, offset: Option<&mut (i32, i32)>) {
        if self.pics.is_empty() {
            self.refresh_pics();
        }
        let mut names: Vec<&str> = self.pics.iter().map(|p| bare(p)).collect();
        let at = self.pics.iter().position(|p| p == file);
        let mut sel = at.unwrap_or(names.len());
        if at.is_none() {
            names.push(tr("Bild fehlt"));
        }
        f.label(label);
        let r = f.row(30.0);
        let n = f.id(name);
        let c = f.ui.dropdown(n, r, &names, &mut sel);
        if c && sel < self.pics.len() && f.mark(name, c) {
            *file = self.pics[sel].clone();
            if let Some(o) = offset {
                *o = (0, 0);
            }
        }
    }

    fn color_form(&mut self, f: &mut Form, i: usize, s: &mut ColorStep) {
        let edge = f.ui.t.edge_hi;
        let r = f.row(52.0);
        f.ui.g.fill(r, 9.0, rgb(s.rgb));
        f.ui.g.stroke(r, 9.0, 1.0, edge);
        let light = s.rgb[0] as u32 * 77 + s.rgb[1] as u32 * 150 + s.rgb[2] as u32 * 29 > 140 * 256;
        let on = if light { C::hex(0x1C1C1E) } else { C::hex(0xFFFFFF) };
        f.ui.g.text(&hex(s.rgb), r, 13.0, 600, on, Al::C);
        let (a, b) = f.buttons(("pick", '\0', tr("Neu wählen")), ("test", '\0', tr("Jetzt testen")));
        if a {
            self.cmds.push(Cmd::Pick(Pick::Color(i)));
        }
        if b {
            self.cmds.push(Cmd::Test(i));
        }
        f.point("pos", tr("Position"), &mut s.x, &mut s.y);
        f.tolerance("tol", &mut s.tolerance);
        f.seg("wait", tr("Warten, bis die Farbe"), &[(tr("da ist"), WaitFor::Appear), (tr("weg ist"), WaitFor::Vanish)], &mut s.wait_for);
        let otherwise = if s.wait_for == WaitFor::Appear { tr("Wenn sie nicht kommt") } else { tr("Wenn sie nicht verschwindet") };
        f.waiting(&mut s.timeout_ms, &mut s.missing, otherwise);
    }

    /// Liefert einen neuen Ablauf, wenn in einem Fall "Neuer Ablauf" gewählt wurde.
    fn branch_form(&mut self, f: &mut Form, i: usize, b: &mut BranchStep) -> Option<Track> {
        let text2 = f.ui.t.text2;
        let n = b.cases.len();
        let mut born = None;
        if n == 0 {
            f.note(tr("Nimm ein Bild oder eine Farbe auf. Sobald es zu sehen ist, startet der Ablauf, den du dazu wählst."), text2);
        } else {
            f.note(tr("Treffen mehrere zu, gilt der oberste."), text2);
        }
        if b.cases.iter().any(|c| matches!(c.sight, Sight::Number { .. } | Sight::Text { .. })) && !ocr::available() {
            let red = f.ui.t.readable(f.ui.t.red);
            f.note(tr(crate::text::NO_READER), red);
        }
        let targets = self.callable();
        let (mut swap, mut remove) = (None, None);
        for (c, case) in b.cases.iter_mut().enumerate() {
            if self.case_card(f, i, (c, n), case, &targets, &mut swap, &mut remove) {
                let t = self.new_call();
                case.run = Some(t.id.clone());
                born = Some(t);
            }
        }
        if let Some((a, z)) = swap {
            b.cases.swap(a, z);
            f.ui.blur();
        }
        if let Some(c) = remove {
            b.cases.remove(c);
            f.ui.blur();
        }
        f.label(tr("Fall ergänzen"));
        let (p, c) = f.buttons(("addimg", ic::ADD, tr("Bild")), ("addcol", ic::ADD, tr("Farbe")));
        if p {
            self.cmds.push(Cmd::Pick(Pick::CaseImage(i, None)));
        }
        if c {
            self.cmds.push(Cmd::Pick(Pick::CaseColor(i, None)));
        }
        f.y -= 4.0;
        let (z, t) = f.buttons(("addnum", ic::ADD, tr("Zahl")), ("addtext", ic::ADD, tr("Text")));
        if z {
            self.cmds.push(Cmd::Pick(Pick::CaseNumber(i, None)));
        }
        if t {
            b.cases.push(Case { sight: Sight::Text { text: String::new(), area: None }, found: Found::Nothing, run: None });
            self.after = Some(After::Type);
            self.again = true;
        }
        if n > 0 && f.button("test", ic::SEARCH, tr("Jetzt testen")) {
            self.cmds.push(Cmd::Test(i));
        }
        f.waiting(&mut b.timeout_ms, &mut b.missing, tr("Wenn nichts zutrifft"));
        born
    }

    /// Karte eines Falls. true: Es soll ein neuer Ablauf entstehen.
    #[allow(clippy::too_many_arguments)]
    fn case_card(
        &mut self,
        f: &mut Form,
        i: usize,
        (c, n): (usize, usize),
        case: &mut Case,
        targets: &[(String, String)],
        swap: &mut Option<(usize, usize)>,
        remove: &mut Option<usize>,
    ) -> bool {
        let (text, text2, red, field, edge) = (f.ui.t.text, f.ui.t.text2, f.ui.t.red, f.ui.t.field, f.ui.t.edge_lo);
        let name = |s: &str| format!("{s}{c}");
        let lost = case.run.as_ref().is_some_and(|r| !targets.iter().any(|t| t.0 == *r));
        let has_area = matches!(&case.sight, Sight::Image { area: Some(_), .. } | Sight::Text { area: Some(_), .. });
        let vague = match &case.sight {
            Sight::Number { value, .. } => ocr::parse(value).is_none(),
            Sight::Text { text, .. } => !crate::text::usable(text),
            _ => false,
        };
        // Höhe steht vorher fest, damit die Karte unter ihren Feldern liegt: Kopf, Ablauf, dazu bei
        // Bildern Auswahl, zwei Schalter und Regler, bei Zahlen Vergleich, Wert und Bereich, bei
        // Texten das Feld und zwei Schalter, bei Farben nur der Regler.
        let mut h = 10.0 + 50.0 + 62.0 + match &case.sight {
            Sight::Image { .. } => 62.0 + 72.0 + 52.0,
            Sight::Number { .. } => 62.0 + 62.0 + 44.0,
            Sight::Text { .. } => 62.0 + 72.0,
            Sight::Color { .. } => 52.0,
        };
        if vague {
            h += 42.0;
        }
        if has_area {
            h += 40.0;
        }
        if lost {
            h += 42.0;
        }
        let card = R::new(f.x - 6.0, f.y, f.w + 12.0, h);
        let back = f.ui.t.hover;
        f.ui.g.fill(card, 12.0, back.a(back.3 * 0.6));
        f.ui.g.stroke(card, 12.0, 1.0, if lost { red } else { edge });
        let (fx, fw) = (f.x, f.w);
        f.x += 4.0;
        f.w -= 8.0;
        f.y += 10.0;

        // Kopf: Vorschau, Bezeichnung, verschieben und entfernen
        let mut top = R::new(f.x, f.y, f.w, 40.0);
        f.y += 50.0;
        let look = top.cut_left(56.0);
        top.cut_left(10.0);
        let lid = f.id(&name("look"));
        let resp = f.ui.hit(lid, look);
        f.ui.g.fill(look, 9.0, field);
        let line = match &case.sight {
            Sight::Image { file, .. } => {
                if f.ui.g.image(&self.store.image(file), look.inset(3.0), 5.0).is_none() {
                    f.ui.g.icon(ic::WARNING, look, 16.0, red);
                }
                tr("Bild zu sehen").to_string()
            }
            Sight::Color { x, y, rgb: c, .. } => {
                f.ui.g.fill(look, 9.0, rgb(*c));
                tf!("bei {}, {}", x, y)
            }
            Sight::Number { above, value, .. } => {
                f.ui.g.icon(ic::NUMBER, look, 18.0, text2);
                limit_text(*above, value)
            }
            Sight::Text { .. } => {
                f.ui.g.icon(ic::SEARCH, look, 18.0, text2);
                tr("Text zu lesen").to_string()
            }
        };
        let again = match case.sight {
            Sight::Image { .. } => Some(Pick::CaseImage(i, Some(c))),
            Sight::Number { .. } => Some(Pick::CaseNumber(i, Some(c))),
            Sight::Color { .. } => Some(Pick::CaseColor(i, Some(c))),
            Sight::Text { .. } => None,
        };
        if let Some(p) = again {
            f.ui.tip(look, resp.hover, tr("Neu aufnehmen"));
            if resp.clicked {
                self.cmds.push(Cmd::Pick(p));
            }
        }
        let mut slot = || top.cut_right(24.0).center(24.0, 24.0);
        let (del, down, up) = (slot(), slot(), slot());
        f.ui.g.text(&tf!("Fall {}", c + 1), R::new(top.x, top.y + 2.0, top.w, 18.0), 13.0, 600, text, Al::L);
        f.ui.g.text(&line, R::new(top.x, top.y + 20.0, top.w, 16.0), 11.0, 400, text2, Al::L);
        let ids = [f.id(&name("up")), f.id(&name("down")), f.id(&name("del"))];
        if c > 0 && f.ui.icon_button(ids[0], up, ic::CHEVRON_UP, tr("Nach oben")) {
            *swap = Some((c, c - 1));
        }
        if c + 1 < n && f.ui.icon_button(ids[1], down, ic::CHEVRON_DOWN, tr("Nach unten")) {
            *swap = Some((c, c + 1));
        }
        if f.ui.icon_button(ids[2], del, ic::CLOSE, tr("Fall entfernen")) {
            *remove = Some(c);
        }

        let fresh = f.run_choice(&name("run"), &mut case.run, targets);
        // Ein neuer Fall mit Text oder Zahl wartet gleich auf die Eingabe.
        let type_now = c + 1 == n && self.after == Some(After::Type);
        if let Sight::Image { file, .. } = &mut case.sight {
            self.pic_choice(f, &name("cfile"), tr("Bild"), file, None);
        }
        if let Sight::Text { text, .. } = &mut case.sight {
            f.label(tr("Gesuchter Text"));
            let tr_ = f.row(30.0);
            let tid = f.id(&name("ctext"));
            if type_now {
                self.after = None;
                f.ui.focus(tid);
            }
            let changed = f.ui.field(tid, tr_, text, tr("So, wie er dort steht"));
            f.mark(&name("ctext"), changed);
            if vague {
                f.y -= 4.0;
                let y = f.y;
                let ink = f.ui.t.readable(red);
                f.note(tr("Trag den Text ein, der dort zu lesen ist."), ink);
                f.y = y + 46.0;
            }
        }
        match &mut case.sight {
            Sight::Image { area, .. } | Sight::Text { area, .. } => {
                let mut click = case.found != Found::Nothing;
                if f.toggle(&name("click"), tr("Vorher anklicken"), &mut click) {
                    case.found = if click { Found::Click } else { Found::Nothing };
                }
                let mut part = area.is_some();
                if f.toggle(&name("part"), tr("Nur in einem Bereich"), &mut part) {
                    if part {
                        self.cmds.push(Cmd::Pick(Pick::CaseArea(i, c)));
                    } else {
                        *area = None;
                    }
                }
                if let Some(a) = area.filter(|_| has_area) {
                    f.y -= 4.0;
                    if f.button(&name("carea"), ic::CROP, &tf!("{} × {} bei {}, {}", a.w, a.h, a.x, a.y)) {
                        self.cmds.push(Cmd::Pick(Pick::CaseArea(i, c)));
                    }
                }
                if let Sight::Image { accuracy, .. } = &mut case.sight {
                    f.share(&name("cacc"), tr("Genauigkeit"), accuracy, 0.5, 1.0);
                }
            }
            Sight::Color { tolerance, .. } => f.tolerance(&name("ctol"), tolerance),
            Sight::Number { area: a, above, value } => {
                f.seg(&name("above"), tr("Die Zahl ist"), &[(tr("mindestens"), true), (tr("kleiner als"), false)], above);
                f.label(tr("Wert"));
                let vr = f.row(30.0);
                let vid = f.id(&name("value"));
                if type_now {
                    self.after = None;
                    f.ui.focus(vid);
                }
                let changed = f.ui.field(vid, vr, value, tr("Zum Beispiel 500 oder 2,5M"));
                f.mark(&name("value"), changed);
                if vague {
                    f.y -= 4.0;
                    let y = f.y;
                    let ink = f.ui.t.readable(red);
                    f.note(tr("Trag eine Zahl ein, auch mit K, M, B oder T."), ink);
                    f.y = y + 46.0;
                }
                if f.button(&name("narea"), ic::CROP, &tf!("{} × {} bei {}, {}", a.w, a.h, a.x, a.y)) {
                    self.cmds.push(Cmd::Pick(Pick::CaseNumber(i, Some(c))));
                }
            }
        }
        (f.x, f.w) = (fx, fw);
        f.y = card.bottom() + 10.0;
        fresh
    }

    // Dock

    fn dock(&mut self, ui: &mut Ui, d: R) {
        let (menu, hi, lo) = (ui.t.menu, ui.t.edge_hi, ui.t.edge_lo);
        let (text2, red, blue, on) = (ui.t.text2, ui.t.red, ui.t.blue, ui.t.on_accent);
        ui.g.frost(d, DOCK_H / 2.0, 18.0, menu);
        ui.g.edge(d, DOCK_H / 2.0, hi, lo);
        let tight = d.w < 680.0;
        let mut c = d;
        c.cut_left(10.0);
        let rec = c.cut_left(44.0);
        c.cut_left(6.0);
        let play = c.cut_left(44.0);
        c.cut_left(if tight { 10.0 } else { 14.0 });

        // Auslöser wie bei der Kamera
        let rid = id("record", 0);
        let resp = ui.hit(rid, rec.center(44.0, 44.0));
        let grow = ui.animate(rid, if resp.held { -1.5 } else if resp.hover { 1.0 } else { 0.0 }, 18.0);
        let ring = if ui.t.dark { C::hex(0xFFFFFF) } else { C::hex(0x1C1C1E).a(0.75) };
        ui.g.ring(rec.cx(), rec.cy(), 20.0, 2.5, ring);
        ui.g.circle(rec.cx(), rec.cy(), 15.0 + grow, red);
        ui.tip(rec, resp.hover, &tf!("Aufnehmen ({})", vk_name(self.settings.record_vk)));
        if resp.clicked {
            ui.blur();
            self.cmds.push(Cmd::Record);
        }

        let pid = id("play", 0);
        let busy = matches!(self.mode, Mode::Play(_) | Mode::Wait { .. });
        let ready = busy || self.doc.mac().runs();
        let resp = ui.hit(pid, play.center(44.0, 44.0));
        let grow = ui.animate(pid, if resp.held { -1.5 } else if resp.hover { 1.0 } else { 0.0 }, 18.0);
        ui.g.circle(play.cx(), play.cy(), 20.0 + grow, blue.a(if ready { 1.0 } else { 0.35 }));
        if busy {
            ui.g.fill(play.center(13.0, 13.0), 3.0, on);
        } else {
            // Ein Dreieck wirkt erst leicht nach rechts versetzt mittig.
            ui.g.icon(ic::PLAY, play.offset(1.0, 0.0), 17.0, on.a(if ready { 1.0 } else { 0.7 }));
        }
        ui.tip(play, resp.hover, &format!("{} ({})", if busy { tr("Stoppen") } else { tr("Abspielen") }, vk_name(self.settings.play_vk)));
        if resp.clicked {
            ui.blur();
            self.cmds.push(if busy { Cmd::Stop } else { Cmd::Play });
        }

        let old = self.doc.mac().repeat;
        let mut r = old;
        let mut group = 0;
        let cur = self.doc.cur;
        c.cut_right(14.0);
        let speed = c.cut_right(72.0).center(72.0, 32.0);
        c.cut_right(10.0);
        let seg = c.cut_left(if tight { 222.0 } else { 256.0 });
        c.cut_left(10.0);
        let modes = [RepeatMode::Count, RepeatMode::Duration, RepeatMode::Clock, RepeatMode::Endless];
        let mut m = modes.iter().position(|x| *x == r.mode).unwrap_or(0);
        if ui.segmented(id("mode", cur), seg.center(seg.w, 32.0), &[tr("Anzahl"), tr("Dauer"), tr("Uhrzeit"), tr("Endlos")], &mut m) {
            r.mode = modes[m.min(3)];
        }
        let mut z = c.center(c.w, 32.0);
        let num = |ui: &mut Ui, z: &mut R, group: &mut u64, name: &str, w: f32, v: u64, max: u64, unit: &str| -> u64 {
            let mut f = v as f64;
            let nid = id(name, cur);
            let box_r = z.cut_left(w);
            z.cut_left(6.0);
            if ui.number(nid, box_r, &mut f, 0.0, max as f64, 1.0, unit) {
                *group = nid;
            }
            f.round().max(0.0) as u64
        };
        match r.mode {
            RepeatMode::Count => {
                r.count = num(ui, &mut z, &mut group, "count", 96.0, r.count as u64, 99_999, tr("Mal")).max(1) as u32;
            }
            RepeatMode::Duration => {
                let (h, min, s) = split_hms(r.duration_s);
                let k = (z.w - 12.0) / 3.0;
                let h2 = num(ui, &mut z, &mut group, "hms_h", k - 4.0, h, 99, tr("h"));
                let m2 = num(ui, &mut z, &mut group, "hms_m", k + 8.0, min, 59, tr("min"));
                let s2 = num(ui, &mut z, &mut group, "hms_s", k - 4.0, s, 59, tr("s"));
                if (h2, m2, s2) != (h, min, s) {
                    r.duration_s = join_hms(h2, m2, s2);
                }
            }
            RepeatMode::Clock => {
                let (h, min) = (r.clock_min as u64 / 60, r.clock_min as u64 % 60);
                let h2 = num(ui, &mut z, &mut group, "ch", 44.0, h, 23, "");
                ui.g.text(":", R::new(z.x - 6.0, z.y - 1.0, 6.0, z.h), 13.0, 600, text2, Al::C);
                let m2 = num(ui, &mut z, &mut group, "cm", 44.0, min, 59, "");
                r.clock_min = (h2.min(23) * 60 + m2.min(59)) as u32;
                let now = seconds_today();
                let tomorrow = now + until_clock(now, r.clock_min) >= 86_400;
                ui.g.text(if tomorrow { tr("Uhr, morgen") } else { tr("Uhr") }, z, 12.0, 400, text2, Al::L);
            }
            RepeatMode::Endless => {
                let key = vk_name(self.doc.mac().hotkey.unwrap_or(self.settings.play_vk));
                ui.g.text(&tf!("Stopp mit {}", key), z, 12.0, 400, text2, Al::L);
            }
        }
        let names: Vec<String> = SPEEDS.iter().map(|s| describe::speed(*s)).collect();
        let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let near = |v: f32| (0..SPEEDS.len()).min_by(|a, b| (SPEEDS[*a] - v).abs().total_cmp(&(SPEEDS[*b] - v).abs())).unwrap_or(1);
        let mut s = near(r.speed);
        if ui.dropdown(id("speed", cur), speed, &names, &mut s) {
            r.speed = SPEEDS[s.min(SPEEDS.len() - 1)];
        }
        if r != old {
            self.doc.change(group, |m| m.repeat = r);
        }
    }

    // Meldung

    fn toast_rect(&mut self, ui: &mut Ui, body: R, floor: f32) -> Option<R> {
        let t = self.toast.as_ref()?;
        let act = t.act.as_ref().map_or(0.0, |a| ui.g.measure(a.0, 13.0, 600) + 30.0);
        let want = ui.g.measure(&t.text, 13.0, 400) + 58.0 + act;
        let max = (body.w - 40.0).min(620.0);
        let (w, h) = if want <= max { (want, 40.0) } else { (max, 58.0) };
        Some(R::new(body.cx() - w / 2.0, floor - 12.0 - h, w, h))
    }

    fn toast_view(&mut self, ui: &mut Ui, r: R) {
        let Some(t) = &self.toast else { return };
        let (menu, hi, lo, text, blue) = (ui.t.menu, ui.t.edge_hi, ui.t.edge_lo, ui.t.text, ui.t.blue);
        let (glyph, c) = match t.tone {
            Tone::Info => (ic::INFO, ui.t.text2),
            Tone::Good => (ic::CHECK, ui.t.green),
            Tone::Bad => (ic::WARNING, ui.t.orange),
        };
        let rad = if r.h > 44.0 { 18.0 } else { r.h / 2.0 };
        ui.g.frost(r, rad, 18.0, menu);
        ui.g.edge(r, rad, hi, lo);
        let mut z = r;
        z.cut_left(14.0);
        ui.g.icon(glyph, z.cut_left(18.0), 15.0, c);
        z.cut_left(8.0);
        z.cut_right(14.0);
        let mut done = None;
        if let Some((label, act)) = &t.act {
            let w = ui.g.measure(label, 13.0, 600) + 20.0;
            let b = z.cut_right(w).center(w, 28.0).offset(6.0, 0.0);
            z.cut_right(4.0);
            let resp = ui.hit(id("toastact", 0), b);
            if resp.hover {
                let h = ui.t.hover;
                ui.g.fill(b, 9.0, h);
            }
            let ink = ui.t.readable(blue);
            ui.g.text(label, b, 13.0, 600, ink, Al::C);
            if resp.clicked {
                done = Some(act.clone());
            }
        }
        if r.h > 44.0 {
            ui.g.para(&t.text, R::new(z.x, r.y + 11.0, z.w, r.h - 14.0), 13.0, 400, text, Al::L);
        } else {
            ui.g.text(&t.text, z, 13.0, 400, text, Al::L);
        }
        let Some(act) = done else { return };
        self.toast = None;
        self.again = true;
        match act {
            Act::Undo => self.undo(),
            Act::Settings => self.open_view(View::Settings),
            Act::Log => self.open_view(View::Log),
            Act::Config(file, data) => self.restore_config(&file, &data),
            Act::Reveal(path) => self.cmds.push(Cmd::Reveal(path)),
            Act::Restart => self.cmds.push(Cmd::Restart),
            Act::Track(tid) => {
                if let Some(t) = self.doc.mac().tracks.iter().position(|t| t.id == tid) {
                    self.doc.open_track(t);
                }
            }
        }
    }

    // Bilder, Protokoll, Einstellungen

    /// Überschrift einer Ansicht. Liefert den freien Platz rechts für Knöpfe.
    fn title(&mut self, ui: &mut Ui, r: &mut R, title: &str) -> R {
        let c = ui.t.text;
        let head = r.cut_top(HEAD_H - 14.0);
        let w = ui.g.measure(title, 22.0, 600) + 20.0;
        ui.g.text(title, R::new(head.x + 12.0, head.y + 4.0, w, 34.0), 22.0, 600, c, Al::L);
        R::new(head.x + w, head.y + 4.0, head.w - w, 34.0)
    }

    fn head_button(&mut self, ui: &mut Ui, room: &mut R, name: &str, icon: char, label: &str) -> bool {
        let b = room.cut_right(ui.g.measure(label, 13.0, 600) + 46.0);
        room.cut_right(8.0);
        self.solid.push(b);
        ui.button(id(name, 0), b, Some(icon), label, Kind::Plain)
    }

    fn configs_view(&mut self, ui: &mut Ui, mut r: R) {
        let (text, text2, text3, hover, blue, on) = (ui.t.text, ui.t.text2, ui.t.text3, ui.t.hover, ui.t.blue, ui.t.on_color);
        let mut room = self.title(ui, &mut r, tr("Configs"));
        let right = room.right();
        if self.head_button(ui, &mut room, "confsave", ic::SAVE, tr("Makro speichern")) {
            // Welches gemeint ist, sieht man hier nicht, deshalb fragt ein Menü.
            let items = self.doc.macros.iter().map(|m| item('\0', if m.name.trim().is_empty() { tr("Ohne Namen") } else { &m.name })).collect();
            ui.open_menu(id("confmenu", 0), right - 200.0, room.bottom() + 4.0, items);
        }
        if self.head_button(ui, &mut room, "confadd", ic::IMPORT, tr("Hinzufügen##eine Datei")) {
            self.cmds.push(Cmd::AddConfigs);
        }
        if let Some(i) = ui.take_menu(id("confmenu", 0)) {
            ui.blur();
            self.save_config(i);
        }
        if self.configs.is_empty() {
            let w = r.w.min(420.0);
            let x = r.cx() - w / 2.0;
            let y = r.cy() - 60.0;
            ui.g.icon(ic::LIBRARY, R::new(x, y, w, 36.0), 30.0, text3);
            ui.g.text(tr("Noch keine Configs"), R::new(x, y + 48.0, w, 22.0), 15.0, 600, text, Al::C);
            let body = tr("Speichere ein fertiges Makro samt Bildern oder zieh eine .lazyloop-Datei hierher. So hast du deine Configs immer griffbereit und kannst sie weitergeben.");
            ui.g.para(body, R::new(x, y + 76.0, w, 80.0), 13.0, 400, text2, Al::C);
            return;
        }
        if self.config.is_some() {
            let mut p = r.cut_right(INSP_W);
            r.cut_right(PAD);
            p.h -= 2.0;
            self.config_panel(ui, p);
        }
        const H: f32 = 64.0;
        let y0 = scroll(ui, id("configs", 0), r, self.configs.len() as f32 * (H + 8.0) + 4.0);
        let (mut pick, mut load) = (None, None);
        for (i, c) in self.configs.iter().enumerate() {
            let row = R::new(r.x, y0 + i as f32 * (H + 8.0), r.w, H);
            if row.bottom() < r.y || row.y > r.bottom() {
                continue;
            }
            let resp = ui.hit_round(id("conf", i), row, 16.0);
            panel(ui, row);
            if resp.hover {
                ui.g.fill(row, 16.0, hover);
            }
            if self.config.as_ref() == Some(&c.file) {
                ui.g.stroke(row, 16.0, 2.0, blue);
            }
            let look = R::new(row.x + 14.0, row.y + 14.0, 36.0, 36.0);
            ui.g.fill(look, 10.0, if c.inside.is_some() { blue } else { text3 });
            ui.g.icon(if c.inside.is_some() { ic::LIBRARY } else { ic::WARNING }, look, 17.0, on);
            let mut z = row;
            z.cut_left(62.0);
            z.cut_right(14.0);
            let line = match &c.inside {
                Some((m, pics)) => {
                    let bw = ui.g.measure(tr("Laden##eine Config"), 13.0, 600) + 32.0;
                    let b = z.cut_right(bw).center(bw, 32.0);
                    z.cut_right(12.0);
                    if ui.button(id("confload", i), b, None, tr("Laden##eine Config"), Kind::Plain) {
                        load = Some(c.file.clone());
                    }
                    let steps = m.tracks.iter().map(|t| t.steps.len()).sum();
                    let mut s = plural(steps, "Schritt|Schritte");
                    if !pics.is_empty() {
                        s += &format!(", {}", plural(pics.len(), "Bild|Bilder"));
                    }
                    s
                }
                None => tr("Nicht lesbar").into(),
            };
            ui.g.text(stem(&c.file), R::new(z.x, row.y + 13.0, z.w, 19.0), 13.0, 600, text, Al::L);
            ui.g.text(&line, R::new(z.x, row.y + 33.0, z.w, 16.0), 11.0, 400, text2, Al::L);
            if resp.clicked {
                pick = Some(c.file.clone());
            }
        }
        ui.scroll_end();
        if let Some(f) = load {
            ui.blur();
            self.load_config(&f);
        } else if pick.is_some() {
            ui.blur();
            self.select_config(pick);
        }
    }

    fn config_panel(&mut self, ui: &mut Ui, r: R) {
        panel(ui, r);
        let Some(file) = self.config.clone() else { return };
        let Some(i) = self.configs.iter().position(|c| c.file == file) else { return };
        let (text2, red) = (ui.t.text2, ui.t.readable(ui.t.red));
        let clip = R::new(r.x, r.y + 1.0, r.w, r.h - 2.0);
        let y0 = scroll(ui, id("confpanel", 0), clip, self.conf_h);
        let mut f = Form { ui, x: r.x + 16.0, w: r.w - 32.0, y: y0 + 16.0, seed: 900_000 + i, hit: 0, loops: false };
        f.label(tr("Name"));
        let nr = f.row(30.0);
        let nid = f.id("confname");
        f.ui.field(nid, nr, &mut self.config_name, tr("Name"));
        let editing = f.ui.editing();

        let c = &self.configs[i];
        let part = |a: usize, z: usize| c.day.get(a..z).unwrap_or("");
        if c.day == stats::today() {
            f.note(tr("Heute gespeichert."), text2);
        } else {
            f.note(&tf!("Gespeichert am {}", lang::day(part(8, 10), part(5, 7))), text2);
        }
        let mut known = false;
        let mut load = false;
        if let Some((m, pics)) = &c.inside {
            // Lange Listen kürzen, sonst rutschen die Knöpfe aus dem Bild.
            let names = |v: Vec<&str>| {
                let more = v.len().saturating_sub(8);
                let s = v.iter().take(8).copied().collect::<Vec<_>>().join(", ");
                if more > 0 { s + &tf!(" und {} weitere", more) } else { s }
            };
            f.label(tr("Abläufe"));
            f.note(&names(m.tracks.iter().map(|t| t.name.as_str()).collect()), text2);
            if !pics.is_empty() {
                f.label(tr("Bilder"));
                f.note(&names(pics.iter().map(|p| bare(p)).collect()), text2);
            }
            if let Some(t) = &m.target {
                f.label(tr("Fenster"));
                f.note(&target_name(t), text2);
            }
            f.rule();
            known = self.doc.find(&m.id).is_some();
            f.note(
                if known {
                    tr("Dieses Makro steht schon in deiner Liste. Laden ersetzt es durch den gespeicherten Stand.")
                } else {
                    tr("Laden legt das Makro samt Bildern in deine Liste.")
                },
                text2,
            );
            let lr = f.row(32.0);
            let lid = f.id("confload2");
            load = f.ui.button(lid, lr, None, tr("Laden##eine Config"), Kind::Primary);
        } else {
            f.note(tr("Diese Datei ist beschädigt oder stammt aus einer neueren Version."), red);
        }
        let update = known && f.button("confupd", ic::REFRESH, tr("Neuen Stand speichern"));
        let show = f.button("confshow", ic::FOLDER, tr("Im Ordner zeigen"));
        let dr = f.row(32.0);
        let did = f.id("confdel");
        let del = f.ui.button(did, dr, Some(ic::DELETE), tr("In den Papierkorb"), Kind::Danger);
        let end = f.y;
        ui.scroll_end();
        let h = end - y0 + 4.0;
        if (h - self.conf_h).abs() > 0.5 {
            self.conf_h = h;
            self.again = true;
        }
        if !editing && self.config_name != stem(&file) {
            self.rename_config();
            self.again = true;
        } else if load {
            self.load_config(&file);
        } else if update {
            self.update_config();
        } else if show {
            self.cmds.push(Cmd::Reveal(self.store.config(&file)));
        } else if del {
            self.cmds.push(Cmd::TrashConfig(file));
        }
    }

    fn pics_view(&mut self, ui: &mut Ui, mut r: R) {
        let (text, text2, hover, blue) = (ui.t.text, ui.t.text2, ui.t.hover, ui.t.blue);
        let mut room = self.title(ui, &mut r, tr("Bilder"));
        if self.head_button(ui, &mut room, "picnew", ic::CAMERA, tr("Aufnehmen##ein Bild")) {
            self.cmds.push(Cmd::Pick(Pick::NewPic));
        }
        if self.head_button(ui, &mut room, "picimp", ic::IMPORT, tr("Importieren")) {
            self.cmds.push(Cmd::ImportPics);
        }
        if self.pics.is_empty() {
            let w = r.w.min(400.0);
            let x = r.cx() - w / 2.0;
            let y = r.cy() - 60.0;
            let text3 = ui.t.text3;
            ui.g.icon(ic::IMAGES, R::new(x, y, w, 36.0), 30.0, text3);
            ui.g.text(tr("Noch keine Bilder"), R::new(x, y + 48.0, w, 22.0), 15.0, 600, text, Al::C);
            let body = tr("Nimm einen Ausschnitt vom Bildschirm auf oder zieh PNG-Dateien hierher. Jeder Bild-Schritt kann sie benutzen.");
            ui.g.para(body, R::new(x, y + 76.0, w, 60.0), 13.0, 400, text2, Al::C);
            return;
        }
        if self.pic.is_some() {
            let mut p = r.cut_right(INSP_W);
            r.cut_right(PAD);
            p.h -= 2.0;
            self.pic_panel(ui, p);
        }
        let cols = ((r.w + 10.0) / 160.0).floor().max(1.0);
        let cw = (r.w - (cols - 1.0) * 10.0) / cols;
        let ch = 146.0;
        let rows = (self.pics.len() as f32 / cols).ceil();
        let y0 = scroll(ui, id("pics", 0), r, rows * (ch + 10.0) + 4.0);
        let mut pick = None;
        for (i, file) in self.pics.iter().enumerate() {
            let (cx, cy) = ((i % cols as usize) as f32, (i / cols as usize) as f32);
            let c = R::new(r.x + cx * (cw + 10.0), y0 + cy * (ch + 10.0), cw, ch);
            if c.bottom() < r.y || c.y > r.bottom() {
                continue;
            }
            let resp = ui.hit(id("pic", i), c);
            panel(ui, c);
            if resp.hover {
                ui.g.fill(c, 16.0, hover);
            }
            if self.pic.as_ref() == Some(file) {
                ui.g.stroke(c, 16.0, 2.0, blue);
            }
            ui.g.image(&self.store.image(file), R::new(c.x + 12.0, c.y + 12.0, c.w - 24.0, 82.0), 4.0);
            ui.g.text(bare(file), R::new(c.x + 12.0, c.y + 101.0, c.w - 24.0, 18.0), 13.0, 600, text, Al::L);
            let n = self.doc.users(file).len();
            let line = if n == 0 { tr("Unbenutzt").to_string() } else { tf!("In {}", plural(n, "Makro|Makros")) };
            ui.g.text(&line, R::new(c.x + 12.0, c.y + 119.0, c.w - 24.0, 16.0), 11.0, 400, text2, Al::L);
            if resp.clicked {
                pick = Some(file.clone());
            }
        }
        ui.scroll_end();
        if pick.is_some() {
            ui.blur();
            self.select_pic(pick);
        }
    }

    fn pic_panel(&mut self, ui: &mut Ui, r: R) {
        panel(ui, r);
        let Some(file) = self.pic.clone() else { return };
        let (text2, field) = (ui.t.text2, ui.t.field);
        let seed = self.pics.iter().position(|p| *p == file).unwrap_or(0);
        let mut f = Form { ui, x: r.x + 16.0, w: r.w - 32.0, y: r.y + 16.0, seed: 800_000 + seed, hit: 0, loops: false };
        let b = f.row(150.0);
        f.ui.g.fill(b, 9.0, field);
        f.ui.g.image(&self.store.image(&file), b.inset(8.0), 4.0);
        if let Some((w, h)) = self.image_size(&file) {
            f.y -= 4.0;
            f.note(&tf!("{} × {} Pixel", w, h), text2);
        }
        f.label(tr("Name"));
        let nr = f.row(30.0);
        let nid = f.id("picname");
        f.ui.field(nid, nr, &mut self.pic_name, tr("Name"));
        let editing = f.ui.editing();
        let users = self.doc.users(&file);
        if users.is_empty() {
            f.note(tr("Kein Makro benutzt dieses Bild."), text2);
        } else {
            f.note(&tf!("Benutzt in {}.", users.iter().map(|u| tf!("„{}“", u)).collect::<Vec<_>>().join(", ")), text2);
        }
        let shoot = f.button("picshoot", ic::CAMERA, tr("Neu aufnehmen"));
        let dr = f.row(32.0);
        let del = ui.button(id("picdel", seed), dr, Some(ic::DELETE), tr("In den Papierkorb"), Kind::Danger);
        if !editing && self.pic_name != bare(&file) {
            self.rename_pic();
            self.again = true;
        }
        if shoot {
            self.cmds.push(Cmd::Pick(Pick::Retake));
        }
        if del {
            self.delete_pic();
        }
    }

    /// Was das gewählte Makro geschafft hat: Kennzahlen, Verlauf und was erkannt wurde.
    fn stats_view(&mut self, ui: &mut Ui, mut r: R) {
        let (text, text2, text3, lo, blue, field) = (ui.t.text, ui.t.text2, ui.t.text3, ui.t.edge_lo, ui.t.blue, ui.t.field);
        let mut room = self.title(ui, &mut r, tr("Statistik"));
        let seg = room.cut_right(270.0).center(270.0, 32.0);
        room.cut_right(8.0);
        let pick = room.cut_right(room.w.min(200.0)).center(room.w.min(200.0), 32.0);
        self.solid.extend([seg, pick]);
        ui.segmented(id("span", 0), seg, &[tr("Heute"), tr("7 Tage"), tr("90 Tage")], &mut self.span);
        let names: Vec<String> = self.doc.macros.iter().map(|m| m.name.clone()).collect();
        let names: Vec<&str> = names.iter().map(|n| if n.trim().is_empty() { tr("Ohne Namen") } else { n }).collect();
        let mut cur = self.doc.cur;
        if ui.dropdown(id("statmac", 0), pick, &names, &mut cur) {
            self.doc.open(cur);
            self.again = true;
        }

        let mid = self.doc.mac().id.clone();
        let today = stats::today();
        let sum = self.stats.since(&mid, &stats::back(&today, [0, 6, stats::KEEP - 1][self.span.min(2)]));
        let y0 = scroll(ui, id("stats", 0), r, self.stats_h);
        let mut y = y0 + 2.0;

        let tiles = [
            (tr("Laufzeit"), describe::clock(sum.secs)),
            (tr("Treffer"), lang::thousands(sum.hits)),
            (tr("Runden"), lang::thousands(sum.rounds)),
            (tr("Festgehangen"), lang::thousands(sum.stuck)),
        ];
        let tw = (r.w - 30.0) / 4.0;
        for (i, (name, value)) in tiles.iter().enumerate() {
            let t = R::new(r.x + i as f32 * (tw + 10.0), y, tw, 74.0);
            panel(ui, t);
            ui.g.text(name, R::new(t.x + 14.0, t.y + 12.0, t.w - 24.0, 16.0), 12.0, 400, text2, Al::L);
            ui.g.text(value, R::new(t.x + 14.0, t.y + 32.0, t.w - 24.0, 30.0), 22.0, 600, text, Al::L);
        }
        y += 84.0;

        // Verlauf: ein Balken je Tag
        const DAYS: u32 = 14;
        let days: Vec<(String, u64)> = (0..DAYS)
            .rev()
            .map(|n| {
                let d = stats::back(&today, n);
                let hits = self.stats.day(&mid, &d).map_or(0, |x| x.hits);
                (d, hits)
            })
            .collect();
        let c = R::new(r.x, y, r.w, 176.0);
        panel(ui, c);
        ui.g.text(tr("Treffer in den letzten 14 Tagen"), R::new(c.x + 16.0, c.y + 12.0, c.w - 32.0, 18.0), 13.0, 600, text, Al::L);
        let plot = R::new(c.x + 16.0, c.y + 54.0, c.w - 32.0, 88.0);
        ui.g.fill(R::new(plot.x, plot.bottom(), plot.w, 1.0), 0.0, lo);
        let top = days.iter().map(|d| d.1).max().unwrap_or(0);
        let step = plot.w / DAYS as f32;
        let bw = (step - 8.0).clamp(4.0, 28.0);
        let best = days.iter().rposition(|d| d.1 == top);
        for (i, (date, n)) in days.iter().enumerate() {
            let slot = R::new(plot.x + i as f32 * step, plot.y - 18.0, step, plot.h + 40.0);
            let resp = ui.hit(id("bar", i), slot);
            let h = if *n == 0 { 2.0 } else { (plot.h * *n as f32 / top as f32).max(4.0) };
            let b = R::new(slot.cx() - bw / 2.0, plot.bottom() - h, bw, h);
            let c = if *n == 0 { lo } else { blue.a(if resp.hover { 1.0 } else { 0.82 }) };
            // Unten gerade, oben rund.
            ui.g.push_clip(R::new(b.x, b.y, b.w, h));
            ui.g.fill(R::new(b.x, b.y, b.w, h + 4.0), if *n == 0 { 0.0 } else { 4.0 }, c);
            ui.g.pop_clip();
            if top > 0 && best == Some(i) {
                ui.g.text(&lang::thousands(*n), R::new(slot.x - 20.0, b.y - 18.0, slot.w + 40.0, 16.0), 11.0, 600, text, Al::C);
            }
            let part = |a: usize, z: usize| date.get(a..z).unwrap_or("");
            let name = lang::day(part(8, 10), part(5, 7));
            // Heute steht immer da, davor jeder zweite Tag.
            if (DAYS as usize - 1 - i) % 2 == 0 {
                ui.g.text(&name, R::new(slot.x - 10.0, plot.bottom() + 8.0, slot.w + 20.0, 16.0), 11.0, 400, text2, Al::C);
            }
            ui.tip(slot, resp.hover, &format!("{name}: {}", plural(*n as usize, "Treffer|Treffer")));
        }
        y += 186.0;

        // Was erkannt wurde, das Häufigste zuerst
        let mac = self.doc.mac();
        let mut list: Vec<(Option<String>, String, u64)> = sum.pics.iter().map(|(f, n)| (Some(f.clone()), bare(f).to_string(), *n)).collect();
        list.extend(sum.runs.iter().filter_map(|(t, n)| Some((None, mac.track(t)?.name.clone(), *n))));
        list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        const ROW_H: f32 = 44.0;
        let l = R::new(r.x, y, r.w, if list.is_empty() { 96.0 } else { list.len() as f32 * ROW_H + 48.0 });
        panel(ui, l);
        ui.g.text(tr("Bilder und Abläufe"), R::new(l.x + 16.0, l.y + 12.0, l.w - 32.0, 18.0), 13.0, 600, text, Al::L);
        if list.is_empty() {
            let line = if sum == Day::default() { tr("In diesem Zeitraum lief das Makro noch nicht.") } else { tr("Noch nichts erkannt.") };
            ui.g.text(line, R::new(l.x + 16.0, l.y + 44.0, l.w - 32.0, 20.0), 13.0, 400, text2, Al::L);
        }
        let most = list.first().map_or(1, |x| x.2.max(1)) as f32;
        for (i, (file, name, n)) in list.iter().enumerate() {
            let row = R::new(l.x + 16.0, l.y + 40.0 + i as f32 * ROW_H, l.w - 32.0, ROW_H);
            if row.bottom() < r.y || row.y > r.bottom() {
                continue;
            }
            let look = R::new(row.x, row.y + 6.0, 48.0, 32.0);
            ui.g.fill(look, 7.0, field);
            let shown = file.as_ref().is_some_and(|f| ui.g.image(&self.store.image(f), look.inset(3.0), 4.0).is_some());
            if !shown {
                ui.g.icon(if file.is_some() { ic::IMAGES } else { ic::BOLT }, look, 14.0, text3);
            }
            let x = look.right() + 12.0;
            let count = lang::thousands(*n);
            let nw = ui.g.measure(&count, 13.0, 600) + 4.0;
            ui.g.text(name, R::new(x, row.y + 5.0, row.right() - x - nw - 8.0, 19.0), 13.0, 400, text, Al::L);
            ui.g.text(&count, R::new(row.right() - nw, row.y + 5.0, nw, 19.0), 13.0, 600, text, Al::R);
            let bar = R::new(x, row.y + 28.0, row.right() - x, 4.0);
            ui.g.fill(bar, 2.0, field);
            ui.g.fill(R::new(bar.x, bar.y, (bar.w * *n as f32 / most).max(4.0), 4.0), 2.0, blue);
        }
        y += l.h + 8.0;
        ui.scroll_end();
        if (y - y0 - self.stats_h).abs() > 0.5 {
            self.stats_h = y - y0;
            self.again = true;
        }
    }

    fn log_view(&mut self, ui: &mut Ui, mut r: R) {
        let (text, text2) = (ui.t.text, ui.t.text2);
        let mut room = self.title(ui, &mut r, tr("Protokoll"));
        if self.head_button(ui, &mut room, "logdir", ic::FOLDER, tr("Ordner öffnen")) {
            self.cmds.push(Cmd::Folder);
        }
        let mut note = tr("Was beim Abspielen passiert ist, das Neueste zuerst.").to_string();
        if !self.settings.log {
            note = tr("Das Protokoll ist ausgeschaltet. In den Einstellungen kannst du es wieder einschalten.").into();
        } else if let Some(e) = self.log.error() {
            note = tf!("Das Protokoll lässt sich gerade nicht schreiben: {}", e);
        }
        ui.g.text(&note, R::new(r.x + 12.0, r.y - 14.0, r.w - 24.0, 18.0), 12.0, 400, text2, Al::L);
        r.cut_top(12.0);
        panel(ui, r);
        if self.log_lines.is_empty() {
            ui.g.text(tr("Hier steht noch nichts. Spiel ein Makro ab."), r, 13.0, 400, text2, Al::C);
            return;
        }
        let clip = R::new(r.x, r.y + 1.0, r.w, r.h - 2.0);
        let y0 = scroll(ui, id("log", 0), clip, self.log_lines.len() as f32 * 22.0 + 20.0);
        for (i, l) in self.log_lines.iter().enumerate() {
            let row = R::new(r.x + 16.0, y0 + 10.0 + i as f32 * 22.0, r.w - 32.0, 22.0);
            if row.bottom() < r.y || row.y > r.bottom() {
                continue;
            }
            // "2026-01-31 14:05:09 Text"
            let (stamp, rest) = l.split_at_checked(19).unwrap_or(("", l));
            let short = match (stamp.get(8..10), stamp.get(5..7), stamp.get(11..)) {
                (Some(day), Some(month), Some(time)) => {
                    format!("{} {time}", lang::day(day, month))
                }
                _ => String::new(),
            };
            ui.g.text(&short, R::new(row.x, row.y, 104.0, row.h), 12.0, 400, text2, Al::L);
            ui.g.text(rest.trim_start(), R::new(row.x + 112.0, row.y, row.w - 112.0, row.h), 12.0, 400, text, Al::L);
        }
        ui.scroll_end();
    }

    fn settings_view(&mut self, ui: &mut Ui, mut r: R) {
        let (text2, orange) = (ui.t.text2, ui.t.orange);
        self.title(ui, &mut r, tr("Einstellungen"));
        let y0 = scroll(ui, id("setscroll", 0), r, self.set_h);
        let w = r.w.min(720.0);
        let mut p = Page { x: r.x + (r.w - w) / 2.0, w, y: y0 + 2.0, row: 0.0, first: true };
        let before = self.settings.clone();
        let base = Settings::default();
        let mut s = self.settings.clone();

        let reset = p.group(ui, 0, tr("Allgemein"), 6);
        let lr = p.line(ui, tr("Sprache"), tr("Gilt sofort, auch für Meldungen und das Protokoll."), 190.0, 30.0);
        let auto = tf!("Wie Windows ({})", lang::ALL.iter().find(|l| l.0 == lang::system()).map_or("English", |l| l.1));
        let mut names = vec![auto.as_str()];
        names.extend(lang::ALL.iter().map(|l| l.1));
        let mut sel = s.lang.and_then(|x| lang::ALL.iter().position(|l| l.0 == x)).map_or(0, |p| p + 1);
        if ui.dropdown(id("setlang", 0), lr, &names, &mut sel) {
            s.lang = sel.checked_sub(1).and_then(|i| lang::ALL.get(i)).map(|l| l.0);
        }
        p.toggle(ui, "settray", tr("Beim Schließen weiterlaufen"), tr("LazyLoop bleibt neben der Uhr und reagiert auf deine Tasten."), &mut s.close_to_tray);
        let mut auto = self.autostart;
        if p.toggle(ui, "setauto", tr("Mit Windows starten"), tr("Nützlich, wenn du einen Zeitplan benutzt."), &mut auto) {
            self.cmds.push(Cmd::Autostart(auto));
        }
        p.toggle(ui, "sethide", tr("Ohne Fenster starten"), tr("LazyLoop liegt dann nur neben der Uhr."), &mut s.start_hidden);
        p.toggle(ui, "setlog", tr("Protokoll führen"), tr("Schreibt mit, was beim Abspielen passiert."), &mut s.log);
        let br = p.line(ui, tr("Ablageordner"), &short_path(&self.store.root), 142.0, 32.0);
        if ui.button(id("setdir", 0), br, Some(ic::FOLDER), tr("Ordner öffnen"), Kind::Plain) {
            self.cmds.push(Cmd::Folder);
        }
        if reset {
            (s.lang, s.close_to_tray, s.log, s.start_hidden) = (base.lang, base.close_to_tray, base.log, base.start_hidden);
            if self.autostart {
                self.cmds.push(Cmd::Autostart(false));
            }
        }

        let reset = p.group(ui, 4, tr("Darstellung"), 7);
        p.seg(ui, "sett", tr("Aussehen"), tr("Hell, dunkel oder so wie Windows."), &[(tr("System"), ThemeMode::System), (tr("Hell"), ThemeMode::Light), (tr("Dunkel"), ThemeMode::Dark)], &mut s.theme);
        let accents = [tr("Automatisch"), tr("Blau"), tr("Violett"), tr("Rosa"), tr("Rot"), tr("Orange"), tr("Gelb"), tr("Grün"), tr("Graphit")];
        let ar = p.line(ui, tr("Akzentfarbe"), tr("Für Knöpfe, Auswahl und Schalter."), Ui::SWATCHES_W, 32.0);
        ui.swatches(id("setaccent", 0), ar, &accents, &mut s.accent);
        let gr = p.line(ui, tr("Deckkraft"), tr("Wie stark der Hintergrund das Glas verdeckt."), 200.0, 20.0);
        let mut v = s.glass as f32;
        if ui.slider(id("setglass", 0), gr, &mut v, 0.0, 100.0) {
            s.glass = v.round() as u8;
        }
        p.toggle(ui, "setmotion", tr("Weiche Übergänge"), tr("Ausgeschaltet erscheint alles sofort."), &mut s.motion);
        p.seg(ui, "setover", tr("Anzeige beim Abspielen"), tr("Pille mit Stopp-Knopf, kleine Anzeige oder keine."), &[(tr("Pille"), Overlay::Pill), (tr("Klein"), Overlay::Small), (tr("Keine"), Overlay::Off)], &mut s.overlay);
        let pr = p.line(ui, tr("Platz der Anzeige"), tr("Liegt sie im Weg, weicht sie von allein aus."), 190.0, 30.0);
        let seats = [
            (tr("Oben links"), Corner::TopLeft),
            (tr("Oben"), Corner::Top),
            (tr("Oben rechts"), Corner::TopRight),
            (tr("Unten links"), Corner::BottomLeft),
            (tr("Unten"), Corner::Bottom),
            (tr("Unten rechts"), Corner::BottomRight),
        ];
        let names = seats.map(|x| x.0);
        let mut sel = seats.iter().position(|x| x.1 == s.corner).unwrap_or(1);
        if ui.dropdown(id("setseat", 0), pr, &names, &mut sel) {
            s.corner = seats[sel.min(5)].1;
        }
        p.toggle(ui, "setsound", tr("Töne"), tr("Beim Start, am Ende und wenn etwas schiefgeht."), &mut s.sound);
        if reset {
            (s.theme, s.motion, s.overlay, s.corner, s.sound) = (base.theme, base.motion, base.overlay, base.corner, base.sound);
            (s.skin, s.accent, s.glass) = (base.skin, base.accent, base.glass);
        }
        let skins =
            [tr("Glas"), tr("Mitternacht"), tr("Ozean"), tr("Wald"), tr("Abendrot"), tr("Rosé"), tr("Mono"), tr("Kontrast")];
        ui.g.text(tr("Farbwelt"), R::new(p.x + 16.0, p.y, 300.0, 24.0), 12.0, 600, text2, Al::L);
        p.y += 28.0;
        let h = Ui::skins_height(p.w - 32.0);
        panel(ui, R::new(p.x, p.y, p.w, h + 28.0));
        ui.skins(id("setskin", 0), R::new(p.x + 16.0, p.y + 16.0, p.w - 32.0, h), &skins, &mut s.skin);
        p.y += h + 28.0 + 18.0;

        let reset = p.group(ui, 1, tr("Aufnahme"), 3);
        self.key_line(ui, &mut p, 0, tr("Aufnahme starten und beenden"), &mut s.record_vk, Hot::Record);
        p.toggle(ui, "setmoves", tr("Mausbewegungen aufnehmen"), tr("Nimmt den ganzen Weg der Maus auf, nicht nur die Klicks."), &mut s.record_moves);
        p.toggle(ui, "setmerge", tr("Getippten Text zusammenfassen"), tr("Aus vielen Tasten wird ein Text-Schritt, den du ändern kannst."), &mut s.merge_text);
        if reset {
            (s.record_moves, s.merge_text) = (base.record_moves, base.merge_text);
            if s.play_vk != base.record_vk {
                s.record_vk = base.record_vk;
            }
        }

        let reset = p.group(ui, 2, tr("Wiedergabe"), 8);
        self.key_line(ui, &mut p, 1, tr("Abspielen und stoppen"), &mut s.play_vk, Hot::Play);
        let what = if crate::live::possible() { tr("Zeigt Rahmen um alles, was gesucht und erkannt wird.") } else { tr("Geht erst ab Windows 10 Version 2004.") };
        p.toggle(ui, "setlive", tr("Live-Ansicht"), what, &mut s.live);
        p.toggle(ui, "setawake", tr("PC wach halten"), tr("Solange ein Makro läuft, bleibt der Bildschirm an."), &mut s.keep_awake);
        let mut v = s.countdown_s as f64;
        if p.number(ui, "setcount", tr("Vorlauf"), tr("So lange wartet LazyLoop vor dem ersten Schritt."), &mut v, 0.0, 60.0, 1.0, tr("s")) {
            s.countdown_s = v.round().clamp(0.0, 60.0) as u32;
        }
        let mut v = s.click_ms as f64;
        if p.number(ui, "setclick", tr("Klickdauer"), tr("Übersieht ein Spiel Klicks, stell den Wert höher."), &mut v, 33.0, 1000.0, 10.0, tr("ms")) {
            s.click_ms = v.round().clamp(33.0, 1000.0) as u32;
        }
        p.toggle(ui, "setcorner", tr("Notbremse in der Ecke"), tr("Maus ganz nach links oben schieben stoppt alles."), &mut s.corner_stop);
        p.toggle(ui, "setuser", tr("Pause, wenn du übernimmst"), tr("Benutzt du Maus oder Tastatur, wartet das Makro."), &mut s.pause_on_user);
        let mut v = s.resume_after_s as f64;
        if p.number(ui, "setresume", tr("Weitermachen nach"), tr("So lange musst du nichts anfassen, bis es weitergeht."), &mut v, 1.0, 600.0, 1.0, tr("s")) {
            s.resume_after_s = v.round().clamp(1.0, 600.0) as u32;
        }
        if reset {
            (s.keep_awake, s.countdown_s, s.click_ms) = (base.keep_awake, base.countdown_s, base.click_ms);
            (s.corner_stop, s.pause_on_user, s.resume_after_s) = (base.corner_stop, base.pause_on_user, base.resume_after_s);
            s.live = base.live;
            if s.record_vk != base.play_vk {
                s.play_vk = base.play_vk;
            }
        }

        let reset = p.group(ui, 3, tr("Bilderkennung"), 3);
        let mut v = s.image_interval_ms as f64;
        if p.number(ui, "setint", tr("Abstand beim Suchen"), tr("Kleiner reagiert schneller, größer schont den Prozessor."), &mut v, 10.0, 5000.0, 10.0, tr("ms")) {
            s.image_interval_ms = v.round().clamp(10.0, 5000.0) as u64;
        }
        let mut v = (s.default_accuracy as f64 * 100.0).round();
        if p.number(ui, "setacc", tr("Genauigkeit für neue Bilder"), tr("Höher verwechselt weniger, niedriger findet auch Ähnliches."), &mut v, 50.0, 100.0, 1.0, "%") {
            s.default_accuracy = (v.clamp(50.0, 100.0) / 100.0) as f32;
        }
        let mut v = s.default_timeout_s as f64;
        if p.number(ui, "settime", tr("Wartezeit für neue Bilder"), tr("Kommt das Bild bis dahin nicht, macht der Schritt anders weiter."), &mut v, 0.0, 86_400.0, 1.0, tr("s")) {
            s.default_timeout_s = v.round().max(0.0) as u32;
        }
        if reset {
            (s.image_interval_ms, s.default_accuracy, s.default_timeout_s) =
                (base.image_interval_ms, base.default_accuracy, base.default_timeout_s);
        }

        self.phone_group(ui, &mut p, &mut s.phone);
        self.update_group(ui, &mut p, &mut s.update);

        let hint = tr("Läuft ein Programm mit Adminrechten, kann LazyLoop es nur steuern, wenn du auch LazyLoop als Administrator startest.");
        ui.g.icon(ic::SHIELD, R::new(p.x + 14.0, p.y, 20.0, 18.0), 16.0, orange);
        p.y += ui.g.para(hint, R::new(p.x + 44.0, p.y, p.w - 60.0, 60.0), 12.0, 400, text2, Al::L) + 16.0;
        ui.scroll_end();
        let h = p.y - y0;
        if (h - self.set_h).abs() > 0.5 {
            self.set_h = h;
            self.again = true;
        }
        if s != before {
            self.log.set_on(s.log);
            self.settings = s;
            crate::live::set(self.settings.live);
            speak(&self.settings);
            self.settings_dirty = true;
        }
    }

    /// Nachrichten aufs Handy. Die Adresse ist geheim und nur beim Eintragen zu sehen.
    fn phone_group(&mut self, ui: &mut Ui, p: &mut Page, s: &mut Phone) {
        let base = Phone::default();
        let service = phone::service(&s.url);
        let reset = p.group(ui, 5, tr("Nachrichten aufs Handy"), if service.is_some() { 7 } else { 1 });
        let Some(name) = service else {
            let r = p.line(ui, tr("Adresse"), tr("Webhook aus Discord oder ein Thema von ntfy.sh."), 270.0, 30.0);
            let fid = id("setphone", 0);
            ui.field(fid, r, &mut self.phone_draft, "https://…");
            if !ui.editing() && !self.phone_draft.trim().is_empty() {
                let url = self.phone_draft.trim().to_string();
                if phone::valid(&url) {
                    s.url = url;
                    self.phone_draft.clear();
                    let name = phone::service(&s.url).unwrap_or_default();
                    self.say(Tone::Good, tf!("Nachrichten gehen jetzt an {}. Schick dir am besten gleich eine Probe.", name));
                } else if self.phone_bad != url {
                    self.phone_bad = url;
                    self.say(Tone::Bad, tr("Damit kann LazyLoop nichts anfangen. Die Adresse beginnt mit https:// und kommt aus Discord oder von ntfy."));
                }
            }
            return;
        };
        let r = p.line(ui, tr("Adresse"), &tf!("Verbunden mit {}. Die Adresse bleibt auf diesem PC.", name), 110.0, 32.0);
        if ui.button(id("phonedel", 0), r, None, tr("Trennen"), Kind::Plain) {
            s.url.clear();
        }
        let r = p.line(ui, tr("Probenachricht"), tr("Kommt sie an, ist alles richtig eingestellt."), 110.0, 32.0);
        if ui.button(id("phonetest", 0), r, None, if self.testing { tr("Läuft …") } else { tr("Schicken") }, Kind::Plain) && !self.testing {
            self.cmds.push(Cmd::PhoneTest);
        }
        p.toggle(ui, "phoneend", tr("Wenn ein Makro endet"), tr("Nicht, wenn du es selbst stoppst."), &mut s.ended);
        p.toggle(ui, "phonestuck", tr("Wenn ein Makro festhängt"), tr("Dafür muss in den Optionen des Makros die Hilfe an sein."), &mut s.stuck);
        p.toggle(ui, "phonegone", tr("Wenn das Fenster verschwindet"), tr("Zum Beispiel, weil das Programm abgestürzt ist."), &mut s.gone);
        p.toggle(ui, "phoneshot", tr("Bild vom Fenster mitschicken"), tr("Nur das gebundene Fenster, nie der ganze Bildschirm."), &mut s.shot);
        let mut v = s.every_h as f64;
        if p.number(ui, "phonehour", tr("Zwischenstand alle"), tr("Kurze Statistik, solange ein Makro läuft. 0 heißt nie."), &mut v, 0.0, 24.0, 1.0, tr("h")) {
            s.every_h = v.round().clamp(0.0, 24.0) as u32;
        }
        if reset {
            *s = Phone { url: std::mem::take(&mut s.url), ..base };
        }
    }

    fn update_group(&mut self, ui: &mut Ui, p: &mut Page, auto: &mut bool) {
        if p.group(ui, 6, tr("Updates"), 2) {
            *auto = Settings::default().update;
        }
        p.toggle(ui, "setupdate", tr("Automatisch aktualisieren"), tr("Lädt neue Versionen von GitHub. Sie gelten ab dem nächsten Start."), auto);
        let line = match &self.update {
            Update::Unknown => tr("Noch nicht nachgesehen.").into(),
            Update::Search => tr("Sieht auf GitHub nach …").into(),
            Update::Load(v) => tf!("{} wird geladen …", v),
            Update::Current => tr("Das ist die neueste.").into(),
            Update::Ready(v) => tf!("{} liegt bereit und gilt ab dem nächsten Start.", v),
            Update::Failed(e) => e.clone(),
        };
        let ready = matches!(self.update, Update::Ready(_));
        let label = match () {
            _ if ready => tr("Neu starten"),
            _ if self.update.busy() => tr("Läuft …"),
            _ => tr("Jetzt suchen"),
        };
        let r = p.line(ui, &tf!("Version {}", update::VERSION), &line, 130.0, 32.0);
        if ui.button(id("updatenow", 0), r, None, label, if ready { Kind::Primary } else { Kind::Plain }) && !self.update.busy() {
            self.cmds.push(if ready { Cmd::Restart } else { Cmd::Update });
        }
    }

    fn key_line(&mut self, ui: &mut Ui, p: &mut Page, i: usize, title: &str, vk: &mut u16, own: Hot) {
        let bad = self.hot_failed.contains(vk);
        let sub = if bad { tr("Gehört schon einem anderen Programm. Wähl eine andere Taste.") } else { tr("Gilt überall. Klick auf die Taste, um sie zu ändern.") };
        let r = p.line(ui, title, sub, 134.0, 32.0);
        if let Some((k, _)) = key_field(ui, id("setkey", i), r, &vk_name(*vk), bad) {
            if self.accept_hotkey(k.vk, &own) {
                *vk = k.vk;
            }
        }
    }

    // Pille und kleine Anzeige

    fn pill_view(&mut self, ui: &mut Ui, w: f32, h: f32) {
        // Öffnet sich aus der Mitte.
        let t = if self.motion { (self.pill_since.elapsed().as_secs_f32() / PILL_OPEN.as_secs_f32()).min(1.0) } else { 1.0 };
        self.again = t < 1.0;
        let e = 1.0 - (1.0 - t).powi(4);
        let r = R::new(0.0, 0.0, w, h).center(120.0 + (w - 120.0) * e, h * (0.8 + 0.2 * e));
        let rad = self.shape.radius().min(r.h / 2.0);
        let (hi, lo) = (ui.t.edge_hi, ui.t.edge_lo);
        ui.backdrop(r, rad);
        ui.g.push_clip(r);
        ui.g.push_opacity(r, ((t - 0.35) / 0.65).clamp(0.0, 1.0));
        let full = R::new(0.0, 0.0, w, h);
        match &self.mode {
            Mode::Idle => self.pill_idle(ui, full),
            Mode::Wait { id, until } => {
                let (id, left) = (id.clone(), until.saturating_duration_since(Instant::now()));
                self.pill_wait(ui, full, &id, left.as_secs_f32().ceil() as u64);
            }
            &Mode::Record { since, count } => self.pill_record(ui, full, since, count),
            Mode::Play(_) => self.pill_play(ui, full),
        }
        ui.g.pop_opacity();
        ui.g.pop_clip();
        ui.g.edge(r, rad, hi, lo);
    }

    fn pill_stop(&mut self, ui: &mut Ui, r: R, c: C) {
        let b = R::new(r.x + 10.0, r.cy() - 18.0, 36.0, 36.0);
        self.solid.push(b);
        let resp = ui.hit(id("pillstop", 0), b);
        let on = if c == ui.t.red { ui.t.on_color } else { ui.t.on_accent };
        ui.g.circle(b.cx(), b.cy(), if resp.hover { 18.0 } else { 17.0 }, c);
        ui.g.fill(b.center(12.0, 12.0), 3.0, on);
        if resp.clicked {
            self.cmds.push(Cmd::Stop);
        }
    }

    fn pill_record(&mut self, ui: &mut Ui, r: R, since: Instant, count: usize) {
        let (text, text2, red) = (ui.t.text, ui.t.text2, ui.t.red);
        self.pill_stop(ui, r, red);
        let used = keycap(ui, r.right() - 18.0, r.cy(), &vk_name(self.settings.record_vk), text2);
        let x = r.x + 58.0;
        let w = r.right() - 18.0 - used - 10.0 - x;
        ui.g.text(&describe::clock(since.elapsed().as_secs()), R::new(x, r.y + 9.0, w, 20.0), 15.0, 600, text, Al::L);
        let line = if count == 0 { tr("Aufnahme läuft").into() } else { plural(count, "Eingabe|Eingaben") };
        ui.g.text(&line, R::new(x, r.y + 29.0, w, 17.0), 12.0, 400, text2, Al::L);
    }

    /// Taste, die die laufende Wiedergabe stoppt.
    fn stop_key(&self, id: &str) -> String {
        vk_name(self.doc.find(id).and_then(|m| m.hotkey).unwrap_or(self.settings.play_vk))
    }

    fn pill_wait(&mut self, ui: &mut Ui, r: R, id: &str, left: u64) {
        let (text, text2, blue) = (ui.t.text, ui.t.text2, ui.t.blue);
        self.pill_stop(ui, r, blue);
        let used = keycap(ui, r.right() - 18.0, r.cy(), &self.stop_key(id), text2);
        let x = r.x + 58.0;
        let w = r.right() - 18.0 - used - 10.0 - x;
        ui.g.text(&tf!("Los geht es in {} s", left), R::new(x, r.y + 9.0, w, 20.0), 13.0, 600, text, Al::L);
        let name = self.doc.find(id).map_or("", |m| m.name.as_str());
        ui.g.text(name, R::new(x, r.y + 28.0, w, 17.0), 12.0, 400, text2, Al::L);
    }

    fn pill_play(&mut self, ui: &mut Ui, r: R) {
        let (text, text2, blue, press, orange) = (ui.t.text, ui.t.text2, ui.t.blue, ui.t.press, ui.t.orange);
        self.pill_stop(ui, r, blue);
        let Mode::Play(p) = &self.mode else { return };
        let used = keycap(ui, r.right() - 18.0, r.cy(), &self.stop_key(&p.id), text2);
        let eye = R::new(r.right() - 18.0 - used - 36.0, r.cy() - 15.0, 30.0, 30.0);
        let live = self.settings.live;
        let resp = ui.hit(id("pilllive", 0), eye);
        if resp.hover {
            let hover = ui.t.hover;
            ui.g.fill(eye, 9.0, hover);
        }
        ui.g.icon(if live { ic::EYE } else { ic::EYE_OFF }, eye, 15.0, if live { blue } else { text2 });
        ui.tip(eye, resp.hover, tr("Live-Ansicht"));
        self.solid.push(eye);
        let x = r.x + 58.0;
        let w = eye.x - 8.0 - x;
        let gone = p.since.elapsed();
        let left = p.limit.map(|l| l.saturating_sub(gone));
        let (title, c) = match &p.progress.paused {
            // Reines Orange wäre auf hellem Glas kaum zu lesen.
            Some(why) => (tf!("Pausiert: {}", why), if ui.t.dark { orange } else { orange.mix(C::BLACK, 0.35) }),
            None if p.progress.label.is_empty() => (tr("Läuft").into(), text),
            None => (p.progress.label.clone(), text),
        };
        ui.g.text(&title, R::new(x, r.y + 7.0, w, 20.0), 13.0, 600, c, Al::L);
        ui.g.text(&play_line(&p.progress, &p.repeat, p.steps, left), R::new(x, r.y + 25.0, w, 17.0), 12.0, 400, text2, Al::L);
        if let Some(s) = play_share(&p.progress, &p.repeat, p.steps, gone, p.limit) {
            let bar = R::new(x, r.bottom() - 10.0, w, 3.0);
            ui.g.fill(bar, 1.5, press);
            ui.g.fill(R::new(bar.x, bar.y, (bar.w * s).max(3.0), 3.0), 1.5, blue);
        }
        if resp.clicked {
            self.set_live(!live);
        }
    }

    fn pill_idle(&mut self, ui: &mut Ui, r: R) {
        let (text, text2, red, blue, on) = (ui.t.text, ui.t.text2, ui.t.red, ui.t.blue, ui.t.on_accent);
        let rec = R::new(r.x + 10.0, r.cy() - 18.0, 36.0, 36.0);
        let play = rec.offset(42.0, 0.0);
        let open = R::new(r.right() - 44.0, r.cy() - 16.0, 32.0, 32.0);
        self.solid.extend([rec, play, open]);
        let a = ui.hit(id("pillrec", 0), rec);
        let ring = if ui.t.dark { C::hex(0xFFFFFF) } else { C::hex(0x1C1C1E).a(0.75) };
        ui.g.ring(rec.cx(), rec.cy(), 16.0, 2.0, ring);
        ui.g.circle(rec.cx(), rec.cy(), if a.hover { 12.5 } else { 12.0 }, red);
        let b = ui.hit(id("pillplay", 0), play);
        ui.g.circle(play.cx(), play.cy(), if b.hover { 17.0 } else { 16.0 }, blue);
        ui.g.icon(ic::PLAY, play.offset(1.0, 0.0), 13.0, on);
        if a.clicked {
            self.cmds.push(Cmd::Record);
        }
        if b.clicked {
            self.cmds.push(Cmd::Play);
        }
        let x = play.right() + 12.0;
        let w = open.x - 8.0 - x;
        let m = self.doc.mac();
        ui.g.text(&m.name, R::new(x, r.y + 9.0, w, 20.0), 13.0, 600, text, Al::L);
        let line = self.toast.as_ref().map_or_else(|| summary(&m.tracks[0], m.repeat.speed), |t| t.text.clone());
        ui.g.text(&line, R::new(x, r.y + 28.0, w, 17.0), 12.0, 400, text2, Al::L);
        if ui.icon_button(id("pillopen", 0), open, ic::FULL, tr("Fenster öffnen")) {
            self.cmds.push(Cmd::Pill(false));
        }
    }

    /// Statusanzeige in der Ecke, nur zum Hinsehen.
    fn small_view(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let (text, text2, orange, blue) = (ui.t.text, ui.t.text2, ui.t.orange, ui.t.blue);
        let (hi, lo) = (ui.t.edge_hi, ui.t.edge_lo);
        let r = R::new(0.0, 0.0, w, h);
        let rad = self.shape.radius();
        ui.backdrop(r, rad);
        ui.g.edge(r, rad, hi, lo);
        if let Mode::Wait { until, .. } = &self.mode {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32().ceil();
            ui.g.text(&tf!("Los geht es in {} s", left), r, 13.0, 600, text, Al::C);
        }
        let Mode::Play(p) = &self.mode else { return };
        let used = keycap(ui, r.right() - 14.0, r.cy(), &self.stop_key(&p.id), text2);
        let paused = p.progress.paused.as_ref();
        ui.g.circle(r.x + 17.0, r.y + 19.0, 4.0, if paused.is_some() { orange } else { blue });
        let x = r.x + 30.0;
        let w = r.right() - 14.0 - used - 8.0 - x;
        let title = paused.or(Some(&p.progress.label)).filter(|s| !s.is_empty()).map_or(tr("Läuft"), |s| s.as_str());
        ui.g.text(title, R::new(x, r.y + 9.0, w, 20.0), 13.0, 600, text, Al::L);
        let line = tf!("{}, {} Treffer", describe::clock(p.since.elapsed().as_secs()), p.progress.hits);
        ui.g.text(&line, R::new(x, r.y + 28.0, w, 17.0), 12.0, 400, text2, Al::L);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Gfx;
    use crate::ui::{Ev, VK_DELETE, VK_DOWN, VK_ENTER, VK_HOME};

    /// Bedient die Oberfläche ohne Fenster, mit Maus und Tastatur wie von Hand.
    struct Rig {
        a: App,
        ui: Ui,
        w: f32,
        h: f32,
    }

    impl Rig {
        fn new() -> Rig {
            let g = Gfx::offscreen(WIN_W as u32, WIN_H as u32, 1.0).unwrap();
            let mut ui = Ui::new(g, true);
            ui.motion = false;
            let mut a = App::demo_in(&std::env::temp_dir().join(format!("lazyloop-ui-{}", new_id())));
            a.motion = false;
            a.refresh_pics();
            let mut r = Rig { a, ui, w: WIN_W, h: WIN_H };
            r.frame();
            r
        }

        fn frame(&mut self) {
            for n in 0.. {
                self.ui.begin();
                self.a.frame(&mut self.ui, self.w, self.h);
                let moving = self.ui.end().unwrap();
                if !moving && !self.a.again {
                    return;
                }
                assert!(n < 50, "Die Oberfläche kommt nicht zur Ruhe");
            }
        }

        fn events(&mut self, all: &[Ev]) {
            for e in all {
                self.ui.event(*e);
                self.frame();
            }
        }

        fn click(&mut self, x: f32, y: f32) {
            self.events(&[Ev::Move(x, y), Ev::Down(x, y), Ev::Up(x, y)]);
        }

        fn right(&mut self, x: f32, y: f32) {
            self.events(&[Ev::Move(x, y), Ev::RightDown(x, y)]);
        }

        fn key_with(&mut self, vk: u16, mods: Mods) {
            let scan = input::key_from_vk(vk).scan;
            for down in [true, false] {
                self.events(&[Ev::Key { vk, scan, ext: false, down, mods }]);
            }
        }

        fn key(&mut self, vk: u16) {
            self.key_with(vk, Mods::default());
        }

        fn ctrl(&mut self, c: u8) {
            self.key_with(c as u16, Mods { ctrl: true, ..Mods::default() });
        }

        fn typed(&mut self, s: &str) {
            for c in s.chars() {
                self.events(&[Ev::Char(c)]);
            }
        }

        /// Wählt den n-ten Eintrag des offenen Menüs.
        fn menu(&mut self, n: usize) {
            assert!(self.ui.menu_open(), "Es ist kein Menü offen");
            self.key(VK_HOME);
            for _ in 0..n {
                self.key(VK_DOWN);
            }
            self.key(VK_ENTER);
            assert!(!self.ui.menu_open());
        }

        fn step(&self, i: usize) -> &Action {
            &self.a.doc.steps()[i].action
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.a.store.root);
        }
    }

    const X: f32 = 400.0;
    fn row(i: usize) -> f32 {
        141.0 + i as f32 * ROW
    }

    #[test]
    fn steps_by_mouse_and_keyboard() {
        let mut r = Rig::new();
        r.click(X, row(1));
        assert_eq!(r.a.doc.sel, [1].into());
        // Neuer Schritt kommt hinter die Auswahl.
        r.click(912.0, 31.0);
        r.menu(5);
        assert!(matches!(r.step(2), Action::Wait { ms: 1000, .. }) && r.a.doc.sel == [2].into());
        r.key(VK_DELETE);
        assert!(matches!(r.step(2), Action::Click { .. }));
        r.ctrl(b'Z');
        r.ctrl(b'Z');
        assert_eq!(r.a.doc.steps().len(), 10);
        r.ctrl(b'Y');
        assert_eq!(r.a.doc.steps().len(), 11);
        r.ctrl(b'Z');
        // Zeile 1 unter Zeile 3 ziehen
        let from = r.step(0).clone();
        r.events(&[Ev::Move(X, row(0)), Ev::Down(X, row(0)), Ev::Move(X, row(1)), Ev::Move(X, row(2) + 20.0)]);
        assert!(r.a.drag.as_ref().is_some_and(|d| d.on && d.to == 3));
        r.events(&[Ev::Up(X, row(2) + 20.0)]);
        assert!(r.a.drag.is_none() && *r.step(2) == from && r.a.doc.sel == [2].into());
        // Rechtsklick, Ausschalten
        r.right(X, row(4));
        r.menu(2);
        assert!(!r.a.doc.steps()[4].enabled);
        // Klick ins Leere hebt die Auswahl auf, die Pfeiltasten beginnen neu.
        r.a.doc.open(1);
        r.frame();
        r.click(X, row(0));
        r.click(X, row(3));
        assert!(r.a.doc.sel.is_empty());
    }

    #[test]
    fn inspector_changes_key_and_time() {
        let mut r = Rig::new();
        r.click(X, row(0));
        // Tastenfeld, dann die Taste drücken
        r.click(854.0, 178.0);
        assert!(r.ui.capturing().is_some());
        r.key(b'Q' as u16);
        assert!(matches!(r.step(0), Action::Key { key, .. } if key.vk == b'Q' as u16), "{:?}", r.step(0));
        assert_eq!(r.a.doc.steps().len(), 10);
        // So lange gedrückt
        r.click(800.0, 304.0);
        r.ctrl(b'A');
        r.typed("2,5");
        r.key(VK_ENTER);
        assert!(matches!(r.step(0), Action::Key { hold_ms: 2500, .. }), "{:?}", r.step(0));
        // Tippen zählt als eine Änderung.
        r.ctrl(b'Z');
        assert!(matches!(r.step(0), Action::Key { hold_ms: 1200, .. }), "{:?}", r.step(0));
        // Ein anderer Schritt übernimmt nie den Wert des vorigen.
        r.click(800.0, 304.0);
        r.typed("9");
        let other = r.step(1).clone();
        r.click(X, row(1));
        assert_eq!(*r.step(1), other);
    }

    #[test]
    fn tracks_and_branches() {
        let mut r = Rig::new();
        // Wenn-dann öffnen, im ersten Fall "Neuer Ablauf" wählen
        r.click(X, row(3));
        let tracks = r.a.doc.mac().tracks.len();
        r.click(854.0, 264.0);
        // Drei Abläufe, dann "Nichts, einfach weiter", dann "Neuer Ablauf"
        r.menu(4);
        let m = r.a.doc.mac();
        assert_eq!(m.tracks.len(), tracks + 1);
        let Action::Branch(b) = &m.tracks[0].steps[3].action else { panic!() };
        assert_eq!(b.cases[0].run, Some(m.tracks[tracks].id.clone()));
        assert_eq!(m.tracks[tracks].mode, TrackMode::OnCall);
        assert!(!broken(m, &m.tracks[0].steps[3].action));
        r.ctrl(b'Z');
        assert_eq!(r.a.doc.mac().tracks.len(), tracks);
        // Reiter wechseln und umbenennen
        r.a.doc.clear_sel();
        r.frame();
        r.click(395.0, 95.0);
        assert_eq!(r.a.doc.track, 1);
        r.right(395.0, 95.0);
        r.menu(0);
        assert!(r.ui.editing());
        r.typed("Sammeln");
        r.key(VK_ENTER);
        assert_eq!((r.a.doc.trk().name.as_str(), r.a.rename), ("Sammeln", None));
        r.right(395.0, 95.0);
        r.menu(1);
        assert_eq!(r.a.doc.trk().mode, TrackMode::OnCall);
    }

    #[test]
    fn dock_and_sidebar() {
        let mut r = Rig::new();
        // Endlos, doppeltes Tempo
        r.click(599.0, 614.0);
        r.click(909.0, 614.0);
        r.menu(3);
        let rep = r.a.doc.mac().repeat;
        assert_eq!((rep.mode, rep.speed), (RepeatMode::Endless, 2.0));
        r.click(290.0, 614.0);
        r.click(341.0, 614.0);
        assert_eq!(std::mem::take(&mut r.a.cmds), [Cmd::Record, Cmd::Play]);
        // Anzahl eintippen
        r.click(410.0, 614.0);
        r.click(690.0, 614.0);
        r.ctrl(b'A');
        r.typed("25");
        r.key(VK_ENTER);
        assert_eq!((r.a.doc.mac().repeat.mode, r.a.doc.mac().repeat.count), (RepeatMode::Count, 25));
        // Anderes Makro öffnen, löschen, über die Meldung zurückholen
        r.click(100.0, 162.0);
        assert_eq!(r.a.doc.cur, 1);
        let n = r.a.doc.macros.len();
        r.right(100.0, 162.0);
        r.menu(3);
        assert_eq!(r.a.doc.macros.len(), n - 1);
        assert!(r.a.toast.is_some());
        r.ctrl(b'Z');
        assert_eq!(r.a.doc.macros.len(), n);
        // Fensterknöpfe
        for x in [30.0, 50.0, 70.0] {
            r.click(x, 30.0);
        }
        assert_eq!(std::mem::take(&mut r.a.cmds), [Cmd::Close, Cmd::Minimize, Cmd::Pill(true)]);
        assert!(r.a.drag_at(500.0, 60.0) && !r.a.drag_at(30.0, 30.0) && !r.a.drag_at(500.0, 300.0));
    }

    #[test]
    fn own_key_settings_and_starters() {
        let mut r = Rig::new();
        // Leeres Makro, Vorlage "Taste ständig wiederholen"
        r.click(100.0, 258.0);
        r.click(363.0, 445.0);
        assert!(r.a.doc.mac().runs(), "{:?}", r.a.doc.mac());
        assert!(r.ui.capturing().is_some());
        r.key(b'G' as u16);
        assert!(matches!(r.step(0), Action::Key { key, .. } if key.vk == b'G' as u16));
        r.ctrl(b'Z');
        r.ctrl(b'Z');
        r.click(608.0, 445.0);
        r.click(855.0, 445.0);
        assert_eq!(std::mem::take(&mut r.a.cmds), [Cmd::Pick(Pick::Starter(false)), Cmd::Pick(Pick::Starter(true))]);
        // Eigene Taste: vergebene ablehnen, freie nehmen
        r.click(700.0, 31.0);
        r.key(0x75);
        assert!(r.a.doc.mac().hotkey.is_none() && r.a.toast.as_ref().unwrap().text.contains("Bericht"));
        r.click(700.0, 31.0);
        r.key(0x74);
        assert_eq!(r.a.doc.mac().hotkey, Some(0x74));
        // Einstellungen
        r.click(100.0, 622.0);
        assert_eq!(r.a.view, View::Settings);
        r.click(934.0, 177.0);
        assert!(!r.a.settings.close_to_tray && r.a.settings_dirty);
        r.click(917.0, 80.0);
        assert!(r.a.settings.close_to_tray);
        // Sprache wählen und zurück zu der von Windows
        r.click(860.0, 123.0);
        r.menu(1);
        assert_eq!(r.a.settings.lang, Some(crate::lang::Lang::En));
        r.click(860.0, 123.0);
        r.menu(0);
        assert_eq!(r.a.settings.lang, None);
        r.click(934.0, 231.0);
        assert_eq!(std::mem::take(&mut r.a.cmds), [Cmd::Autostart(true)]);
        // Im höheren Fenster ist auch der Rest zu sehen.
        r.h = 2800.0;
        r.ui.g.resize(WIN_W as u32, 2800, 1.0).unwrap();
        r.frame();
        r.click(886.0, 809.0 + 2.0 * 54.0 + 74.0 + Ui::skins_height(688.0));
        r.key(0x7A);
        assert_eq!(r.a.settings.record_vk, 0x7A);
        // Adresse fürs Handy: Unsinn wird abgelehnt, eine echte ist danach nicht mehr zu sehen.
        let y = r.a.set_h + HEAD_H - 4.0 - 77.0 - 154.0;
        r.click(850.0, y);
        r.typed("handy");
        r.key(VK_ENTER);
        assert!(r.a.settings.phone.url.is_empty() && r.a.phone_draft == "handy");
        r.click(850.0, y);
        r.ctrl(b'A');
        r.typed("https://ntfy.sh/probe");
        r.key(VK_ENTER);
        assert_eq!((r.a.settings.phone.url.as_str(), r.a.phone_draft.as_str()), ("https://ntfy.sh/probe", ""));
        // Updates: Schalter, dann suchen, während der Suche nichts und danach neu starten
        let y = r.a.set_h + HEAD_H - 4.0 - 77.0;
        r.click(934.0, y - 54.0);
        assert!(!r.a.settings.update);
        for (now, want) in [
            (Update::Unknown, vec![Cmd::Update]),
            (Update::Search, vec![]),
            (Update::Failed("Keine Verbindung.".into()), vec![Cmd::Update]),
            (Update::Ready("9.0.0".into()), vec![Cmd::Restart]),
        ] {
            r.a.updated(now);
            r.frame();
            r.click(890.0, y);
            assert_eq!(std::mem::take(&mut r.a.cmds), want);
        }
        r.click(100.0, 2762.0);
        assert_eq!(r.a.view, View::Macro);
    }

    #[test]
    fn macro_options_and_messages() {
        let mut r = Rig::new();
        r.click(X, row(0));
        r.click(955.0, 63.0);
        assert!(r.a.options && r.a.doc.sel.is_empty());
        // Hilfe beim Festhängen einschalten
        r.click(955.0, 109.0);
        assert!(r.a.doc.mac().guard.on);
        r.ctrl(b'Z');
        assert!(!r.a.doc.mac().guard.on);
        // Ein Klick auf einen Schritt zeigt wieder ihn.
        r.click(X, row(0));
        assert!(!r.a.options && r.a.doc.sel == [0].into());
        // Nachricht hinzufügen und gleich lostippen
        r.click(912.0, 31.0);
        r.menu(13);
        assert!(r.ui.editing());
        r.typed("Fertig");
        r.key(VK_ENTER);
        assert_eq!(*r.step(1), Action::Notify { text: "Fertig".into(), shot: false });
        // Statistik: Zeitraum und anderes Makro
        r.click(100.0, 550.0);
        assert_eq!(r.a.view, View::Stats);
        r.click(945.0, 31.0);
        assert_eq!(r.a.span, 2);
        r.click(610.0, 31.0);
        r.menu(3);
        assert_eq!(r.a.doc.cur, 3);
    }

    /// Welche Zeilen Anfang und Ende einer Schleife sind.
    fn marks(r: &Rig) -> Vec<(usize, bool)> {
        let steps = r.a.doc.steps().iter().enumerate();
        steps.filter(|s| s.1.is_loop()).map(|(i, s)| (i, matches!(s.action, Action::Loop { .. }))).collect()
    }

    #[test]
    fn loops_by_hand() {
        let mut r = Rig::new();
        // Zeile 2 und 3 markieren und einpacken
        r.click(X, row(1));
        r.a.doc.click(2, true, false);
        r.right(X, row(2));
        r.menu(1);
        assert_eq!((marks(&r), r.a.doc.sel.clone()), (vec![(1, true), (4, false)], [1].into()));
        assert_eq!(*r.step(1), Action::Loop { times: Some(5) });
        // „Aktiv“ gilt für Anfang und Ende zusammen.
        for on in [false, true] {
            r.click(955.0, 419.0);
            let s = r.a.doc.steps();
            assert_eq!([s[1].enabled, s[2].enabled, s[3].enabled, s[4].enabled], [on, true, true, on]);
        }
        // Neue Schritte landen in der Schleife.
        r.click(912.0, 31.0);
        r.menu(5);
        assert!(matches!(r.step(2), Action::Wait { .. }) && marks(&r) == [(1, true), (5, false)]);
        // Am Anfang gezogen, kommt alles mit.
        r.events(&[Ev::Move(X, row(1)), Ev::Down(X, row(1)), Ev::Move(X, row(2)), Ev::Move(X, row(6) + 20.0)]);
        assert_eq!(r.a.doc.sel.len(), 5);
        r.events(&[Ev::Up(X, row(6) + 20.0)]);
        assert_eq!((marks(&r), r.a.doc.sel.clone()), (vec![(2, true), (6, false)], [2].into()));
        // Das Ende allein macht sie länger, über den Anfang hinaus geht es nicht.
        r.events(&[Ev::Move(X, row(6)), Ev::Down(X, row(6)), Ev::Move(X, row(7)), Ev::Move(X, row(7) + 20.0), Ev::Up(X, row(7) + 20.0)]);
        assert_eq!(marks(&r), [(2, true), (7, false)]);
        // Am unteren Rand ist die Liste ein Stück mitgelaufen.
        r.events(&[Ev::Move(X, 300.0), Ev::Wheel(30.0)]);
        r.events(&[Ev::Move(X, row(7)), Ev::Down(X, row(7)), Ev::Move(X, row(5)), Ev::Move(X, row(0)), Ev::Up(X, row(0))]);
        assert_eq!(marks(&r), [(2, true), (7, false)]);
        // Löschen nimmt nur Anfang und Ende weg.
        r.click(X, row(2));
        let n = r.a.doc.steps().len();
        r.key(VK_DELETE);
        assert_eq!((marks(&r), r.a.doc.steps().len()), (vec![], n - 2));
        // Aus dem Menü mit nur einem gewählten Schritt kommt eine leere dahinter.
        r.click(X, row(0));
        r.click(912.0, 31.0);
        r.menu(11);
        assert_eq!(marks(&r), [(1, true), (2, false)]);
    }

    #[test]
    fn text_and_counter_by_hand() {
        let mut r = Rig::new();
        r.click(X, row(0));
        r.click(912.0, 31.0);
        r.menu(7);
        assert!(r.ui.editing());
        r.typed("Start");
        r.key(VK_ENTER);
        assert!(matches!(r.step(1), Action::Find(s) if s.text == "Start" && s.found == Found::Click), "{:?}", r.step(1));
        for _ in 0..2 {
            r.click(912.0, 31.0);
            r.menu(12);
        }
        let name = |a: &Action| if let Action::Count(c) = a { c.name.clone() } else { panic!("{a:?}") };
        assert_eq!((name(r.step(2)), name(r.step(3))), ("Zähler".into(), "Zähler 2".into()));
        // Neuer Text-Fall im Wenn-dann: sofort lostippen
        r.a.doc.change(0, |m| {
            let Action::Branch(b) = &mut m.tracks[0].steps[6].action else { panic!() };
            b.cases = vec![Case { sight: Sight::Text { text: String::new(), area: None }, found: Found::Nothing, run: None }];
        });
        r.a.doc.select_only(6);
        r.a.after = Some(After::Type);
        r.frame();
        assert!(r.ui.editing());
        r.typed("Fertig");
        r.key(VK_ENTER);
        assert!(matches!(r.step(6), Action::Branch(b) if matches!(&b.cases[0].sight, Sight::Text { text, .. } if text == "Fertig")));
    }

    #[test]
    fn live_view_is_switched_on_the_pill() {
        let mut r = Rig::new();
        let (w, h) = Shape::Pill.size();
        (r.w, r.h) = (w, h);
        r.ui.g.resize(w as u32, h as u32, 1.0).unwrap();
        r.a.shape = Shape::Pill;
        let repeat = Repeat::default();
        r.a.mode = Mode::Play(Playing { id: String::new(), repeat, steps: 10, since: Instant::now(), limit: None, progress: Default::default() });
        r.frame();
        let eye = *r.a.solid.last().unwrap();
        for on in [true, false] {
            r.click(eye.cx(), eye.cy());
            assert_eq!((r.a.settings.live, r.a.settings_dirty), (on, true));
        }
    }

    #[test]
    fn picture_is_renamed_on_leaving_the_field() {
        let mut r = Rig::new();
        r.click(100.0, 514.0);
        assert_eq!((r.a.view, r.a.pics.len()), (View::Pics, 3));
        r.click(630.0, 120.0);
        assert_eq!(r.a.pic.as_deref(), Some("Weiter-Knopf.png"));
        r.click(850.0, 303.0);
        r.ctrl(b'A');
        r.typed("Los");
        r.key(VK_ENTER);
        assert_eq!(r.a.pic.as_deref(), Some("Los.png"));
        assert!(matches!(&r.a.doc.macros[0].tracks[0].steps[4].action, Action::Image(s) if s.file == "Los.png"));
    }

    #[test]
    fn configs_are_saved_loaded_and_renamed_by_hand() {
        let mut r = Rig::new();
        r.click(100.0, 478.0);
        assert_eq!((r.a.view, r.a.configs.len()), (View::Configs, 0));
        // Oben rechts speichern, das zweite Makro aus dem Menü
        r.click(930.0, 31.0);
        r.menu(1);
        assert_eq!(r.a.config.as_deref(), Some("Taste wiederholen.lazyloop"));
        // Rechtsklick in der Liste
        r.right(100.0, 114.0);
        r.menu(1);
        assert_eq!((r.a.configs.len(), r.a.config.as_deref()), (2, Some("Bericht bestätigen.lazyloop")));
        // Umbenennen im Feld rechts
        r.click(850.0, 119.0);
        r.ctrl(b'A');
        r.typed("Boss");
        r.key(VK_ENTER);
        assert_eq!(r.a.config.as_deref(), Some("Boss.lazyloop"));
        // Die Zeile wählt aus, ihr Knopf lädt.
        r.click(400.0, 184.0);
        assert_eq!((r.a.view, r.a.config.as_deref()), (View::Configs, Some("Taste wiederholen.lazyloop")));
        r.a.doc.delete_macro(1);
        r.click(660.0, 184.0);
        assert_eq!((r.a.view, r.a.doc.mac().name.as_str()), (View::Macro, "Taste wiederholen"));
    }

    #[test]
    fn export_and_update_are_easy_to_find() {
        let mut r = Rig::new();
        let right = WIN_W - PAD;
        let opts = r.ui.g.measure("Optionen", 12.0, 600) + 38.0;
        for (n, want) in [(0, vec![Cmd::Export(0)]), (2, vec![Cmd::ExportAll])] {
            r.click(right - opts - 40.0, 63.0);
            r.menu(n);
            assert_eq!(std::mem::take(&mut r.a.cmds), want);
        }
        r.click(right - opts - 40.0, 63.0);
        r.menu(1);
        assert_eq!((r.a.view, r.a.configs.len()), (View::Configs, 1));
        r.a.open_view(View::Macro);
        // Der Knopf in der Seitenleiste bleibt, wenn die Meldung weg ist.
        r.a.updated(Update::Ready("9.0.0".into()));
        r.a.toast = None;
        r.frame();
        r.click(100.0, 437.0);
        assert_eq!(std::mem::take(&mut r.a.cmds), [Cmd::Restart]);
    }

    #[test]
    fn tabs_show_whole_names_or_icons() {
        let want = [100.0, 100.0, 120.0, 105.0];
        assert_eq!(tab_widths(&want, 0, 500.0), want);
        assert_eq!(tab_widths(&want, 0, 290.0), [100.0, 100.0, 34.0, 34.0]);
        assert_eq!(tab_widths(&want, 3, 290.0), [100.0, 34.0, 34.0, 105.0]);
        // Sehr viele Reiter teilen sich den Platz.
        assert!((tab_widths(&[100.0; 20], 5, 300.0).iter().sum::<f32>() - 300.0).abs() < 0.01);
    }

    /// Kleinstes Fenster, viele Schritte, alle Ansichten: nichts darf abstürzen oder endlos neu zeichnen.
    #[test]
    fn small_window_and_every_view_settle() {
        let mut r = Rig::new();
        (r.w, r.h) = (MIN_W, MIN_H);
        r.ui.g.resize(MIN_W as u32, MIN_H as u32, 1.0).unwrap();
        for i in 0..r.a.doc.steps().len() {
            r.a.doc.select_only(i);
            r.a.reveal = Some(i);
            r.frame();
            r.events(&[Ev::Move(700.0, 300.0), Ev::Wheel(-30.0), Ev::Wheel(30.0)]);
        }
        r.a.save_config(0);
        for v in [View::Configs, View::Pics, View::Stats, View::Log, View::Settings, View::Macro] {
            r.a.open_view(v);
            r.frame();
            r.events(&[Ev::Move(500.0, 300.0), Ev::Wheel(-30.0)]);
        }
        for i in 0..r.a.doc.macros.len() {
            r.a.doc.open(i);
            r.a.options = true;
            r.a.doc.change(0, |m| (m.guard.on, m.plan.on, m.fit) = (true, true, Some(Fit { w: 9, h: 9, mode: FitMode::Scale })));
            r.frame();
            r.events(&[Ev::Move(700.0, 300.0), Ev::Wheel(-30.0), Ev::Wheel(30.0)]);
        }
        r.a.doc.open(0);
        let wait = Step::new(Action::Wait { ms: 1, random_ms: 0 }, 0);
        r.a.doc.change(0, |m| m.tracks[0].steps = vec![wait; 3000]);
        r.a.doc.select_only(2999);
        r.a.reveal = Some(2999);
        r.frame();
        for _ in 0..12 {
            r.a.doc.add_track(TrackMode::Side);
        }
        r.frame();
    }
}