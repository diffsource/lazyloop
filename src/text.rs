//! Einen Text auf dem Bildschirm finden, mit der Texterkennung von Windows.
//!
//! Glatte Schrift aus Programmen liest Windows direkt. Bunte, umrandete Spielschrift wird vorher
//! herausgelöst: Was wie eine Reihe Buchstaben aussieht, kommt schwarz auf weiß auf ein neues Blatt.

use crate::ocr::{self, blobs, tone, Blob, Sheet, Word};
use crate::vision::{Frame, Hit};
use std::borrow::Cow;
use std::time::Instant;

/// Wie ein Foto fürs Lesen aufbereitet wird.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sheen {
    /// Einfach grau.
    Plain,
    /// Nur, was heller (`light`) oder dunkler ist als die Schwelle und wie Schrift aussieht.
    Ink { kind: u8, cut: u8, light: bool },
}

/// Reihenfolge der Versuche: glatte Schrift, bunte Schrift mit dunklem Rand, dunkle und weiße Schrift.
const SHEENS: [Sheen; 4] = [
    Sheen::Plain,
    Sheen::Ink { kind: 0, cut: 150, light: true },
    Sheen::Ink { kind: 0, cut: 90, light: false },
    Sheen::Ink { kind: 1, cut: 190, light: true },
];

/// Behält Flecken, die wie Buchstaben in einer Zeile stehen, samt den Punkten darüber.
fn letters(all: &[Blob], tall: usize) -> Vec<bool> {
    let mut big: Vec<&Blob> = all
        .iter()
        .filter(|b| b.h() >= 7.0 && b.h() <= tall as f32 && b.w() <= 14.0 * b.h() && b.n as f32 >= 0.12 * b.w() * b.h())
        .collect();
    big.sort_by_key(|b| b.x0);
    let mut keep = vec![false; all.len() + 1];
    let reach = big.iter().map(|b| b.h()).fold(0.0, f32::max) * 1.2;
    for (i, a) in big.iter().enumerate() {
        for b in big[i + 1..].iter().take_while(|b| b.x0 as f32 - a.x1 as f32 <= reach) {
            let (hi, lo) = (a.h().max(b.h()), a.h().min(b.h()));
            // Kleinbuchstaben sind niedriger als Großbuchstaben, stehen aber auf derselben Linie.
            let gap = b.x0 as f32 - a.x1 as f32;
            let level = (a.y1.abs_diff(b.y1) as f32) < 0.35 * hi && a.y0.max(b.y0) < a.y1.min(b.y1);
            if gap <= 0.9 * hi && lo >= 0.45 * hi && level && a.apart(b) < 90.0 {
                keep[a.id as usize] = true;
                keep[b.id as usize] = true;
            }
        }
    }
    let kept: Vec<&Blob> = big.iter().filter(|b| keep[b.id as usize]).copied().collect();
    // i-Punkte, Umlaute, Satzzeichen und Bindestriche.
    for s in all.iter().filter(|s| s.n >= 3 && s.h() <= tall as f32) {
        let from = kept.partition_point(|k| (k.x0 as f32) < s.x0 as f32 - reach * 3.0);
        let near = kept[from..].iter().take_while(|k| k.x0 as f32 <= s.x1 as f32 + reach).any(|k| {
            let h = k.h();
            s.h() <= 0.6 * h
                && s.w() <= 0.8 * h
                && (s.x0 as f32) < k.x1 as f32 + 0.5 * h
                && s.x1 as f32 > k.x0 as f32 - 0.5 * h
                && s.y1 as f32 > k.y0 as f32 - 0.5 * h
                && (s.y0 as f32) < k.y1 as f32 + 0.3 * h
                && s.apart(k) < 90.0
        });
        keep[s.id as usize] |= near;
    }
    keep
}

