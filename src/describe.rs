//! Schritte und Zeiten in Worte fassen.

use crate::input::{combo_name, key_name};
use crate::lang::{self, tr};
use crate::model::*;

pub fn button(b: Button) -> &'static str {
    match b {
        Button::Left => tr("Linksklick"),
        Button::Right => tr("Rechtsklick"),
        Button::Middle => tr("Mittelklick"),
        Button::X1 => tr("Zurück-Taste"),
        Button::X2 => tr("Vorwärts-Taste"),
    }
}

fn button_noun(b: Button) -> &'static str {
    match b {
        Button::Left => tr("Linke Maustaste"),
        Button::Right => tr("Rechte Maustaste"),
        Button::Middle => tr("Mittlere Maustaste"),
        Button::X1 => tr("Zurück-Taste"),
        Button::X2 => tr("Vorwärts-Taste"),
    }
}

pub fn title(a: &Action) -> String {
    match a {
        Action::Click { button: b, press, double, .. } => match press {
            Press::Tap if *double && *b == Button::Left => tr("Doppelklick").into(),
            Press::Tap if *double => tf!("{} (doppelt)", button(*b)),
            Press::Tap => button(*b).into(),
            Press::Down => tf!("{} halten", button_noun(*b)),
            Press::Up => tf!("{} loslassen", button_noun(*b)),
        },
        Action::Drag { .. } => tr("Ziehen").into(),
        Action::Path { .. } => tr("Mausweg").into(),
        Action::Scroll { notches, horizontal, .. } => match (horizontal, *notches > 0) {
            (false, true) => tr("Hoch scrollen").into(),
            (false, false) => tr("Runter scrollen").into(),
            (true, true) => tr("Nach rechts scrollen").into(),
            (true, false) => tr("Nach links scrollen").into(),
        },
        Action::Key { key, mods, press, .. } => match press {
            Press::Tap => combo_name(*key, *mods),
            Press::Down => tf!("{} halten", key_name(*key)),
            Press::Up => tf!("{} loslassen", key_name(*key)),
        },
        Action::Text { .. } => tr("Text tippen").into(),
        Action::Wait { .. } => tr("Warten").into(),
        Action::Image(s) => match (s.wait_for, s.found, s.all) {
            (WaitFor::Vanish, ..) => tr("Warten, bis Bild weg ist"),
            (_, Found::Nothing, _) => tr("Auf Bild warten"),
            (_, Found::Click, false) => tr("Bild anklicken"),
            (_, Found::Click, true) => tr("Alle Bilder anklicken"),
            (_, Found::DoubleClick, false) => tr("Bild doppelklicken"),
            (_, Found::DoubleClick, true) => tr("Alle Bilder doppelklicken"),
            (_, Found::RightClick, false) => tr("Bild rechtsklicken"),
            (_, Found::RightClick, true) => tr("Alle Bilder rechtsklicken"),
            (_, Found::Move, false) => tr("Maus auf Bild bewegen"),
            (_, Found::Move, true) => tr("Maus über alle Bilder bewegen"),
        }
        .into(),
        Action::Look { .. } => tr("Kamera drehen").into(),
        Action::Color(s) => match s.wait_for {
            WaitFor::Appear => tr("Auf Farbe warten").into(),
            WaitFor::Vanish => tr("Warten, bis Farbe weg ist").into(),
        },
        Action::Branch(_) => tr("Wenn-dann").into(),
        Action::Notify { .. } => tr("Nachricht aufs Handy").into(),
        Action::Find(s) => match (s.wait_for, s.found, s.all) {
            (WaitFor::Vanish, ..) => tr("Warten, bis Text weg ist"),
            (_, Found::Nothing, _) => tr("Auf Text warten"),
            (_, Found::Click, false) => tr("Text anklicken"),
            (_, Found::Click, true) => tr("Text überall anklicken"),
            (_, Found::DoubleClick, false) => tr("Text doppelklicken"),
            (_, Found::DoubleClick, true) => tr("Text überall doppelklicken"),
            (_, Found::RightClick, false) => tr("Text rechtsklicken"),
            (_, Found::RightClick, true) => tr("Text überall rechtsklicken"),
            (_, Found::Move, false) => tr("Maus auf Text bewegen"),
            (_, Found::Move, true) => tr("Maus über alle Stellen bewegen"),
        }
        .into(),
        Action::Loop { .. } => tr("Schleife").into(),
        Action::LoopEnd => tr("Ende der Schleife").into(),
        Action::Count(_) => tr("Zähler").into(),
    }
}

