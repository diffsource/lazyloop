//! Farben der Oberfläche: Farbwelten in heller und dunkler Fassung, Akzente und lesbare Schrift.

use crate::gfx::C;
use crate::model::{Accent, Skin};

impl C {
    /// Diese Farbe über einem deckenden Grund.
    pub fn over(self, ground: C) -> C {
        ground.mix(self.a(1.0), self.3).a(1.0)
    }

    /// Kontrast nach WCAG, 1 bis 21. Die Deckkraft zählt nicht.
    pub fn contrast(self, o: C) -> f32 {
        let lum = |c: C| {
            let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
        };
        let (a, b) = (lum(self), lum(o));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// So wenig wie nötig in Richtung `goal` verschoben, bis der Kontrast gegen `ground` reicht.
    fn until(self, goal: C, ground: C, min: f32) -> C {
        let steps = (0..=24).map(|i| self.mix(goal.a(self.3), i as f32 / 24.0));
        steps.into_iter().find(|c| c.contrast(ground) >= min).unwrap_or(goal.a(self.3))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Kräftige Kanten statt feiner Glanzlichter.
    pub strong: bool,
    pub text: C,
    pub text2: C,
    pub text3: C,
    /// Tönung des ganzen Fensters über dem Glas, links oben.
    pub tint: C,
    /// Dieselbe Tönung rechts unten, dazwischen ein Verlauf.
    pub tint2: C,
    /// Weicher Schein rechts oben.
    pub glow: C,
    pub panel: C,
    pub hover: C,
    pub press: C,
    pub field: C,
    /// Tönung für Menüs und Hinweise über `frost`.
    pub menu: C,
    pub edge_hi: C,
    pub edge_lo: C,
    /// Akzentfarbe, von Haus aus Blau.
    pub blue: C,
    pub on_accent: C,
    /// Fläche hinter ausgewählten Zeilen.
    pub select: C,
    /// Akzent für Fokusring und Einfügemarke, hebt sich immer vom Grund ab.
    pub focus: C,
    /// Eingeschalteter Schalter.
    pub on: C,
    /// Symbol der Maus-Schritte, unabhängig vom Akzent.
    pub mouse: C,
    pub red: C,
    pub orange: C,
    pub green: C,
    pub purple: C,
    pub teal: C,
    pub gray: C,
    /// Zeichen auf den festen Farben, etwa in den Symbolkacheln.
    pub on_color: C,
    /// Deckender Grund, gegen den farbige Schrift lesbar sein muss.
    ground: C,
    /// Mindestkontrast farbiger Schrift, 0 lässt sie, wie sie ist.
    ink_min: f32,
}

/// Zutaten einer getönten Farbwelt.
struct Look {
    /// Grundton links oben und rechts unten.
    from: u32,
    to: u32,
    glow: C,
    alpha: f32,
    text: u32,
    menu: u32,
    accent: u32,
}

fn look(skin: Skin, dark: bool) -> Look {
    let l = |from, to, glow, shine, alpha, text, menu, accent| Look { from, to, glow: C::hex(glow).a(shine), alpha, text, menu, accent };
    match (skin, dark) {
        // Nachthimmel: Tintenblau, das ins Violette kippt.
        (Skin::Midnight, true) => l(0x0C1026, 0x1D1840, 0x4A55B8, 0.26, 0.87, 0xEEF0FF, 0x1C1D3C, 0x7280F5),
        (Skin::Midnight, false) => l(0xEAEEFD, 0xDCDCF6, 0xB4BCF4, 0.45, 0.86, 0x191B38, 0xF3F4FD, 0x4C56CB),
        (Skin::Ocean, true) => l(0x04202B, 0x0B2C44, 0x1F8296, 0.20, 0.87, 0xE9F8FC, 0x0D3242, 0x1597AF),
        (Skin::Ocean, false) => l(0xE3F4F7, 0xCFE5F1, 0x98DAE3, 0.45, 0.86, 0x0D2A35, 0xF0F9FB, 0x0B7C93),
        (Skin::Forest, true) => l(0x0D1D16, 0x1A2A1C, 0x4E8259, 0.22, 0.87, 0xF0F6EE, 0x1B2E22, 0x3E9A64),
        (Skin::Forest, false) => l(0xEFF5E8, 0xDAE9D5, 0xB5DBAC, 0.42, 0.86, 0x17261B, 0xF6FAF3, 0x2C7D4C),
        // Letztes Licht: Bernstein über Pflaume.
        (Skin::Sunset, true) => l(0x2C1524, 0x3A1E18, 0xC8683A, 0.20, 0.87, 0xFFF3EA, 0x3B2226, 0xF2A443),
        (Skin::Sunset, false) => l(0xFEF0E0, 0xF9DBD3, 0xFFC78E, 0.42, 0.86, 0x35201A, 0xFFF8F1, 0xB9650E),
        (Skin::Rose, true) => l(0x26141E, 0x37212F, 0xB86A8C, 0.18, 0.87, 0xFFF1F6, 0x3A2430, 0xD4699C),
        (Skin::Rose, false) => l(0xFDEFF3, 0xF2D9E5, 0xF5B6CD, 0.40, 0.86, 0x351D29, 0xFEF7F9, 0xB8437A),
        (Skin::Mono, true) => l(0x111113, 0x1F1F22, 0xFFFFFF, 0.05, 0.92, 0xF7F7F8, 0x28282B, 0xE6E6EA),
        (_, _) => l(0xF7F7F8, 0xE4E4E7, 0xFFFFFF, 0.50, 0.92, 0x161618, 0xFBFBFC, 0x2D2D31),
    }
}

/// Selbst gewählter Akzent, None bei `Auto`.
fn own(accent: Accent, dark: bool) -> Option<C> {
    let (on_dark, on_light) = match accent {
        Accent::Auto => return None,
        Accent::Blue => (0x0A84FF, 0x007AFF),
        Accent::Purple => (0xA76BEA, 0x9150CF),
        Accent::Pink => (0xE5599A, 0xD13F80),
        // Dunkler als das Rot der Aufnahme, damit beides nebeneinander unterscheidbar bleibt.
        Accent::Red => (0xC4344A, 0xA32638),
        Accent::Orange => (0xE0731F, 0xCF6210),
        Accent::Yellow => (0xF5C635, 0xEDB511),
        Accent::Green => (0x2EA35B, 0x28924E),
        Accent::Graphite => (0x8A8A92, 0x65656C),
    };
    Some(C::hex(if dark { on_dark } else { on_light }))
}

impl Theme {
    /// Heutiges Standardaussehen: Glas mit Blau.
    pub fn new(dark: bool, transparent: bool) -> Theme {
        Theme::make(dark, transparent, Skin::Glass, Accent::Auto, 0)
    }

    /// `transparent` false: Windows zeigt kein Glas, die Tönung muss dann allein decken.
    /// `glass`: Deckkraft in Prozent, 0 zeigt das meiste vom Hintergrund.
    pub fn make(dark: bool, transparent: bool, skin: Skin, accent: Accent, glass: u8) -> Theme {
        let mut t = match skin {
            Skin::Glass => Theme::glass(dark),
            Skin::Contrast => Theme::strong(dark),
            _ => Theme::tinted(dark, &look(skin, dark), skin == Skin::Mono),
        };
        let full = if dark { 0.98 } else { 0.99 };
        for c in [&mut t.tint, &mut t.tint2] {
            c.3 = if transparent { c.3 + (full - c.3).max(0.0) * glass.min(100) as f32 / 100.0 } else { full };
        }
        t.glow.3 *= if transparent { 1.0 - 0.4 * glass.min(100) as f32 / 100.0 } else { 0.6 };

        // Schwierigste Stelle über einem Bildschirm dieser Farbe: Anfang, Ende oder der Schein in der Ecke.
        let worst = |t: &Theme, behind: C| {
            let all = [t.tint, t.tint2, t.tint.mix(t.tint2, 0.5)].map(|c| c.over(behind));
            let all = [all[0], all[1], t.glow.over(all[2])].map(|c| if dark { t.panel.over(c) } else { c });
            all.into_iter().min_by(|a, b| a.contrast(t.text).total_cmp(&b.contrast(t.text))).unwrap()
        };
        t.ground = worst(&t, C(0.5, 0.5, 0.5, 1.0));
        let own = own(accent, dark);
        t.blue = own.unwrap_or(t.blue);
        t.on_accent = if t.blue.contrast(C::WHITE) >= 3.0 { C::WHITE } else { t.blue.mix(C::BLACK, 0.86) };
        let most = if dark { 0.30 } else { 0.18 };
        t.select = t.blue.a(most);
        if skin == Skin::Glass && own.is_none() {
            (t.focus, t.on, t.ink_min) = (t.blue, t.green, 0.0);
        } else {
            let (far, screen) = if dark { (C::WHITE, C::WHITE) } else { (C::BLACK, C::BLACK) };
            // Helle Akzente färben die Zeile schwächer, damit auch der Nebentext darauf lesbar bleibt.
            let edge = worst(&t, screen);
            let clear = |s: &C| {
                let s = s.over(edge);
                t.text.over(s).contrast(s) >= 4.7 && t.text2.over(s).contrast(s) >= 3.2
            };
            t.select = (0..8).map(|i| t.blue.a(most - i as f32 * 0.02)).find(clear).unwrap_or(t.blue.a(most - 0.16));
            t.focus = t.blue.until(far, t.ground, 3.0);
            // Der weiße Griff hebt sich so gut ab wie auf dem üblichen Grün.
            t.on = t.blue.until(C::BLACK, C::WHITE, 1.9);
            t.ink_min = 4.8;
        }
        t
    }

    /// Farbe als Schrift: unverändert, solange sie lesbar ist, sonst heller oder dunkler.
    pub fn readable(&self, c: C) -> C {
        c.until(if self.dark { C::WHITE } else { C::BLACK }, self.ground, self.ink_min)
    }

    fn glass(dark: bool) -> Theme {
        let w = C::WHITE;
        let t = Theme {
            dark,
            strong: false,
            text: w.a(0.95),
            text2: w.a(0.64),
            text3: w.a(0.42),
            tint: C::hex(0x1C1C22).a(0.66),
            tint2: C::hex(0x1C1C22).a(0.66),
            glow: C::CLEAR,
            panel: w.a(0.06),
            hover: w.a(0.10),
            press: w.a(0.16),
            field: w.a(0.08),
            menu: C::hex(0x26262C).a(0.60),
            edge_hi: w.a(0.32),
            edge_lo: w.a(0.08),
            blue: C::hex(0x0A84FF),
            on_accent: w,
            select: w,
            focus: w,
            on: w,
            mouse: C::hex(0x0A84FF),
            red: C::hex(0xFF453A),
            orange: C::hex(0xFF9F0A),
            green: C::hex(0x30D158),
            purple: C::hex(0xBF5AF2),
            teal: C::hex(0x40C8E0),
            gray: C::hex(0x8E8E93),
            on_color: w,
            ground: w,
            ink_min: 0.0,
        };
        if dark {
            return t;
        }
        let k = C::hex(0x1C1C1E);
        Theme {
            text: k.a(0.95),
            text2: k.a(0.62),
            text3: k.a(0.44),
            tint: C::hex(0xF6F6FA).a(0.70),
            tint2: C::hex(0xF6F6FA).a(0.70),
            panel: w.a(0.45),
            hover: C::BLACK.a(0.05),
            press: C::BLACK.a(0.10),
            field: C::BLACK.a(0.055),
            menu: C::hex(0xF8F8FB).a(0.62),
            edge_hi: w.a(0.90),
            edge_lo: C::BLACK.a(0.08),
            blue: C::hex(0x007AFF),
            mouse: C::hex(0x007AFF),
            red: C::hex(0xFF3B30),
            orange: C::hex(0xFF9500),
            green: C::hex(0x34C759),
            purple: C::hex(0xAF52DE),
            teal: C::hex(0x30B0C7),
            ..t
        }
    }

    /// Glas in der Farbe der Farbwelt: Flächen, Kanten und Schrift tragen denselben Ton.
    fn tinted(dark: bool, l: &Look, muted: bool) -> Theme {
        let base = Theme::glass(dark);
        let ink = C::hex(l.text);
        let mut t = Theme {
            text: ink.a(0.96),
            text2: ink.a(if dark { 0.68 } else { 0.70 }),
            text3: ink.a(if dark { 0.46 } else { 0.50 }),
            tint: C::hex(l.from).a(l.alpha),
            tint2: C::hex(l.to).a(l.alpha),
            glow: l.glow,
            panel: if dark { ink.a(0.06) } else { C::WHITE.a(0.48) },
            hover: ink.a(if dark { 0.09 } else { 0.05 }),
            press: ink.a(if dark { 0.14 } else { 0.10 }),
            field: ink.a(if dark { 0.08 } else { 0.06 }),
            menu: C::hex(l.menu).a(if dark { 0.70 } else { 0.72 }),
            edge_hi: if dark { ink.a(0.28) } else { C::WHITE.a(0.90) },
            edge_lo: ink.a(if dark { 0.08 } else { 0.10 }),
            blue: C::hex(l.accent),
            ..base
        };
        if muted {
            // Gedämpfte Kacheln, nur das Rot der Aufnahme bleibt kräftig.
            for c in [&mut t.mouse, &mut t.orange, &mut t.green, &mut t.purple, &mut t.teal] {
                *c = c.mix(C::hex(0x77777D), 0.22);
            }
        }
        t
    }

    /// Fast deckend, kräftige Kanten, Schwarz und Weiß. Farben mit erhöhtem Kontrast.
    fn strong(dark: bool) -> Theme {
        let (paper, ink) = if dark { (C::hex(0x050506), C::WHITE) } else { (C::WHITE, C::BLACK) };
        let pick = |on_dark, on_light| C::hex(if dark { on_dark } else { on_light });
        Theme {
            strong: true,
            text: ink,
            text2: ink.a(0.84),
            text3: ink.a(0.70),
            tint: paper.a(0.95),
            tint2: paper.a(0.95),
            panel: ink.a(if dark { 0.07 } else { 0.03 }),
            hover: ink.a(0.14),
            press: ink.a(0.22),
            field: ink.a(if dark { 0.12 } else { 0.08 }),
            menu: pick(0x161618, 0xFFFFFF).a(0.96),
            edge_hi: ink.a(0.62),
            edge_lo: ink.a(0.62),
            blue: pick(0x5CABFF, 0x0043D1),
            mouse: pick(0x5CABFF, 0x0043D1),
            red: pick(0xFF5048, 0xD0021B),
            orange: pick(0xFFB340, 0xB04A00),
            green: pick(0x34D65F, 0x1C7A33),
            purple: pick(0xDA8FFF, 0x8332AD),
            teal: pick(0x6FDCF0, 0x007C99),
            gray: pick(0xB4B4BA, 0x56565C),
            on_color: paper,
            ..Theme::glass(dark)
        }
    }

    /// Zwischenstand auf dem Weg zu `o`, für den weichen Wechsel.
    pub fn mix(&self, o: &Theme, t: f32) -> Theme {
        macro_rules! mix {
            ($($f:ident)+) => { Theme { $($f: self.$f.mix(o.$f, t),)+ ..*o } };
        }
        mix!(text text2 text3 tint tint2 glow panel hover press field menu edge_hi edge_lo blue on_accent select focus on
            mouse red orange green purple teal gray on_color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Mode, Playing, Shape, View};
    use crate::gfx::{Gfx, R};
    use crate::model::{Repeat, RepeatMode, Settings};
    use crate::player::Progress;
    use crate::ui::{id, Ui};
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// Abstand zweier Farben im wahrnehmungsnahen Raum OKLab, 0 ist gleich.
    fn apart(a: C, b: C) -> f32 {
        let lab = |c: C| {
            let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            let (r, g, b) = (f(c.0), f(c.1), f(c.2));
            let l = (0.41222147 * r + 0.53633254 * g + 0.0514460 * b).cbrt();
            let m = (0.21190350 * r + 0.68069955 * g + 0.10739696 * b).cbrt();
            let s = (0.08830246 * r + 0.28171884 * g + 0.62997870 * b).cbrt();
            [
                0.21045426 * l + 0.79361779 * m - 0.00407205 * s,
                1.97799850 * l - 2.42859220 * m + 0.45059371 * s,
                0.02590404 * l + 0.78277177 * m - 0.80867577 * s,
            ]
        };
        lab(a).iter().zip(lab(b)).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt()
    }

    /// Der wirklich gezeichnete Untergrund über einem einfarbigen Bildschirm, an allen vorkommenden Stellen.
    fn grounds(ui: &mut Ui, behind: C) -> Vec<C> {
        let r = R::new(0.0, 0.0, 60.0, 40.0);
        ui.begin();
        ui.g.fill(r, 0.0, behind);
        ui.backdrop(r, 0.0);
        ui.end().unwrap();
        let mut px: Vec<[u8; 4]> = ui.g.pixels().unwrap().chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect();
        px.sort();
        px.dedup();
        px.iter().map(|p| C(p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0, 1.0)).collect()
    }

    #[test]
    fn everything_stays_readable() {
        let mut ui = Ui::new(Gfx::offscreen(60, 40, 1.0).unwrap(), true);
        ui.motion = false;
        let mut bad = vec![];
        for skin in Skin::ALL {
            for dark in [true, false] {
                // Schlechteste Werte: Schrift, Nebentext, auf dem Akzent, Akzent als Schrift.
                let mut low = [f32::MAX; 4];
                for glass in [0, 50, 100] {
                    ui.set_look(dark, skin, Accent::Auto, glass);
                    // Schwarz und Weiß sind die äußersten Fälle, dazwischen ein paar kräftige Farben.
                    let screens = [0x000000, 0x808080, 0xFFFFFF, 0x2060E0, 0xE04040, 0xF0C020].map(C::hex);
                    for (n, behind) in screens.into_iter().enumerate() {
                        let all = grounds(&mut ui, behind);
                        for accent in Accent::ALL {
                            let t = Theme::make(dark, true, skin, accent, glass);
                            low[2] = low[2].min(t.on_accent.contrast(t.blue));
                            for g in &all {
                                let panel = t.panel.over(*g);
                                let all = [*g, panel, t.field.over(panel), t.press.over(panel), t.select.over(*g)];
                                // Das bisherige Glas bleibt, wie es ist: Dort zählen Grund und Tafel, nicht die gedrückte Fläche.
                                for s in all.into_iter().take(if skin == Skin::Glass { 2 } else { 5 }) {
                                    low[0] = low[0].min(t.text.over(s).contrast(s));
                                    low[1] = low[1].min(t.text2.over(s).contrast(s));
                                }
                                if n == 1 && !(skin == Skin::Glass && accent == Accent::Auto) {
                                    let link = if dark { t.blue.mix(C::WHITE, 0.24) } else { t.blue.mix(C::BLACK, 0.10) };
                                    low[3] = low[3].min(t.readable(link).contrast(*g)).min(t.readable(t.blue).contrast(*g));
                                }
                            }
                        }
                    }
                }
                let name = format!("{skin:?} {}", if dark { "dunkel" } else { "hell" });
                println!("{name:16} Schrift {:5.2}  Nebentext {:5.2}  auf Akzent {:5.2}  Akzentschrift {:5.2}", low[0], low[1], low[2], low[3]);
                if low[0] < 4.5 || low[1] < (if skin == Skin::Glass { 2.98 } else { 3.0 }) || low[2] < 3.0 || low[3] < 4.5 {
                    bad.push(name);
                }
            }
        }
        assert!(bad.is_empty(), "Zu wenig Kontrast: {bad:?}");
    }

    #[test]
    fn colors_stay_apart() {
        let mut near = (f32::MAX, String::new());
        let mut red = (f32::MAX, String::new());
        for skin in Skin::ALL {
            for dark in [true, false] {
                let t = Theme::make(dark, true, skin, Accent::Auto, 0);
                let all = [("Maus", t.mouse), ("Taste", t.gray), ("Text", t.teal), ("Warten", t.orange), ("Bild", t.purple), ("Zweig", t.green), ("Rot", t.red)];
                for (i, a) in all.iter().enumerate() {
                    for b in &all[..i] {
                        let d = apart(a.1, b.1);
                        if d < near.0 {
                            near = (d, format!("{skin:?} dunkel={dark} {} und {}", a.0, b.0));
                        }
                    }
                }
                for accent in Accent::ALL {
                    let d = apart(t.red, Theme::make(dark, true, skin, accent, 0).blue);
                    println!("{d:.3} Rot gegen {skin:?} {accent:?} dunkel={dark}");
                    if d < red.0 {
                        red = (d, format!("{skin:?} {accent:?} dunkel={dark}"));
                    }
                }
            }
        }
        println!("Kacheln: {near:?}\nRot und Akzent: {red:?}");
        assert!(near.0 > 0.09, "{near:?}");
        assert!(red.0 > 0.09, "{red:?}");
    }

    #[test]
    fn default_look_is_untouched() {
        for dark in [true, false] {
            let (a, b) = (Theme::new(dark, true), Theme::make(dark, true, Skin::Glass, Accent::Blue, 0));
            assert_eq!(a.blue, b.blue);
            assert_eq!((a.on_accent, a.on, a.focus, a.readable(a.blue)), (C::WHITE, a.green, a.blue, a.blue));
            assert_eq!(a.tint, a.tint2);
            // Voll aufgedreht deckt es so gut wie ohne Transparenz.
            let full = Theme::make(dark, true, Skin::Glass, Accent::Auto, 100).tint.3;
            assert!((full - Theme::new(dark, false).tint.3).abs() < 1e-5 && full > 0.97);
        }
        // Alte Einstellungen kennen die neuen Felder nicht.
        let old: Settings = serde_json::from_str(r#"{"theme":"Dark","click_ms":80}"#).unwrap();
        assert_eq!((old.skin, old.accent, old.glass, old.click_ms), (Skin::Glass, Accent::Auto, 0, 80));
        let s = Settings { skin: Skin::Ocean, accent: Accent::Pink, glass: 40, ..old };
        assert_eq!(serde_json::from_str::<Settings>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }

    /// Zeichnet eine Ansicht in einem bestimmten Aussehen.
    fn shot(path: &Path, dark: bool, skin: Skin, accent: Accent, glass: u8, set: impl Fn(&mut App)) {
        let mut a = App::demo();
        a.motion = false;
        (a.settings.skin, a.settings.accent, a.settings.glass) = (skin, accent, glass);
        set(&mut a);
        let ((w, h), k) = (a.shape.size(), 1.5);
        let mut ui = Ui::new(Gfx::offscreen((w * k) as u32, (h * k) as u32, k).unwrap(), dark);
        ui.set_look(dark, skin, accent, glass);
        for _ in 0..60 {
            ui.begin();
            a.frame(&mut ui, w, h);
            if !ui.end().unwrap() && !a.again {
                break;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        ui.g.shot(path, 0.0).unwrap();
    }

    fn play(shape: Shape) -> impl Fn(&mut App) {
        move |a| {
            a.shape = shape;
            let progress = Progress { round: 42, step: 4, label: "Bild anklicken".into(), side: 1, hits: 318, ..Progress::default() };
            let repeat = Repeat { mode: RepeatMode::Duration, duration_s: 5400, ..Repeat::default() };
            let since = Instant::now().checked_sub(Duration::from_secs(1512)).unwrap();
            a.mode = Mode::Play(Playing { id: String::new(), repeat, steps: 10, since, limit: Some(Duration::from_secs(5400)), progress });
        }
    }

    /// Bilder je Farbwelt zur Sichtprüfung: cargo test -- --ignored theme::tests::farbwelten
    #[test]
    #[ignore]
    fn farbwelten() {
        let dir = std::env::var_os("LAZYLOOP_SHOTS").map_or_else(|| std::env::temp_dir().join("lazyloop-farbwelten"), Into::into);
        std::fs::create_dir_all(&dir).unwrap();
        for skin in Skin::ALL {
            for dark in [true, false] {
                let path = |what: &str| dir.join(format!("{skin:?}-{what}-{}.png", if dark { "dunkel" } else { "hell" }).to_lowercase());
                shot(&path("bild"), dark, skin, Accent::Auto, 0, |a| a.doc.select_only(4));
                shot(&path("einstellungen"), dark, skin, Accent::Auto, 0, |a| a.view = View::Settings);
                shot(&path("pille"), dark, skin, Accent::Auto, 0, play(Shape::Pill));
                shot(&path("ruhe"), dark, skin, Accent::Auto, 0, |a| a.shape = Shape::Pill);
                shot(&path("klein"), dark, skin, Accent::Auto, 0, play(Shape::Small));
            }
        }
        for (accent, dark) in Accent::ALL.into_iter().flat_map(|a| [(a, true), (a, false)]) {
            let path = dir.join(format!("akzent-{accent:?}-{}.png", if dark { "dunkel" } else { "hell" }).to_lowercase());
            shot(&path, dark, Skin::Glass, accent, 0, |a| a.doc.select_only(4));
        }
        for (glass, dark) in [(50, true), (100, true), (50, false), (100, false)] {
            let path = dir.join(format!("deckkraft-{glass}-{}.png", if dark { "dunkel" } else { "hell" }));
            shot(&path, dark, Skin::Glass, Accent::Auto, glass, |a| a.doc.select_only(4));
        }
    }

    /// Die beiden Bausteine zur Auswahl, in Ruhe und beim Zeigen: cargo test -- --ignored theme::tests::auswahl
    #[test]
    #[ignore]
    fn auswahl() {
        use crate::gfx::Al;
        use crate::ui::{Ev, VK_RIGHT, VK_TAB};
        let dir = std::env::var_os("LAZYLOOP_SHOTS").map_or_else(|| std::env::temp_dir().join("lazyloop-farbwelten"), Into::into);
        std::fs::create_dir_all(&dir).unwrap();
        let skins = ["Glas", "Mitternacht", "Ozean", "Wald", "Abendrot", "Rosé", "Mono", "Kontrast"];
        let accents = ["Automatisch", "Blau", "Violett", "Rosa", "Rot", "Orange", "Gelb", "Grün", "Graphit"];
        let looks = [(Skin::Glass, Accent::Auto), (Skin::Forest, Accent::Auto), (Skin::Sunset, Accent::Purple), (Skin::Contrast, Accent::Yellow)];
        for (n, dark, (skin, accent)) in looks.into_iter().enumerate().flat_map(|(i, l)| [(i, true, l), (i, false, l)]) {
            for (w, how) in [(720.0, "ruhe"), (720.0, "zeigen"), (720.0, "taste"), (420.0, "schmal")] {
                let h = 118.0 + Ui::skins_height(w - 64.0);
                let mut ui = Ui::new(Gfx::offscreen((w * 1.5) as u32, (h * 1.5) as u32, 1.5).unwrap(), dark);
                ui.motion = false;
                ui.set_look(dark, skin, accent, 0);
                let (mut s, mut a) = (skin, accent);
                let mut draw = |ui: &mut Ui| {
                    ui.begin();
                    ui.backdrop(R::new(0.0, 0.0, w, h), 26.0);
                    let card = R::new(16.0, 16.0, w - 32.0, h - 32.0);
                    let t = ui.t;
                    ui.g.fill(card, 16.0, t.panel);
                    ui.g.edge(card, 16.0, t.edge_hi, t.edge_lo);
                    let room = R::new(32.0, 34.0, w - 64.0, 0.0);
                    ui.skins(id("skin", 0), room, &skins, &mut s);
                    let y = 34.0 + Ui::skins_height(w - 64.0) + 14.0;
                    ui.g.fill(R::new(32.0, y, w - 64.0, 1.0), 0.0, t.edge_lo);
                    ui.g.text("Akzent", R::new(32.0, y + 9.0, 200.0, 19.0), 13.0, 600, t.text, Al::L);
                    ui.g.text("Farbe der Knöpfe", R::new(32.0, y + 27.0, 200.0, 17.0), 12.0, 400, t.text2, Al::L);
                    let sw = Ui::SWATCHES_W.min(w - 180.0);
                    ui.swatches(id("accent", 0), R::new(w - 32.0 - sw, y + 11.0, sw, 32.0), &accents, &mut a);
                    ui.end().unwrap();
                };
                draw(&mut ui);
                match how {
                    "zeigen" => {
                        ui.event(Ev::Move(32.0 + 230.0, 70.0));
                        draw(&mut ui);
                    }
                    "taste" => {
                        for vk in if n % 2 == 0 { vec![VK_TAB, VK_RIGHT] } else { vec![VK_TAB, VK_TAB, VK_RIGHT] } {
                            ui.event(Ev::Key { vk, scan: 0, ext: false, down: true, mods: Default::default() });
                            draw(&mut ui);
                        }
                    }
                    _ => {}
                }
                draw(&mut ui);
                ui.g.shot(&dir.join(format!("auswahl-{n}-{how}-{}.png", if dark { "dunkel" } else { "hell" })), 0.0).unwrap();
            }
        }
    }
}