/// Blatt für die Texterkennung, um `k` vergrößert. None: Darauf steht nichts, was nach Schrift aussieht.
fn sheet(f: &Frame, how: Sheen, k: f32) -> Option<Sheet> {
    let at = |i: usize| [f.px[i * 4], f.px[i * 4 + 1], f.px[i * 4 + 2]];
    let n = f.w * f.h;
    let grow = |s: Sheet| if k == 1.0 { s } else { s.scaled(k) };
    let (kind, cut, light) = match how {
        Sheen::Plain => return Some(grow(Sheet { w: f.w, h: f.h, px: (0..n).map(|i| tone(2, at(i))).collect() })),
        Sheen::Ink { kind, cut, light } => (kind, cut, light),
    };
    let tones: Vec<u8> = (0..n).map(|i| tone(kind, at(i))).collect();
    let mask: Vec<bool> = tones.iter().map(|&v| (v >= cut) == light).collect();
    let mut map = vec![];
    let all = blobs(&mask, f.w, &mut map, at);
    let keep = letters(&all, 220);
    if !keep.iter().any(|k| *k) {
        return None;
    }
    let mut px = vec![255u8; n];
    // Halbtöne am Rand bleiben erhalten, das hält kleine Schrift lesbar.
    let ink = |v: u8| {
        let d = if light { cut as f32 - v as f32 } else { v as f32 - cut as f32 };
        ((d + 20.0) / 70.0).clamp(0.0, 1.0) * 255.0
    };
    for i in 0..n {
        if keep[map[i] as usize] {
            let x = i % f.w;
            px[i] = px[i].min(ink(tones[i]) as u8);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < f.w, i + 1), (i >= f.w, i.wrapping_sub(f.w)), (i + f.w < n, i + f.w)] {
                if ok && map[j] == 0 {
                    px[j] = px[j].min(ink(tones[j]) as u8);
                }
            }
        }
    }
    Some(grow(Sheet { w: f.w, h: f.h, px }))
}

// ---- Vergleichen ----

/// Buchstaben, auf die es ankommt: ohne Groß und Klein, Akzente, Leer- und Satzzeichen. Nur was eine
/// Zahl verändert, bleibt stehen: „1,5“ ist nicht „15“ und „-5“ nicht „5“, „1.000“ aber „1000“.
fn key(s: &str) -> Vec<char> {
    // Kyrillische Buchstaben, die wie lateinische aussehen, zählen auf beiden Seiten als diese.
    const TWINS: (&str, &str) = ("авеёкмнорстухй", "abeekmhopctyxи");
    let fold = |c: char| match c {
        'à'..='å' | 'ā' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è'..='ë' | 'ę' | 'ě' => 'e',
        'ì'..='ï' => 'i',
        'ñ' | 'ń' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ß' => 's',
        '−' | '–' => '-',
        c => TWINS.0.chars().position(|t| t == c).and_then(|i| TWINS.1.chars().nth(i)).unwrap_or(c),
    };
    let low: Vec<char> = s.chars().flat_map(|c| c.to_lowercase()).map(fold).collect();
    let digit = |i: usize| low.get(i).is_some_and(|c| c.is_ascii_digit());
    let mut v = vec![];
    let mut i = 0;
    while i < low.len() {
        if low[i].is_alphanumeric() {
            v.push(low[i]);
            i += 1;
            continue;
        }
        let end = low[i..].iter().position(|c| c.is_alphanumeric()).map_or(low.len(), |n| i + n);
        if digit(end) && i > 0 && digit(i - 1) {
            let thousands = end - i == 1 && (".,'’".contains(low[i]) || low[i].is_whitespace()) && (end..end + 3).all(digit) && !digit(end + 3);
            if !thousands {
                let c = low[i..end].iter().copied().find(|c| !c.is_whitespace()).unwrap_or(' ');
                v.push(if c == ',' { '.' } else { c });
            }
        } else if digit(end) && low[end - 1] == '-' && (i == 0 || end - i > 1) {
            v.push('-');
        }
        i = end;
    }
    if v.is_empty() { low.into_iter().filter(|c| !c.is_whitespace()).collect() } else { v }
}

/// Steht in dem Text etwas, wonach sich suchen lässt?
pub fn usable(want: &str) -> bool {
    !key(want).is_empty()
}

/// Ein fremdes oder fehlendes Zeichen. In Zahlen zählt es so viel, dass nie "Level 10" für "Level 11" gilt.
fn weight(c: char) -> f32 {
    if c.is_alphabetic() { 1.0 } else { 3.0 }
}

