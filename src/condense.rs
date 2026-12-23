//! Macht aus dem rohen Ereignisstrom der Aufnahme lesbare, bearbeitbare Schritte.

use crate::input::is_modifier;
use crate::model::*;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RawKind {
    Move,
    Btn(Button, bool),
    Wheel(i32, bool),
    Key(Key, bool),
    /// Rohe Mausbewegung bei verstecktem Zeiger.
    Look(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raw {
    pub t: u32,
    pub x: i32,
    pub y: i32,
    pub kind: RawKind,
    /// Der Zeiger war versteckt, die Maus steuert also gerade ein Spiel.
    pub hidden: bool,
}

pub struct Options<'a> {
    pub moves: bool,
    pub merge_text: bool,
    pub caps: bool,
    /// (Taste, Umschalt, AltGr, Feststell) -> Zeichen
    pub to_char: &'a dyn Fn(Key, bool, bool, bool) -> Option<char>,
}

const CLICK_SLOP: i32 = 6;
const LONG_PRESS: u32 = 400;
const DOUBLE_MS: u32 = 500;
const TEXT_GAP: u32 = 1500;
/// Nach so langer Ruhe beginnt eine neue Kamerabewegung.
const LOOK_GAP: u32 = 400;

struct Out {
    steps: Vec<(u32, u32, Action)>,
}

impl Out {
    fn push(&mut self, t0: u32, t1: u32, a: Action) {
        // Zwei schnelle Klicks an derselben Stelle werden ein Doppelklick.
        // Bei verstecktem Zeiger nicht, dort zählt der Abstand zwischen den Klicks.
        if let Action::Click { button: b, press: Press::Tap, double: false, x, y, at_cursor: false } = a {
            if let Some((_, pt1, Action::Click { button: pb, press: Press::Tap, double, x: px, y: py, at_cursor: false })) =
                self.steps.last_mut()
            {
                if !*double
                    && *pb == b
                    && (*px - x).abs() <= CLICK_SLOP
                    && (*py - y).abs() <= CLICK_SLOP
                    && t0.saturating_sub(*pt1) < DOUBLE_MS
                {
                    *double = true;
                    *pt1 = t1;
                    return;
                }
            }
        }
        self.steps.push((t0, t1, a));
    }
}

/// Bei verstecktem Zeiger ohne Zielpunkt, sonst würde die Wiedergabe die Kamera verreißen.
fn click(button: Button, press: Press, e: &Raw) -> Action {
    Action::Click { button, press, double: false, x: e.x, y: e.y, at_cursor: e.hidden }
}

pub fn condense(ev: &[Raw], opt: &Options) -> Vec<Step> {
    let mut out = Out { steps: vec![] };
    let mut held_btn: Vec<Button> = vec![];
    let mut held_key: HashSet<u16> = HashSet::new();
    let mut caps = opt.caps;
    let mut i = 0;
    while i < ev.len() {
        let e = ev[i];
        match e.kind {
            RawKind::Move => {
                let mut j = i;
                while j < ev.len() && ev[j].kind == RawKind::Move {
                    j += 1;
                }
                if opt.moves {
                    out.push(e.t, ev[j - 1].t, path(&ev[i..j]));
                }
                i = j;
                continue;
            }
            RawKind::Look(..) => {
                let mut moves: Vec<(u32, i32, i32)> = vec![];
                let (mut j, mut last) = (i, i);
                while j < ev.len() {
                    match ev[j].kind {
                        RawKind::Look(dx, dy) if ev[j].t - ev[last].t <= LOOK_GAP => {
                            moves.push((ev[j].t - e.t, dx, dy));
                            last = j;
                        }
                        // Die Wiederholung einer gehaltenen Taste zerteilt die Bewegung nicht.
                        RawKind::Key(k, true) if held_key.contains(&k.vk) => {}
                        _ => break,
                    }
                    j += 1;
                }
                out.push(e.t, ev[last].t, Action::Look { moves });
                i = last + 1;
                continue;
            }
            RawKind::Btn(b, true) => {
                let mut j = i + 1;
                while j < ev.len() && ev[j].kind == RawKind::Move {
                    j += 1;
                }
                if j < ev.len() && ev[j].kind == RawKind::Btn(b, false) {
                    mouse_gesture(&ev[i..=j], b, opt.moves, &mut out);
                    i = j + 1;
                    continue;
                }
                held_btn.push(b);
                out.push(e.t, e.t, click(b, Press::Down, &e));
            }
            RawKind::Btn(b, false) => {
                // Loslassen ohne aufgezeichnetes Drücken gehört nicht zur Aufnahme.
                if let Some(p) = held_btn.iter().position(|h| *h == b) {
                    held_btn.remove(p);
                    out.push(e.t, e.t, click(b, Press::Up, &e));
                }
            }
            RawKind::Wheel(delta, horizontal) => {
                let mut sum = delta;
                let mut last = i;
                let mut j = i + 1;
                while j < ev.len() {
                    match ev[j].kind {
                        RawKind::Move if !opt.moves => {}
                        RawKind::Wheel(d, h)
                            if h == horizontal && d.signum() == delta.signum() && ev[j].t - ev[last].t < 300 =>
                        {
                            sum += d;
                            last = j;
                        }
                        _ => break,
                    }
                    j += 1;
                }
                let n = (sum as f32 / 120.0).round() as i32;
                let notches = if n == 0 { sum.signum() } else { n };
                out.push(e.t, ev[last].t, Action::Scroll { notches, horizontal, at: (!e.hidden).then_some((e.x, e.y)) });
                i = last + 1;
                continue;
            }
            RawKind::Key(k, true) => {
                if held_key.contains(&k.vk) {
                    i += 1; // automatische Tastenwiederholung
                    continue;
                }
                // Im Spiel zählt jede Taste einzeln mit ihrer Haltezeit, nicht der Text oder die Kombination.
                if held_key.is_empty() && !e.hidden {
                    if opt.merge_text {
                        if let Some((end, text)) = typing(ev, i, caps, opt.to_char) {
                            let n = text.chars().count() as u64;
                            let dur = (ev[end - 1].t - e.t) as u64;
                            let per = (dur / n).clamp(5, 400);
                            out.push(e.t, ev[end - 1].t, Action::Text { text, per_char_ms: per });
                            i = end;
                            continue;
                        }
                    }
                    if is_modifier(k.vk) {
                        if let Some((end, a)) = chord(ev, i) {
                            out.push(e.t, ev[end - 1].t, a);
                            i = end;
                            continue;
                        }
                    }
                }
                if k.vk == 0x14 {
                    caps = !caps;
                }
                // Einfacher Tastendruck: bis zum Loslassen passiert nichts anderes.
                let mut j = i + 1;
                while j < ev.len() && (ev[j].kind == RawKind::Move || ev[j].kind == RawKind::Key(k, true)) {
                    j += 1;
                }
                if !is_modifier(k.vk) && j < ev.len() && ev[j].kind == RawKind::Key(k, false) {
                    let hold_ms = (ev[j].t - e.t) as u64;
                    out.push(e.t, ev[j].t, Action::Key { key: k, mods: Mods::default(), press: Press::Tap, hold_ms });
                    i = j + 1;
                    continue;
                }
                held_key.insert(k.vk);
                out.push(e.t, e.t, Action::Key { key: k, mods: Mods::default(), press: Press::Down, hold_ms: 0 });
            }
            RawKind::Key(k, false) => {
                if held_key.remove(&k.vk) {
                    out.push(e.t, e.t, Action::Key { key: k, mods: Mods::default(), press: Press::Up, hold_ms: 0 });
                }
            }
        }
        i += 1;
    }

    let mut prev = out.steps.first().map_or(0, |s| s.0);
    out.steps
        .into_iter()
        .map(|(t0, t1, a)| {
            let d = t0.saturating_sub(prev) as u64;
            prev = t1.max(prev);
            Step::new(a, d)
        })
        .collect()
}

/// Verschiebt alle Positionen und Bereiche. Von Bildschirm- auf Fensterkoordinaten geht es mit
/// der negativen Lage der Innenfläche, z. B. `rebase(steps, -area.x, -area.y)`.
pub fn rebase(steps: &mut [Step], dx: i32, dy: i32) {
    let point = |x: &mut i32, y: &mut i32| {
        *x = x.saturating_add(dx);
        *y = y.saturating_add(dy);
    };
    each_place(steps, &point, &|a| point(&mut a.x, &mut a.y));
}

/// Streckt alle Positionen und Bereiche, wenn das Fenster eine andere Größe hat.
pub fn rescale(steps: &mut [Step], kx: f32, ky: f32) {
    if (kx, ky) == (1.0, 1.0) {
        return;
    }
    let by = |v: i32, k: f32| (v as f64 * k as f64).round() as i32;
    let point = |x: &mut i32, y: &mut i32| (*x, *y) = (by(*x, kx), by(*y, ky));
    each_place(steps, &point, &|a| {
        let (x2, y2) = (by(a.x.saturating_add(a.w), kx), by(a.y.saturating_add(a.h), ky));
        point(&mut a.x, &mut a.y);
        (a.w, a.h) = ((x2 - a.x).max(1), (y2 - a.y).max(1));
    });
}

fn each_place(steps: &mut [Step], shift: &dyn Fn(&mut i32, &mut i32), area: &dyn Fn(&mut Area)) {
    for s in steps {
        match &mut s.action {
            Action::Click { x, y, .. } => shift(x, y),
            Action::Drag { x1, y1, x2, y2, .. } => {
                shift(x1, y1);
                shift(x2, y2);
            }
            Action::Path { points } => points.iter_mut().for_each(|p| shift(&mut p.1, &mut p.2)),
            Action::Scroll { at: Some(p), .. } => shift(&mut p.0, &mut p.1),
            Action::Image(ImageStep { area: Some(a), .. }) | Action::Find(FindStep { area: Some(a), .. }) => area(a),
            Action::Color(c) => shift(&mut c.x, &mut c.y),
            Action::Branch(b) => {
                for c in &mut b.cases {
                    match &mut c.sight {
                        Sight::Image { area: Some(a), .. } | Sight::Text { area: Some(a), .. } | Sight::Number { area: a, .. } => area(a),
                        Sight::Color { x, y, .. } => shift(x, y),
                        Sight::Image { area: None, .. } | Sight::Text { area: None, .. } => {}
                    }
                }
            }
            Action::Scroll { at: None, .. }
            | Action::Image(ImageStep { area: None, .. })
            | Action::Find(FindStep { area: None, .. })
            | Action::Loop { .. }
            | Action::LoopEnd
            | Action::Count(_)
            | Action::Key { .. }
            | Action::Text { .. }
            | Action::Wait { .. }
            | Action::Notify { .. }
            | Action::Look { .. } => {}
        }
    }
}

fn path(ev: &[Raw]) -> Action {
    let t0 = ev[0].t;
    Action::Path { points: ev.iter().map(|e| (e.t - t0, e.x, e.y)).collect() }
}

fn mouse_gesture(ev: &[Raw], b: Button, keep_path: bool, out: &mut Out) {
    let (a, z) = (ev[0], ev[ev.len() - 1]);
    let far = !a.hidden && ev.iter().any(|e| (e.x - a.x).abs() > CLICK_SLOP || (e.y - a.y).abs() > CLICK_SLOP);
    let ms = z.t - a.t;
    if !far {
        if ms > LONG_PRESS {
            out.push(a.t, a.t, click(b, Press::Down, &a));
            out.push(z.t, z.t, click(b, Press::Up, &a));
        } else {
            out.push(a.t, z.t, click(b, Press::Tap, &a));
        }
        return;
    }
    // Gerader Zug bleibt ein Schritt, freie Formen behalten ihren Weg.
    let (dx, dy) = ((z.x - a.x) as f32, (z.y - a.y) as f32);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let bend = ev
        .iter()
        .map(|e| ((e.x - a.x) as f32 * dy - (e.y - a.y) as f32 * dx).abs() / len)
        .fold(0.0, f32::max);
    if !keep_path && bend < (len * 0.12).max(12.0) {
        out.push(a.t, z.t, Action::Drag { button: b, x1: a.x, y1: a.y, x2: z.x, y2: z.y, ms: ms as u64 });
        return;
    }
    out.push(a.t, a.t, click(b, Press::Down, &a));
    out.push(a.t, z.t, path(ev));
    out.push(z.t, z.t, click(b, Press::Up, &z));
}

/// Erkennt flüssiges Tippen ab Index i. Liefert (Ende, Text).
fn typing(
    ev: &[Raw],
    i: usize,
    caps: bool,
    to_char: &dyn Fn(Key, bool, bool, bool) -> Option<char>,
) -> Option<(usize, String)> {
    let (mut shift, mut altgr) = (0u8, false);
    let mut down: Vec<(u16, u32)> = vec![];
    let mut text = String::new();
    let mut good: Option<(usize, usize)> = None;
    let mut last_t = ev[i].t;
    for (j, e) in ev.iter().enumerate().skip(i) {
        let (k, is_down) = match e.kind {
            RawKind::Move => continue,
            RawKind::Key(k, d) => (k, d),
            _ => break,
        };
        if e.t - last_t > TEXT_GAP {
            break;
        }
        match (k.vk, is_down) {
            (0xA0 | 0xA1 | 0x10, d) => {
                let bit = if k.vk == 0xA1 { 2 } else { 1 };
                shift = if d { shift | bit } else { shift & !bit };
            }
            (0xA5, d) => altgr = d,
            (_, true) => {
                if down.iter().any(|x| x.0 == k.vk) {
                    break; // gehaltene Taste ist kein Tippen
                }
                let Some(c) = to_char(k, shift != 0, altgr, caps) else { break };
                text.push(c);
                down.push((k.vk, e.t));
                last_t = e.t;
            }
            (_, false) => {
                let Some(p) = down.iter().position(|x| x.0 == k.vk) else { break };
                if e.t - down[p].1 > 500 {
                    break;
                }
                down.remove(p);
            }
        }
        if down.is_empty() && shift == 0 && !altgr {
            good = Some((j + 1, text.len()));
        }
    }
    let (end, len) = good?;
    text.truncate(len);
    (text.chars().count() >= 2).then_some((end, text))
}

/// Erkennt Tastenkombinationen wie Strg + C ab Index i.
fn chord(ev: &[Raw], i: usize) -> Option<(usize, Action)> {
    let mut held: Vec<Key> = vec![];
    let mut mods: Vec<Key> = vec![];
    let mut main: Option<(Key, u32, Option<u32>)> = None;
    let t0 = ev[i].t;
    for (j, e) in ev.iter().enumerate().skip(i) {
        let (k, d) = match e.kind {
            RawKind::Move => continue,
            RawKind::Key(k, d) => (k, d),
            _ => return None,
        };
        if is_modifier(k.vk) {
            if d {
                if held.iter().any(|h| h.vk == k.vk) {
                    continue;
                }
                if main.is_some() {
                    return None;
                }
                held.push(k);
                mods.push(k);
            } else {
                held.retain(|h| h.vk != k.vk);
            }
        } else if d {
            match main {
                None if !held.is_empty() => main = Some((k, e.t, None)),
                Some((m, _, None)) if m == k => {}
                _ => return None,
            }
        } else {
            match &mut main {
                Some((m, _, up @ None)) if *m == k => *up = Some(e.t),
                _ => return None,
            }
        }
        let main_done = main.map_or(true, |m| m.2.is_some());
        if held.is_empty() && main_done {
            let (key, hold) = match main {
                Some((k, a, Some(b))) => (k, b - a),
                _ => (mods.pop()?, e.t - t0),
            };
            let mut m = Mods::default();
            for x in &mods {
                match x.vk {
                    0xA0 | 0xA1 | 0x10 => m.shift = true,
                    0xA2 | 0xA3 | 0x11 => m.ctrl = true,
                    0xA4 | 0x12 => m.alt = true,
                    0xA5 => {
                        m.ctrl = true;
                        m.alt = true;
                    }
                    _ => m.win = true,
                }
            }
            return Some((j + 1, Action::Key { key, mods: m, press: Press::Tap, hold_ms: hold as u64 }));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(vk: u16) -> Key {
        Key { vk, scan: 0, ext: false }
    }
    fn key(t: u32, vk: u16, d: bool) -> Raw {
        Raw { t, x: 0, y: 0, kind: RawKind::Key(k(vk), d), hidden: false }
    }
    fn btn(t: u32, x: i32, y: i32, d: bool) -> Raw {
        Raw { t, x, y, kind: RawKind::Btn(Button::Left, d), hidden: false }
    }
    fn mv(t: u32, x: i32, y: i32) -> Raw {
        Raw { t, x, y, kind: RawKind::Move, hidden: false }
    }
    fn look(t: u32, dx: i32, dy: i32) -> Raw {
        Raw { t, x: 960, y: 540, kind: RawKind::Look(dx, dy), hidden: true }
    }
    fn hidden(r: Raw) -> Raw {
        Raw { hidden: true, ..r }
    }
    fn shape(s: &[Step]) -> Vec<(u64, String)> {
        let name = |a: &Action| match a {
            Action::Key { key, press, hold_ms, .. } => format!("{} {press:?} {hold_ms}", key.vk as u8 as char),
            Action::Look { moves } => format!("Look {moves:?}"),
            Action::Click { press, double, at_cursor, .. } => format!("Click {press:?} {double} {at_cursor}"),
            a => format!("{a:?}"),
        };
        s.iter().map(|s| (s.delay_ms, name(&s.action))).collect()
    }
    fn chars(k: Key, shift: bool, _: bool, _: bool) -> Option<char> {
        let c = char::from_u32(k.vk as u32)?;
        if c == ' ' {
            return Some(c);
        }
        c.is_ascii_alphabetic().then(|| if shift { c } else { c.to_ascii_lowercase() })
    }
    fn run(ev: &[Raw], moves: bool) -> Vec<Step> {
        condense(ev, &Options { moves, merge_text: true, caps: false, to_char: &chars })
    }

    #[test]
    fn click_and_double_click() {
        let s = run(&[btn(100, 5, 5, true), btn(150, 6, 5, false), btn(900, 5, 5, true), btn(950, 5, 5, false), btn(1050, 5, 5, true), btn(1100, 5, 5, false)], false);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].delay_ms, 0);
        assert_eq!(s[1].delay_ms, 750);
        assert!(matches!(s[0].action, Action::Click { double: false, .. }));
        assert!(matches!(s[1].action, Action::Click { double: true, x: 5, y: 5, .. }));
    }

    #[test]
    fn long_press_keeps_hold_time() {
        let s = run(&[btn(0, 5, 5, true), btn(1200, 5, 5, false)], false);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].delay_ms, 1200);
    }

    #[test]
    fn straight_drag_vs_free_path() {
        let s = run(&[btn(0, 0, 0, true), mv(50, 100, 2), btn(100, 200, 0, false)], false);
        assert_eq!(s[0].action, Action::Drag { button: Button::Left, x1: 0, y1: 0, x2: 200, y2: 0, ms: 100 });
        let s = run(&[btn(0, 0, 0, true), mv(50, 100, 150), btn(100, 200, 0, false)], false);
        assert_eq!(s.len(), 3);
        assert!(matches!(&s[1].action, Action::Path { points } if points.len() == 3));
    }

    #[test]
    fn overlapping_typing_becomes_text() {
        // "Hi du" mit überlappenden Tasten
        let ev = [
            key(0, 0xA0, true), key(20, b'H' as u16, true), key(60, 0xA0, false), key(70, b'I' as u16, true),
            key(90, b'H' as u16, false), key(120, b'I' as u16, false), key(150, b' ' as u16, true), key(200, b'D' as u16, true),
            key(210, b' ' as u16, false), key(260, b'U' as u16, true), key(270, b'D' as u16, false), key(300, b'U' as u16, false),
        ];
        let s = run(&ev, false);
        assert_eq!(s.len(), 1);
        assert!(matches!(&s[0].action, Action::Text { text, .. } if text == "Hi du"));
    }

    #[test]
    fn ctrl_c_is_one_step_even_if_ctrl_released_first() {
        let c = b'C' as u16;
        let s = run(&[key(0, 0xA2, true), key(50, c, true), key(80, 0xA2, false), key(100, c, false)], false);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].action, Action::Key { key: k(c), mods: Mods { ctrl: true, ..Default::default() }, press: Press::Tap, hold_ms: 50 });
    }

    #[test]
    fn alt_tab_tab_keeps_alt_held() {
        let ev = [key(0, 0xA4, true), key(10, 9, true), key(20, 9, false), key(30, 9, true), key(40, 9, false), key(50, 0xA4, false)];
        let s = run(&ev, false);
        assert_eq!(s.len(), 4);
        assert!(matches!(s[0].action, Action::Key { press: Press::Down, .. }));
        assert!(matches!(s[3].action, Action::Key { press: Press::Up, .. }));
    }

    #[test]
    fn held_game_key_with_click() {
        let w = b'W' as u16;
        let ev = [key(0, w, true), key(500, w, true), key(530, w, true), btn(600, 1, 1, true), btn(650, 1, 1, false), key(1000, w, false)];
        let s = run(&ev, false);
        assert_eq!(s.len(), 3);
        assert_eq!(s[2].delay_ms, 350);
    }

    #[test]
    fn stray_release_is_dropped_and_scroll_merged() {
        let ev = [
            key(0, 0x78, false),
            Raw { t: 10, x: 3, y: 4, kind: RawKind::Wheel(-120, false), hidden: false },
            Raw { t: 50, x: 3, y: 4, kind: RawKind::Wheel(-240, false), hidden: false },
        ];
        let s = run(&ev, false);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].action, Action::Scroll { notches: -3, horizontal: false, at: Some((3, 4)) });
    }

    #[test]
    fn held_key_with_camera_is_three_steps() {
        let w = b'W' as u16;
        // Ab 250 ms wiederholt Windows die gehaltene Taste, das darf die Drehung nicht zerteilen.
        let ev = [
            hidden(key(0, w, true)), look(100, 5, 0), look(108, 6, -1), hidden(key(250, w, true)), look(260, 7, 0),
            hidden(key(283, w, true)), look(290, -2, 3), hidden(key(300, w, true)), hidden(key(900, w, false)),
        ];
        for moves in [false, true] {
            assert_eq!(shape(&run(&ev, moves)), [
                (0, "W Down 0".to_string()),
                (100, "Look [(0, 5, 0), (8, 6, -1), (160, 7, 0), (190, -2, 3)]".into()),
                (610, "W Up 0".into()),
            ]);
        }
    }

    #[test]
    fn game_input_keeps_keys_clicks_and_timing() {
        let (a, d) = (b'A' as u16, b'D' as u16);
        // Schnelle Tasten wären sonst Text, zwei Schüsse sonst ein Doppelklick.
        let ev = [
            hidden(key(0, a, true)), hidden(key(90, a, false)), hidden(key(150, d, true)), hidden(key(240, d, false)),
            hidden(btn(300, 960, 540, true)), look(310, 1, 1), hidden(btn(340, 960, 540, false)),
            hidden(btn(500, 960, 540, true)), hidden(btn(550, 990, 560, false)),
            hidden(btn(700, 960, 540, true)), hidden(btn(760, 960, 540, false)), look(2000, 9, 9),
        ];
        assert_eq!(shape(&run(&ev, false)), [
            (0, "A Tap 90".to_string()), (60, "D Tap 90".into()),
            (60, "Click Down false true".into()), (10, "Look [(0, 1, 1)]".into()), (30, "Click Up false true".into()),
            (160, "Click Tap false true".into()), (150, "Click Tap false true".into()), (1240, "Look [(0, 9, 9)]".into()),
        ]);
        let wheel = Raw { t: 0, x: 3, y: 4, kind: RawKind::Wheel(120, false), hidden: true };
        assert_eq!(run(&[wheel], false)[0].action, Action::Scroll { notches: 1, horizontal: false, at: None });
    }

    #[test]
    fn pause_splits_camera_movement() {
        let s = run(&[look(0, 1, 0), look(8, 1, 0), look(1008, 2, 0)], false);
        assert_eq!(shape(&s), [(0, "Look [(0, 1, 0), (8, 1, 0)]".to_string()), (1000, "Look [(0, 2, 0)]".into())]);
    }

    #[test]
    fn rebase_moves_positions_but_not_camera() {
        let area = Area { x: 110, y: 220, w: 5, h: 5 };
        let color = Sight::Color { x: 110, y: 220, rgb: [0; 3], tolerance: 1 };
        let image = Sight::Image { file: "a.png".into(), accuracy: 0.9, area: Some(area) };
        let case = |sight| Case { sight, found: Found::Click, run: None };
        let mut s: Vec<Step> = [
            click(Button::Left, Press::Tap, &btn(0, 110, 220, true)),
            Action::Path { points: vec![(0, 110, 220), (9, 0, 0)] },
            Action::Scroll { notches: 1, horizontal: false, at: Some((110, 220)) },
            Action::Look { moves: vec![(0, 7, 8)] },
            Action::Branch(BranchStep { cases: vec![case(color), case(image)], timeout_ms: None, missing: Missing::Continue }),
        ]
        .into_iter()
        .map(|a| Step::new(a, 0))
        .collect();
        rebase(&mut s, -100, -200);
        assert!(matches!(s[0].action, Action::Click { x: 10, y: 20, .. }));
        assert_eq!(s[1].action, Action::Path { points: vec![(0, 10, 20), (9, -100, -200)] });
        assert!(matches!(s[2].action, Action::Scroll { at: Some((10, 20)), .. }));
        assert_eq!(s[3].action, Action::Look { moves: vec![(0, 7, 8)] });
        let Action::Branch(b) = &s[4].action else { panic!() };
        assert!(matches!(b.cases[0].sight, Sight::Color { x: 10, y: 20, .. }));
        assert!(matches!(b.cases[1].sight, Sight::Image { area: Some(Area { x: 10, y: 20, w: 5, h: 5 }), .. }));
    }
}