fn wait(timeout_ms: Option<u64>) -> String {
    match timeout_ms {
        None => tr("wartet unbegrenzt").into(),
        Some(0) => tr("schaut einmal nach").into(),
        Some(ms) => tf!("wartet höchstens {}", secs(ms)),
    }
}

/// Gesamte Drehung, z. B. "840 nach rechts, 60 nach unten in 1,2 s"
fn look(moves: &[(u32, i32, i32)]) -> String {
    let (x, y) = moves.iter().fold((0i64, 0i64), |s, m| (s.0 + m.1 as i64, s.1 + m.2 as i64));
    let mut parts = vec![];
    if x != 0 {
        parts.push(tf!("{} nach {}", x.abs(), if x > 0 { tr("rechts") } else { tr("links") }));
    }
    if y != 0 {
        parts.push(tf!("{} nach {}", y.abs(), if y > 0 { tr("unten") } else { tr("oben") }));
    }
    let time = secs(moves.last().map_or(0, |m| m.0 as u64));
    if parts.is_empty() { time } else { tf!("{} in {}", parts.join(", "), time) }
}

pub fn detail(a: &Action) -> String {
    match a {
        Action::Click { at_cursor: true, .. } => tr("an der Mausposition").into(),
        Action::Click { x, y, .. } => tf!("bei {}, {}", x, y),
        Action::Drag { x1, y1, x2, y2, .. } => tf!("von {}, {} nach {}, {}", x1, y1, x2, y2),
        Action::Path { points } => tf!("{} Punkte in {}", points.len(), secs(points.last().map_or(0, |p| p.0 as u64))),
        Action::Scroll { notches, .. } => match notches.unsigned_abs() {
            1 => tr("1 Raste").into(),
            n => tf!("{} Rasten", n),
        },
        Action::Key { press: Press::Tap, hold_ms, .. } if *hold_ms > 400 => tf!("{} gehalten", secs(*hold_ms)),
        Action::Key { .. } => tr("Taste").into(),
        Action::Text { text, .. } if text.is_empty() => tr("Noch kein Text").into(),
        Action::Text { text, .. } => text.clone(),
        Action::Wait { ms, random_ms: 0 } => secs(*ms),
        Action::Wait { ms, random_ms } => tf!("{} bis {}", secs(*ms), secs(ms.saturating_add(*random_ms))),
        Action::Image(s) => wait(s.timeout_ms),
        Action::Look { moves } => look(moves),
        Action::Color(s) => {
            let [r, g, b] = s.rgb;
            format!("#{r:02X}{g:02X}{b:02X} {}, {}", tf!("bei {}, {}", s.x, s.y), wait(s.timeout_ms))
        }
        Action::Branch(s) => match s.cases.len() {
            0 => tr("Noch kein Fall").into(),
            1 => tr("1 Fall").into(),
            n => tf!("{} Fälle", n),
        },
        Action::Notify { text, .. } if text.is_empty() => tr("Noch kein Text").into(),
        Action::Notify { text, .. } => text.clone(),
        Action::Find(s) if s.text.trim().is_empty() => tr("Noch kein Text").into(),
        Action::Find(s) => format!("{}, {}", tf!("„{}“", s.text.trim()), wait(s.timeout_ms)),
        Action::Loop { times: Some(n) } => lang::plural(*n as usize, "Durchgang|Durchgänge"),
        Action::Loop { times: None } => tr("endlos").into(),
        Action::LoopEnd => String::new(),
        Action::Count(c) => {
            let every = if c.every <= 1 { tr("jedes Mal").into() } else { tf!("alle {} Mal", c.every) };
            // Der vorgeschlagene Name steht schon im Titel.
            let own = Some(c.name.trim()).filter(|n| !n.is_empty() && *n != tr("Zähler"));
            own.map_or(every.clone(), |n| format!("{n}, {every}"))
        }
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.2}");
    lang::number(s.trim_end_matches('0').trim_end_matches('.'))
}