/// Wie weit zwei Zeichen auseinanderliegen. Was die Erkennung gern verwechselt, kostet fast nichts.
/// `strict`: Es geht um eine Zahl, da ist „10B“ nicht „108“ und „3D“ nicht „30“.
fn differs(a: char, b: char, strict: bool) -> f32 {
    const ALIKE: [&str; 7] = ["0oqd", "1ilj|", "5s", "8b", "2z", "6g", "9gq"];
    const DIGITS: [&str; 2] = ["0o", "1il|"];
    let (x, y) = (a.is_ascii_digit(), b.is_ascii_digit());
    let pairs: &[&str] = if strict && x != y { &DIGITS } else { &ALIKE };
    if a == b {
        0.0
    } else if !(x && y) && pairs.iter().any(|g| g.contains(a) && g.contains(b)) {
        0.15
    } else {
        weight(a).max(weight(b))
    }
}

/// Kleinster Aufwand, um `a` in `b` zu verwandeln.
fn distance(a: &[char], b: &[char]) -> f32 {
    let strict = b.iter().any(|c| c.is_ascii_digit());
    let mut row = vec![0.0; b.len() + 1];
    for (j, y) in b.iter().enumerate() {
        row[j + 1] = row[j] + weight(*y);
    }
    for x in a {
        let mut last = row[0];
        row[0] += weight(*x);
        for (j, y) in b.iter().enumerate() {
            let v = (last + differs(*x, *y, strict)).min(row[j] + weight(*y)).min(row[j + 1] + weight(*x));
            last = std::mem::replace(&mut row[j + 1], v);
        }
    }
    row[b.len()]
}

/// Güte ohne Rücksicht auf die Umgebung, 1 heißt gleich.
fn like(read: &[char], want: &[char]) -> f32 {
    let score = 1.0 - distance(read, want) / want.len().max(read.len()).max(1) as f32;
    // Lauter ähnliche und kein einziges gleiches Zeichen: „is“ ist nicht „15“.
    if want.iter().any(|c| read.contains(c)) { score } else { score.min(0.5) }
}

/// Abzug für einen Text, neben dem noch etwas anderes in der Zeile steht.
const COMPANY: f32 = 0.02;

/// Ab dieser Güte zählt ein Text als gefunden: ein Fehler je sechs Zeichen, bei Text mit Ziffern keiner.
fn enough(want: &[char]) -> f32 {
    let slips = if want.iter().any(|c| c.is_ascii_digit()) { 0 } else { want.len() / 6 };
    1.0 - (slips as f32 + 0.35) / want.len().max(1) as f32 - COMPANY
}

/// Beste Stellen des gesuchten Texts in den gelesenen Wörtern, ohne Überlappung, dazu was dort steht.
/// Steht er allein in seiner Zeile, geht er einer Zeile vor, die ihn nur enthält.
fn spots(words: &[Word], want: &[char], k: f32) -> Vec<(Hit, String)> {
    let letters = want.iter().any(|c| c.is_alphanumeric());
    // Ein Treffer beginnt und endet nicht mit einem Aufzählungszeichen.
    let solid: Vec<bool> = words.iter().map(|w| if letters { w.text.chars().any(|c| c.is_alphanumeric()) } else { !key(&w.text).is_empty() }).collect();
    let mut out: Vec<(usize, usize, f32)> = vec![];
    for i in (0..words.len()).filter(|i| solid[*i]) {
        let (mut raw, mut run) = (String::new(), vec![]);
        for j in i..words.len() {
            if words[j].line != words[i].line || run.len() > want.len() + 2 {
                break;
            }
            if j > i {
                raw.push(' ');
            }
            raw += &words[j].text;
            run = key(&raw);
            if !solid[j] {
                continue;
            }
            let other = |n: usize| words.get(n).is_none_or(|w| w.line != words[i].line);
            let alone = (i == 0 || other(i - 1)) && other(j + 1);
            let score = like(&run, want) - if alone { 0.0 } else { COMPANY };
            if score > 0.4 {
                out.push((i, j, score));
            }
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    let mut used = vec![false; words.len()];
    let mut hits = vec![];
    for (i, j, score) in out {
        if used[i..=j].iter().any(|u| *u) {
            continue;
        }
        used[i..=j].fill(true);
        let part = &words[i..=j];
        let edge = |f: fn(&Word) -> f32, g: fn(f32, f32) -> f32| part.iter().map(f).reduce(g).unwrap_or(0.0) / k;
        let (x0, x1) = (edge(|w| w.x0, f32::min), edge(|w| w.x1, f32::max));
        let (y0, y1) = (edge(|w| w.y0, f32::min), edge(|w| w.y1, f32::max));
        let hit = Hit { x: x0 as i32, y: y0 as i32, w: (x1 - x0).ceil().max(1.0) as i32, h: (y1 - y0).ceil().max(1.0) as i32, score };
        hits.push((hit, part.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")));
    }
    hits
}

// ---- Suchen ----

/// Was ein Blick ergeben hat.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// Passende Stellen, die beste zuerst.
    pub hits: Vec<Hit>,
    /// Ohne Treffer: die ähnlichste Stelle und was dort steht.
    pub near: Option<(Hit, String)>,
    /// Gelesene Zeilen aus der ergiebigsten Fassung.
    pub lines: Vec<String>,
    /// Ohne Treffer, aber auch nicht alles gelesen: Das heißt weder ja noch nein.
    pub unsure: bool,
    /// Windows hat hier gar keine Texterkennung.
    pub blind: bool,
}

pub const NO_READER: &str = key!("Windows kann hier noch keinen Text lesen. Füg in den Windows-Einstellungen bei deiner Sprache die optische Zeichenerkennung hinzu.");
pub const SILENT: &str = key!("Die Texterkennung von Windows antwortet gerade nicht.");

/// Größtes Bild, das die Texterkennung annimmt.
const WIDEST: f32 = 9000.0;

/// Vergrößerung vor dem Lesen. Kleine Ausschnitte vertragen mehr, ein ganzer Bildschirm muss flott bleiben.
fn zoom(w: usize, h: usize) -> f32 {
    (4.6e6 / (w * h) as f32).sqrt().clamp(1.0, 2.0).min(WIDEST / w.max(h) as f32)
}

/// Ein Foto, auf dem sich mehrere Texte suchen lassen. Jede Fassung wird höchstens einmal gelesen.
pub struct Page<'a> {
    f: Cow<'a, Frame>,
    read: [Option<Vec<Word>>; SHEENS.len()],
}

impl<'a> Page<'a> {
    pub fn new(f: Cow<'a, Frame>) -> Page<'a> {
        Page { f, read: Default::default() }
    }

    pub fn frame(&self) -> &Frame {
        &self.f
    }

    pub fn into_frame(self) -> Frame {
        self.f.into_owned()
    }

    /// None: Die Texterkennung hat nicht geantwortet.
    fn words(&mut self, n: usize, k: f32) -> Option<&[Word]> {
        if self.read[n].is_none() {
            self.read[n] = match sheet(&self.f, SHEENS[n], k) {
                Some(s) => ocr::ask(Some(s), Instant::now() + ocr::PATIENCE),
                None => Some(vec![]),
            };
        }
        self.read[n].as_deref()
    }

    /// Sucht `want`. `all` sieht sich alle Fassungen an, sonst genügt die erste mit einem klaren Treffer.
    /// `first` merkt sich, welche zuletzt geholfen hat, sie kommt beim nächsten Mal zuerst dran.
    /// Sagt `go` nein, ist sofort Schluss.
    pub fn find(&mut self, want: &str, all: bool, first: &mut usize, go: &dyn Fn() -> bool) -> Seen {
        let (mut out, want) = (Seen::default(), key(want));
        let (x, y, w, h) = (self.f.x, self.f.y, self.f.w, self.f.h);
        if w < 8 || h < 8 || self.f.px.len() != w * h * 4 || want.is_empty() {
            return out;
        }
        let k = zoom(w, h);
        let start = *first % SHEENS.len();
        let mut found: Vec<(Hit, String)> = vec![];
        let mut answers = 0;
        for n in std::iter::once(start).chain((0..SHEENS.len()).filter(|n| *n != start)) {
            if !go() {
                out.unsure = true;
                return out;
            }
            let Some(words) = self.words(n, k) else { continue };
            answers += 1;
            let lines = lines(words);
            if lines.len() > out.lines.len() {
                out.lines = lines;
            }
            let top = spots(words, &want, k);
            let clear = top.first().is_some_and(|h| h.0.score > 1.0 - COMPANY);
            if clear {
                *first = n;
            }
            found.extend(top);
            if clear && !all {
                break;
            }
        }
        out.blind = answers == 0 && !ocr::available();
        found.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        let need = enough(&want);
        for (mut h, text) in found {
            (h.x, h.y) = (h.x + x, h.y + y);
            if h.score < need {
                out.near = out.near.or(Some((h, text)).filter(|_| out.hits.is_empty()));
            } else if !out.hits.iter().any(|o| o.x < h.x + h.w && h.x < o.x + o.w && o.y < h.y + h.h && h.y < o.y + o.h) {
                out.hits.push(h);
            }
        }
        out.unsure = out.hits.is_empty() && answers < SHEENS.len();
        out
    }
}

fn lines(words: &[Word]) -> Vec<String> {
    let mut out: Vec<(usize, String)> = vec![];
    for w in words {
        match out.last_mut().filter(|l| l.0 == w.line) {
            Some(l) => l.1 += &format!(" {}", w.text),
            None => out.push((w.line, w.text.clone())),
        }
    }
    out.into_iter().map(|l| l.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{Al, Gfx, C, R};
    use std::collections::BTreeMap;

    fn find(f: &Frame, want: &str, all: bool, first: &mut usize) -> Seen {
        Page::new(Cow::Borrowed(f)).find(want, all, first, &|| true)
    }

    /// Misst an Bildschirmfotos. LAZYLOOP_TEXT_BILDER ist der Ordner, LAZYLOOP_TEXT_LISTE eine Datei mit
    /// Zeilen "Bild|Text|x|y" (Mitte des Texts, x leer heißt: nicht da).
    #[test]
    #[ignore = "braucht einen eigenen Bildordner"]
    fn measure_on_screenshots() {
        let var = |n: &str| std::path::PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} fehlt")));
        let (dir, list) = (var("LAZYLOOP_TEXT_BILDER"), std::fs::read_to_string(var("LAZYLOOP_TEXT_LISTE")).unwrap());
        assert!(ocr::available());
        let (mut ok, mut n, mut time) = (0, 0u32, [(0u32, 0u128); 2]);
        let (mut miss, mut wrong): (BTreeMap<String, u32>, Vec<String>) = Default::default();
        let mut frame: Option<(String, Frame)> = None;
        let mut first = BTreeMap::new();
        for l in list.lines().filter(|l| l.contains('|')) {
            let r: Vec<&str> = l.split('|').map(str::trim).collect();
            if frame.as_ref().is_none_or(|f| f.0 != r[0]) {
                frame = Some((r[0].into(), Frame::load_png(&dir.join(format!("{}.png", r[0]))).unwrap()));
            }
            let t = Instant::now();
            let hit = find(&frame.as_ref().unwrap().1, r[1], false, first.entry(r[1].to_string()).or_default()).hits.into_iter().next();
            let slot = &mut time[hit.is_some() as usize];
            *slot = (slot.0 + 1, slot.1 + t.elapsed().as_millis());
            n += 1;
            let at = r[2].parse::<i32>().ok().map(|x| (x, r[3].parse::<i32>().unwrap()));
            match (hit, at) {
                (None, None) => ok += 1,
                (Some(h), Some((x, y))) if (h.center().0 - x).abs() < 40 && (h.center().1 - y).abs() < 20 => ok += 1,
                (None, Some(_)) => *miss.entry(format!("{} {}", r[0], r[1])).or_default() += 1,
                (Some(h), _) => wrong.push(format!("{} {} bei {:?} {:.2}", r[0], r[1], h.center(), h.score)),
            }
        }
        let mean = time.map(|t| t.1 / t.0.max(1) as u128);
        println!("{ok}/{n} richtig, {} ms je Treffer, {} ms ohne Treffer\nfehlt {miss:?}\nfalsch {wrong:?}", mean[1], mean[0]);
    }

    /// Ein Fenster voller Schrift: Knöpfe in Farbe, glatter Text und umrandete Spielschrift.
    fn screen(items: &[(&str, f32, f32, f32, u32, Option<u32>)]) -> Frame {
        let (w, h) = (900, 560);
        let mut g = Gfx::offscreen(w, h, 1.0).unwrap();
        g.begin();
        g.fill(R::new(0.0, 0.0, w as f32, h as f32), 0.0, C::hex(0xE9ECF2));
        // Unruhiger Hintergrund in der unteren Hälfte.
        for i in 0..40 {
            let c = [0x2F8F45, 0x46B85C, 0x3777C8, 0x7B8FA8][i % 4];
            g.fill(R::new((i * 97 % 860) as f32, 290.0 + (i * 61 % 240) as f32, 120.0, 46.0), 0.0, C::hex(c));
        }
        for &(text, x, y, size, ink, edge) in items {
            let r = |dx: f32, dy: f32| R::new(x + dx - 200.0, y + dy - size, 400.0, 2.0 * size);
            if let Some(e) = edge {
                for a in 0..16 {
                    let (dy, dx) = (a as f32 * std::f32::consts::TAU / 16.0).sin_cos();
                    g.text(text, r(dx * size / 10.0, dy * size / 10.0), size, 700, C::hex(e), Al::C);
                }
            }
            g.text(text, r(0.0, 0.0), size, if edge.is_some() { 700 } else { 400 }, C::hex(ink), Al::C);
        }
        g.end().unwrap();
        Frame { x: 100, y: 50, w: w as usize, h: h as usize, px: g.pixels().unwrap() }
    }

    fn at(f: &Frame, want: &str) -> Option<(i32, i32)> {
        find(f, want, false, &mut 0).hits.first().map(|h| h.center())
    }

    #[test]
    fn finds_the_right_place() {
        if !ocr::available() {
            println!("Keine Texterkennung installiert, Test übersprungen");
            return;
        }
        let f = screen(&[
            ("Settings", 120.0, 60.0, 20.0, 0x1C1C22, None),
            ("Save changes", 420.0, 60.0, 16.0, 0x30343C, None),
            ("Home", 740.0, 60.0, 30.0, 0x1C1C22, None),
            ("Back to Home", 160.0, 180.0, 18.0, 0x1C1C22, None),
            ("Level 10", 480.0, 180.0, 22.0, 0x1C1C22, None),
            ("Level 11", 740.0, 180.0, 22.0, 0x1C1C22, None),
            ("Continue", 170.0, 400.0, 30.0, 0xFFFFFF, Some(0x101014)),
            ("Downloads", 480.0, 400.0, 34.0, 0xFFD23C, Some(0x3A2408)),
            ("Auto Save", 740.0, 480.0, 26.0, 0xFFFFFF, Some(0x101014)),
        ]);
        let mut miss = vec![];
        for (want, x, y) in [
            ("settings", 120, 60), ("Save changes", 420, 60), ("HOME", 740, 60), ("Level 11", 740, 180), ("Level 10", 480, 180),
            ("Continue", 170, 400), ("Downloads", 480, 400), ("Auto Save", 740, 480),
        ] {
            match at(&f, want) {
                None => miss.push(want),
                Some(p) => assert!((p.0 - x - 100).abs() < 25 && (p.1 - y - 50).abs() < 15, "{want} bei {p:?}"),
            }
        }
        // Was eine Windows-Version übergeht, ist Glückssache, daneben greifen darf sie nie.
        assert!(miss.len() <= 1, "nicht gefunden: {miss:?}");
        for want in ["Leave", "Level 12", "Level 1", "Restart", "Contact all", "", " "] {
            assert_eq!(at(&f, want), None, "{want}");
        }
        // Beide Zeilen mit „Home“, die eigene zuerst.
        let s = find(&f, "Home", true, &mut 0);
        assert!(s.hits.len() == 2 && s.hits[0].score > s.hits[1].score, "{:?}", s.hits);
        // Mehrere Suchen auf demselben Foto lesen nur einmal, ein Nein bricht sofort ab.
        let mut page = Page::new(Cow::Borrowed(&f));
        let s = page.find("Home", false, &mut 0, &|| false);
        assert!(s.hits.is_empty() && s.unsure && page.read.iter().all(|r| r.is_none()));
        assert_eq!(page.find("Settings", false, &mut 0, &|| true).hits.len(), 1);
        let read = page.read.iter().filter(|r| r.is_some()).count();
        assert!(page.find("Save changes", false, &mut 0, &|| true).hits.len() == 1 && page.read.iter().filter(|r| r.is_some()).count() == read);
        let s = find(&f, "Setups", false, &mut 0);
        assert!(s.hits.is_empty() && !s.unsure && s.near.is_some_and(|n| n.1 == "Settings") && s.lines.iter().any(|l| l == "Back to Home"));
    }

    #[test]
    fn close_enough_but_never_another_number() {
        let near = |a: &str, b: &str| {
            let (a, b) = (key(a), key(b));
            like(&a, &b) >= enough(&b)
        };
        for (read, want) in [
            ("CONTINUE!", "Continue"), ("Contlnue", "continue"), ("AutoSave", "Auto Save"), ("0ptionen", "Optionen"), ("Zuruck", "Zurück"), ("P1ay", "Play"),
            ("100x", "100x"), ("l0Ox", "100x"), ("l5", "15"), ("1,000", "1000"), ("1 000 000", "1.000.000"), ("1,5K", "1.5K"), ("+5", "5"), ("Level-5", "Level 5"),
            ("–5", "-5"), ("12:30", "12:30"), ("50%", "50"), ("...", "..."), (">", ">"),
        ] {
            assert!(near(read, want), "{read} {want}");
        }
        for (read, want) in [
            ("Ha4aTb", "Начать"), ("Store", "Stone"), ("Level 11", "Level 10"), ("Size 131K", "Size 13K"), ("Step", "Steps"), ("x2", "x3"), ("6", "9"), ("Leave", "Save"),
            // Kurze Wörter, die nur so aussehen wie Zahlen, und umgekehrt
            ("is", "15"), ("so", "50"), ("lo", "10"), ("IO", "10"), ("Go", "60"), ("I", "1"), ("S", "5"), ("B", "8"), ("50", "so"),
            ("10B", "108"), ("108", "10B"), ("3D", "30"), ("5s", "55"),
            // Zeichen, die eine Zahl verändern
            ("15K", "1.5K"), ("1.5K", "15K"), ("150", "1.50"), ("5", "-5"), ("-5", "5"), ("1230", "12:30"), ("2 5", "25"), ("1/5", "15"), ("..", "..."),
        ] {
            assert!(!near(read, want), "{read} {want}");
        }
    }

    #[test]
    fn numbers_split_into_words_stay_whole() {
        let words = |t: &[&str]| -> Vec<Word> {
            t.iter().enumerate().map(|(i, t)| Word { text: t.to_string(), x0: i as f32 * 50.0, x1: i as f32 * 50.0 + 40.0, y0: 0.0, y1: 12.0, line: 0 }).collect()
        };
        let best = |t: &[&str], want: &str| {
            let want = key(want);
            spots(&words(t), &want, 1.0).into_iter().next().filter(|h| h.0.score >= enough(&want)).map(|h| (h.0.x, h.0.w))
        };
        assert_eq!(best(&["1.", "5K"], "1.5K"), Some((0, 90)));
        assert_eq!((best(&["1.", "5K"], "15K"), best(&["Level", "1", "1"], "Level 11")), (None, None));
        assert_eq!((best(&["1", "000", "Punkte"], "1000"), best(&["Level", "1", "1"], "Level 1")), (Some((0, 90)), Some((0, 90))));
        // Aufzählungszeichen gehören nicht zum Treffer.
        assert_eq!(best(&["-", "Weiter", "!"], "Weiter"), Some((50, 40)));
        assert_eq!(best(&["Seite", ">"], ">"), Some((50, 40)));
    }

    #[test]
    fn odd_frames_are_safe() {
        let frame = |w: usize, h: usize, v: u8| Frame { x: 0, y: 0, w, h, px: vec![v; w * h * 4] };
        for (w, h) in [(0, 0), (1, 1), (8, 8), (3, 900), (900, 9), (5000, 12)] {
            for v in [0, 128, 255] {
                assert!(find(&frame(w, h, v), "Weiter", true, &mut 9).hits.is_empty());
            }
        }
        assert!(find(&Frame { x: 0, y: 0, w: 50, h: 20, px: vec![0; 9] }, "Weiter", false, &mut 0).hits.is_empty());
        assert!(zoom(20_000, 900) < 0.5 && zoom(100, 40) == 2.0);
    }
}