/// 850 -> "0,85 s", 90000 -> "1:30 min"
pub fn secs(ms: u64) -> String {
    if ms >= 60_000 {
        tf!("{} min", clock(ms / 1000))
    } else {
        tf!("{} s", trim(ms as f64 / 1000.0))
    }
}

/// Laufzeit als m:ss oder h:mm:ss
pub fn clock(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn speed(v: f32) -> String {
    format!("{}×", trim(v as f64))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        assert_eq!(secs(850), "0,85 s");
        assert_eq!(secs(2000), "2 s");
        assert_eq!(secs(90_000), "1:30 min");
        assert_eq!(clock(3725), "1:02:05");
        assert_eq!(speed(0.5), "0,5×");
    }

    #[test]
    fn image_color_look_and_branch() {
        let mut s = ImageStep {
            file: String::new(), accuracy: 0.9, area: None, wait_for: WaitFor::Appear, found: Found::Click,
            offset: (0, 0), all: false, any_size: false, timeout_ms: None, missing: Missing::Continue,
        };
        assert_eq!(title(&Action::Image(s.clone())), "Bild anklicken");
        assert_eq!(detail(&Action::Image(s.clone())), "wartet unbegrenzt");
        s.all = true;
        s.timeout_ms = Some(0);
        assert_eq!(title(&Action::Image(s.clone())), "Alle Bilder anklicken");
        assert_eq!(detail(&Action::Image(s.clone())), "schaut einmal nach");
        s.timeout_ms = Some(5000);
        assert_eq!(detail(&Action::Image(s)), "wartet höchstens 5 s");

        let a = Action::Look { moves: vec![(0, 100, 5), (500, -140, 5)] };
        assert_eq!((title(&a).as_str(), detail(&a).as_str()), ("Kamera drehen", "40 nach links, 10 nach unten in 0,5 s"));
        let a = Action::Color(ColorStep {
            x: 5, y: -6, rgb: [255, 128, 0], tolerance: 10, wait_for: WaitFor::Vanish, timeout_ms: None, missing: Missing::Stop,
        });
        assert_eq!(title(&a), "Warten, bis Farbe weg ist");
        assert_eq!(detail(&a), "#FF8000 bei 5, -6, wartet unbegrenzt");
        let case = Case { sight: Sight::Color { x: 0, y: 0, rgb: [0; 3], tolerance: 0 }, found: Found::Nothing, run: None };
        let a = Action::Branch(BranchStep { cases: vec![case.clone(), case], timeout_ms: None, missing: Missing::Continue });
        assert_eq!((title(&a).as_str(), detail(&a).as_str()), ("Wenn-dann", "2 Fälle"));
    }

    #[test]
    fn text_loop_and_counter() {
        let mut s = FindStep {
            text: " Start ".into(), area: None, wait_for: WaitFor::Appear, found: Found::Click, all: false,
            timeout_ms: Some(0), missing: Missing::Stop,
        };
        let says = |a: Action| (title(&a), detail(&a));
        let is = |a: Action, t: &str, d: &str| assert_eq!(says(a), (t.to_string(), d.to_string()));
        is(Action::Find(s.clone()), "Text anklicken", "„Start“, schaut einmal nach");
        (s.text, s.wait_for) = ("  ".into(), WaitFor::Vanish);
        is(Action::Find(s), "Warten, bis Text weg ist", "Noch kein Text");
        is(Action::Loop { times: Some(1) }, "Schleife", "1 Durchgang");
        is(Action::Loop { times: Some(5) }, "Schleife", "5 Durchgänge");
        is(Action::Loop { times: None }, "Schleife", "endlos");
        is(Action::LoopEnd, "Ende der Schleife", "");
        let c = |name: &str, every| Action::Count(CountStep { name: name.into(), every, run: None, then: Missing::Continue });
        is(c("Runden", 10), "Zähler", "Runden, alle 10 Mal");
        is(c("", 1), "Zähler", "jedes Mal");
    }
}
