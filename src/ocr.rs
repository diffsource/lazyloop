//! Zahlen vom Bildschirm lesen, mit der Texterkennung von Windows.
//!
//! Spielschrift ist bunt, fett und umrandet, damit tut sich die Erkennung schwer. Deshalb wird
//! erst die Schriftzeile gesucht und sauber schwarz auf weiß neu gezeichnet. Gelesen wird in
//! mehreren Fassungen, und nur eine Zahl mit klarer Mehrheit zählt.

use crate::vision::Frame;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Foundation::AsyncOperationCompletedHandler;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

// ---- Zahlen verstehen ----

/// Kürzel und ihre Zehnerpotenz.
#[rustfmt::skip]
const UNITS: &[(&str, i32)] = &[
    ("k", 3), ("m", 6), ("b", 9), ("t", 12), ("q", 15), ("qa", 15), ("qd", 15), ("qi", 18), ("qn", 18),
    ("sx", 21), ("sp", 24), ("oc", 27), ("no", 30), ("dc", 33),
    ("tsd", 3), ("mio", 6), ("mrd", 9), ("md", 9), ("bio", 12),
    ("тыс", 3), ("млн", 6), ("млрд", 9), ("трлн", 12), ("万", 4), ("亿", 8),
];

fn unit(s: &str) -> Option<i32> {
    let s = s.to_lowercase();
    UNITS.iter().find(|u| u.0 == s).map(|u| u.1)
}
fn is_space(c: char) -> bool {
    c.is_whitespace()
}

/// Eine Zahl im Text samt Stelle, an der sie steht.
#[derive(Debug, PartialEq)]
struct Num {
    value: f64,
    from: usize,
    to: usize,
}

/// Liest die Zahl, deren erste Ziffer bei `at` steht. None, wenn sie keinen klaren Sinn ergibt.
fn number(c: &[char], at: usize) -> Option<Num> {
    let get = |i: usize| c.get(i).copied().unwrap_or('\0');
    let digits = |from: usize| c[from.min(c.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = at + digits(at);
    let mut groups = vec![end - at];
    let mut marks: Vec<char> = vec![];
    loop {
        let (s, n) = (get(end), digits(end + 1));
        let fits = match s {
            '.' | ',' => n > 0,
            // Leerzeichen und Apostroph trennen nur Tausender.
            '\'' | '’' => n == 3,
            s if is_space(s) => n == 3 && groups[0] <= 3 && marks.iter().all(|&m| m == ' '),
            _ => false,
        };
        if !fits {
            break;
        }
        marks.push(if is_space(s) { ' ' } else { s });
        groups.push(n);
        end += 1 + n;
    }
    let tail = &groups[1..];
    let thousands = |t: &[usize]| groups[0] <= 3 && t.iter().all(|&n| n == 3);
    let (mut from, mut to) = (at, end);

    // Kürzel, direkt dahinter oder nach einem Leerzeichen.
    let gap = (is_space(get(end)) && get(end + 1).is_alphabetic()) as usize;
    let word: String = c[(end + gap).min(c.len())..].iter().take_while(|c| c.is_alphabetic()).collect();
    let len = word.chars().count();
    let (mut power, mut short) = (0, false);
    if let Some(p) = unit(&word) {
        (power, short, to) = (p, true, end + gap + len);
        if get(to).is_ascii_digit() {
            return None;
        }
    } else if gap == 0 && len > 0 {
        let exp = digits(end + 1 + (get(end + 1) == '+') as usize);
        if word.eq_ignore_ascii_case("e") && exp > 0 {
            to = end + 1 + (get(end + 1) == '+') as usize + exp;
            let e: String = c[to - exp..to].iter().collect();
            power = e.parse().ok()?;
        } else if !word.eq_ignore_ascii_case("x") {
            return None;
        }
    }
    // Uhrzeiten sind keine Zahlen.
    if get(end) == ':' && get(end + 1).is_ascii_digit() {
        return None;
    }

    // Wo beginnen die Nachkommastellen?
    let split = match marks.as_slice() {
        [] => None,
        ['.' | ','] => {
            let group = tail[0] == 3 && !short && groups[0] <= 3 && get(at) != '0';
            (!group).then_some(1)
        }
        [_] => thousands(tail).then_some(None)?,
        [first, mid @ .., last] => {
            if mid.iter().any(|m| m != first) || !thousands(&tail[..tail.len() - 1]) {
                return None;
            }
            if last != first {
                matches!(last, '.' | ',').then_some(Some(marks.len()))?
            } else {
                thousands(tail).then_some(None)?
            }
        }
    };
    let (mut text, mut part, mut i) = (String::new(), 0, at);
    while i < end {
        if c[i].is_ascii_digit() {
            text.push(c[i]);
        } else {
            part += 1;
            if Some(part) == split {
                text.push('.');
            }
        }
        i += 1;
    }
    // ",5" ist ein halb, sofern das Zeichen nicht zu etwas davor gehört.
    let before = |i: usize| i.checked_sub(1).map_or(' ', |i| c[i]);
    let open = |c: char| is_space(c) || matches!(c, '$' | '€' | '£' | '¥' | '+' | '-' | '−' | '(' | '[');
    if matches!(before(at), '.' | ',') && open(before(at - 1)) {
        if split.is_some() {
            return None;
        }
        text.insert_str(0, "0.");
        from -= 1;
    }
    // In einem Zug gelesen, damit 67.1M genau 67100000 ist.
    let mut value: f64 = format!("{text}e{power}").parse().ok()?;
    let mut i = from;
    while i > 0 && matches!(c[i - 1], '$' | '€' | '£' | '¥') {
        i -= 1;
    }
    if matches!(before(i), '-' | '−') && open(before(i.max(1) - 1)) {
        value = -value;
        from = i - 1;
    }
    value.is_finite().then_some(Num { value, from, to })
}

/// Erste Zahl im Text. Zahlen, die an einem Wort hängen ("Runde3"), zählen nur, wenn es keine andere gibt.
fn first(c: &[char]) -> Option<Num> {
    let digit = |i: usize| c[i].is_ascii_digit();
    let start = |i: usize| digit(i) && !(i > 0 && digit(i - 1)) && !(i > 1 && matches!(c[i - 1], '.' | ',') && digit(i - 2));
    let loose = |i: usize| {
        let word = c[..i].iter().rev().take_while(|c| c.is_alphabetic() || **c == '_').count();
        word == 0 || (word == 1 && matches!(c[i - 1], 'x' | 'X'))
    };
    let at = (0..c.len()).find(|&i| start(i) && loose(i)).or_else(|| (0..c.len()).find(|&i| start(i)))?;
    number(c, at)
}

/// Versteht Zahlen wie "6.33T", "$ 6,33 T", "1.234.567", "10k", "1,5 Mio" oder "27/37" (die erste zählt).
pub fn parse(s: &str) -> Option<f64> {
    first(&s.chars().collect::<Vec<_>>()).map(|n| n.value)
}

/// Räumt typische Verwechslungen der Texterkennung auf, aber nur zwischen Ziffern, wo kein Zweifel
/// bleibt. Ohne `sure` ist unklar, ob der Text alle Zeichen enthält, dann bleiben Buchstaben, was sie sind.
fn tidy(s: &str, sure: bool) -> Vec<char> {
    let mut c: Vec<char> = s.chars().map(|c| if matches!(c, '·' | '•') { '.' } else { c }).collect();
    let mark = |c: char| matches!(c, '.' | ',');
    // Ein "S" hinter dem Kürzel war ein "$".
    for i in 1..c.len() {
        if c[i] == 'S' && matches!(c[i - 1], 'K' | 'M' | 'B' | 'T') && !c.get(i + 1).is_some_and(|c| c.is_alphanumeric()) {
            c[i] = '$';
        }
    }
    // "6. 33" und "6 .33" gehören zusammen.
    let mut i = 1;
    while i + 1 < c.len() {
        let near = |a: usize, b: usize| c.get(a).zip(c.get(b)).is_some_and(|(a, b)| a.is_ascii_digit() && mark(*b));
        // Eine 1 kommt oft als I an, vor einem Kürzel ist sie trotzdem klar: "81. IB", "91 Ik".
        let num = |i: usize| match c.get(i) {
            Some('I' | 'l') => sure && unit(&c[i + 1..].iter().take_while(|c| c.is_alphabetic()).collect::<String>()).is_some(),
            d => d.is_some_and(|d| d.is_ascii_digit()),
        };
        let gap = c.get(i + 2) == Some(&' ');
        let one = c[i - 1].is_ascii_digit() && matches!(c[i + 1], 'I' | 'l') && num(i + 1);
        if c[i] == ' ' && (one || (i > 1 && near(i - 2, i - 1) && num(i + 1)) || (near(i - 1, i + 1) && num(i + 2 + gap as usize))) {
            c.remove(i);
        } else {
            i += 1;
        }
    }
    loop {
        let old = c.clone();
        for i in 0..if sure { c.len() } else { 0 } {
            let num = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(|c| c.is_ascii_digit());
            let left = num(i.checked_sub(1)) || (i >= 2 && mark(c[i - 1]) && num(Some(i - 2)));
            let right = num(Some(i + 1)) || (c.get(i + 1).is_some_and(|&n| mark(n)) && num(Some(i + 2)));
            let start = i == 0 || is_space(c[i - 1]) || matches!(c[i - 1], '$' | '+' | '-');
            let word: String = c[i + 1..].iter().take_while(|c| c.is_alphabetic()).collect();
            let short = left && unit(&word).is_some();
            // "T99T" kann nur 799T sein.
            let rest: Vec<char> = c[i + 1..].iter().take_while(|c| !is_space(**c)).copied().collect();
            let tail = rest.iter().position(|c| c.is_alphabetic()).map_or(String::new(), |i| rest[i..].iter().collect());
            let lead = start && right && unit(&tail).is_some();
            // Ein einzelner Strich am Rand ist oft ein Rahmen, ein Q am Ende ein Kürzel.
            let (digit, sure) = match c[i] {
                'O' => ('0', short || (start && right) || (left && word.is_empty())),
                'o' => ('0', short),
                'ø' | 'Ø' => ('0', left || right),
                'l' | 'I' | '|' => ('1', short),
                'S' | 's' => ('5', short),
                'Z' | 'z' => ('2', false),
                'T' => ('7', lead),
                'B' => ('8', false),
                _ => continue,
            };
            if sure || (left && right) {
                c[i] = digit;
            }
        }
        if c == old {
            return c;
        }
    }
}

/// Zahl aus erkanntem Text, strenger als `parse`: Was nach einem Lesefehler aussieht, zählt nicht.
fn glean(s: &str, sure: bool) -> Option<(f64, String)> {
    let mut c = tidy(s, sure);
    // Ein abgesetztes "0/0", "/0" oder "0/" hinter einer Zahl war ein Prozentzeichen.
    let sign = |t: &[char]| t.contains(&'/') && t.iter().all(|c| matches!(c, '0' | 'o' | 'O' | '/' | '*' | '.'));
    if let Some(i) = (2..c.len()).find(|&i| c[i - 1] == ' ' && c[i - 2].is_ascii_digit() && sign(&c[i..])) {
        c.truncate(i - 1);
    }
    let n = first(&c)?;
    let at = |i: usize| c.get(i).copied().unwrap_or(' ');
    let before = |d: usize| n.from.checked_sub(d).map_or(' ', |i| c[i]);
    // Zerrissene Zahl, verlorene Ziffern davor oder dahinter, ein "%", das als "0/0" gelesen wurde.
    let more = |i: usize| at(i).is_ascii_digit() || matches!(at(i), '.' | ',') && at(i + 1 + is_space(at(i + 1)) as usize).is_ascii_digit();
    let torn = (is_space(at(n.to)) || matches!(at(n.to), '+' | '-' | '–' | '—' | '*' | '|')) && more(n.to + 1) || at(n.to) == '-' && at(n.to + 1).is_alphabetic();
    // "142 a" war "142Qa", "5 /79" war "50/79" und "7 IOM" war "710M".
    let next: Vec<char> = c[(n.to + 1).min(c.len())..].iter().take_while(|c| c.is_alphabetic()).copied().collect();
    let cut = match next.as_slice() {
        ['x' | 'X'] | [] => at(n.to + 1) == '/' && at(n.to + 2).is_ascii_digit(),
        [_] => true,
        [part @ .., last] => part.iter().all(|c| "IlOoSZ".contains(*c)) && unit(&last.to_string()).is_some(),
    };
    let rest = is_space(at(n.to)) && cut;
    let lost = matches!(before(1), '/' | '\'' | '"') || (before(1) == ':' && !before(2).is_alphabetic()) || matches!(at(n.from), '.' | ',');
    let open = !(is_space(at(n.to)) || "/)]([%$€£¥!+-–—*|xX".contains(at(n.to)));
    let zero = at(n.from) == '0' && at(n.from + 1).is_ascii_digit() || before(1) == '.' && before(2).is_alphabetic() && (!before(3).is_alphabetic() || "lIiOoS".contains(before(2)));
    let percent = at(n.to - 1) == '0' && at(n.to) == '/' && matches!(at(n.to + 1), '0' | 'o' | 'O') && (n.to - n.from > 1 || !at(n.to + 2).is_ascii_digit());
    // Ein einzelner Buchstabe davor ist ein "x" oder ein Lesefehler.
    let word: Vec<char> = c[..n.from].iter().rev().take_while(|c| c.is_alphabetic()).copied().collect();
    let stuck = match word.as_slice() {
        [] => false,
        ['x' | 'X'] => false,
        [_] => true,
        w => matches!(before(w.len() + 1), '.' | ',') || before(w.len() + 1).is_ascii_digit(),
    };
    (!torn && !rest && !lost && !open && !zero && !percent && !stuck).then(|| (n.value, c[n.from..n.to].iter().collect()))
}

// ---- Texterkennung von Windows ----

/// Graustufenbild für die Texterkennung.
pub(crate) struct Sheet {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

struct Job {
    /// None fragt nur, ob es eine Texterkennung gibt.
    sheet: Option<Sheet>,
    reply: SyncSender<Option<Vec<Word>>>,
    /// Danach wartet niemand mehr auf die Antwort.
    until: Instant,
}

/// Ein erkanntes Wort, wo es im Bild steht und in welcher Zeile.
#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub text: String,
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub line: usize,
}

impl Word {
    fn mid(&self) -> f32 {
        (self.y0 + self.y1) / 2.0
    }
}

/// Auftragsschlange des einen Lese-Threads. Er allein spricht mit Windows, damit es egal ist,
/// welcher Thread liest und in welchem Zustand COM dort ist.
static DESK: Mutex<Option<SyncSender<Job>>> = Mutex::new(None);
/// Länger dauert kein Lesen, auch wenn Windows hängt.
pub(crate) const PATIENCE: Duration = Duration::from_secs(3);

fn engine() -> Result<OcrEngine> {
    OcrEngine::TryCreateFromUserProfileLanguages().or_else(|_| {
        let first = OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?;
        OcrEngine::TryCreateFromLanguage(&first)
    })
}

fn recognize(e: &OcrEngine, s: &Sheet, until: Instant) -> Result<Vec<Word>> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(&s.px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Gray8, s.w as i32, s.h as i32)?;
    let _ = writer.Close();
    let op = e.RecognizeAsync(&bmp)?;
    let (tx, rx) = sync_channel(1);
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.try_send(());
        Ok(())
    }))?;
    if rx.recv_timeout(until.saturating_duration_since(Instant::now())).is_err() {
        let _ = op.Cancel();
        return Err(E_ABORT.into());
    }
    let mut words = vec![];
    let all = op.GetResults()?;
    // Hält Windows die Schrift für schräg, meint es Stellen im gerade gerückten Bild.
    let (sin, cos) = all.TextAngle().and_then(|a| a.Value()).map_or((0.0, 1.0), |a| (a as f32).to_radians().sin_cos());
    let (cx, cy) = (s.w as f32 / 2.0, s.h as f32 / 2.0);
    for (line, l) in (&all.Lines()?).into_iter().enumerate() {
        for w in &l.Words()? {
            let r = w.BoundingRect()?;
            let (x, y) = (r.X + r.Width / 2.0 - cx, r.Y + r.Height / 2.0 - cy);
            let (x, y) = (cx + x * cos - y * sin - r.Width / 2.0, cy + x * sin + y * cos - r.Height / 2.0);
            words.push(Word { text: w.Text()?.to_string_lossy(), x0: x, x1: x + r.Width, y0: y, y1: y + r.Height, line });
        }
    }
    let _ = op.Close();
    let _ = bmp.Close();
    Ok(words)
}

fn reader(jobs: std::sync::mpsc::Receiver<Job>) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut e = None;
    while let Ok(j) = jobs.recv() {
        if j.until < Instant::now() {
            continue;
        }
        let r = catch_unwind(AssertUnwindSafe(|| {
            if e.is_none() {
                e = engine().ok();
            }
            match &j.sheet {
                // Nach einem Fehler lieber mit einer frischen Erkennung weiter.
                Some(s) => recognize(e.as_ref()?, s, j.until).map_err(|_| e = None).ok(),
                None => e.as_ref().map(|_| vec![]),
            }
        }));
        let _ = j.reply.try_send(r.unwrap_or(None));
    }
}

/// Hat schon einmal geantwortet. Bleibt eine Antwort später aus, fehlt nichts, dann hakt es nur gerade.
static WORKED: AtomicBool = AtomicBool::new(false);

/// Lässt den Lese-Thread arbeiten, None bei Fehler, Überlastung oder Zeitüberschreitung.
pub(crate) fn ask(sheet: Option<Sheet>, until: Instant) -> Option<Vec<Word>> {
    let (reply, answer) = sync_channel(1);
    {
        let mut desk = DESK.lock().unwrap_or_else(|e| e.into_inner());
        if desk.is_none() {
            let (tx, rx) = sync_channel(16);
            std::thread::Builder::new().name("lesen".into()).spawn(move || reader(rx)).ok()?;
            *desk = Some(tx);
        }
        match desk.as_ref()?.try_send(Job { sheet, reply, until }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return None,
            Err(TrySendError::Disconnected(_)) => {
                *desk = None;
                return None;
            }
        }
    }
    let words = answer.recv_timeout(until.saturating_duration_since(Instant::now())).ok()?;
    if words.is_some() {
        WORKED.store(true, Ordering::Relaxed);
    }
    words
}

/// Gibt es eine Texterkennung? Die Antwort wird gemerkt, ein Nein nur für zehn Sekunden.
pub fn available() -> bool {
    if WORKED.load(Ordering::Relaxed) {
        return true;
    }
    static KNOWN: Mutex<Option<(bool, Instant)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((yes, at)) = *known {
        if yes || at.elapsed() < Duration::from_secs(10) {
            return yes;
        }
    }
    let yes = ask(None, Instant::now() + PATIENCE).is_some();
    *known = Some((yes, Instant::now()));
    yes
}

// ---- Schriftzeile suchen ----

impl Sheet {
    fn cut(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Sheet {
        let px = (y0..y1).flat_map(|y| self.px[y * self.w + x0..y * self.w + x1].iter().copied()).collect();
        Sheet { w: x1 - x0, h: y1 - y0, px }
    }

    pub fn scaled(&self, k: f32) -> Sheet {
        let size = |n: usize| ((n as f32 * k).round() as usize).max(1);
        // Zwei Nachbarn je Zielpunkt und der Anteil des zweiten in 1/256.
        let axis = |from: usize, to: usize| -> Vec<(usize, usize, u32)> {
            (0..to)
                .map(|i| {
                    let p = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0.0, from as f32 - 1.0);
                    let a = p as usize;
                    (a, (a + 1).min(from - 1), ((p - a as f32) * 256.0) as u32)
                })
                .collect()
        };
        let (w, h) = (size(self.w), size(self.h));
        let (ax, ay) = (axis(self.w, w), axis(self.h, h));
        let mut px = Vec::with_capacity(w * h);
        for (y0, y1, fy) in ay {
            let (a, b) = (&self.px[y0 * self.w..][..self.w], &self.px[y1 * self.w..][..self.w]);
            for &(x0, x1, fx) in &ax {
                let top = a[x0] as u32 * (256 - fx) + a[x1] as u32 * fx;
                let low = b[x0] as u32 * (256 - fx) + b[x1] as u32 * fx;
                px.push(((top * (256 - fy) + low * fy) >> 16) as u8);
            }
        }
        Sheet { w, h, px }
    }

    /// Setzt die Randpunkte rundum fort. Schrift direkt am Bildrand übersieht die Erkennung.
    pub fn padded(&self, m: usize) -> Sheet {
        let (w, h) = (self.w + 2 * m, self.h + 2 * m);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = &self.px[y.saturating_sub(m).min(self.h - 1) * self.w..][..self.w];
            px.extend((0..w).map(|x| row[x.saturating_sub(m).min(self.w - 1)]));
        }
        Sheet { w, h, px }
    }

    /// Dasselbe Bild mehrmals nebeneinander und untereinander.
    fn tiled(&self, cols: usize, rows: usize) -> Sheet {
        let line: Vec<u8> = self.px.chunks_exact(self.w).flat_map(|r| r.repeat(cols)).collect();
        Sheet { w: self.w * cols, h: self.h * rows, px: line.repeat(rows) }
    }

    /// Weicher Rand, glatte Treppenstufen stören die Erkennung.
    pub fn soft(&self) -> Sheet {
        let mut px = self.px.clone();
        for y in 1..self.h.saturating_sub(1) {
            for x in 1..self.w.saturating_sub(1) {
                let i = y * self.w + x;
                let at = |i: usize| self.px[i] as u32;
                let row = |i: usize| at(i - 1) + 2 * at(i) + at(i + 1);
                px[i] = ((row(i - self.w) + 2 * row(i) + row(i + self.w)) / 16) as u8;
            }
        }
        Sheet { px, ..*self }
    }
}

/// Zusammenhängender Fleck einer Maske, rechts und unten ausschließlich.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Blob {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
    /// Punkte und deren Farbsumme.
    pub n: usize,
    sum: [u32; 3],
    /// Nummer in der Fleckenkarte, ab 1.
    pub id: u32,
}

impl Blob {
    pub fn w(&self) -> f32 {
        (self.x1 - self.x0) as f32
    }
    pub fn h(&self) -> f32 {
        (self.y1 - self.y0) as f32
    }
    /// Größter Farbabstand zweier Flecken.
    pub fn apart(&self, o: &Blob) -> f32 {
        (0..3).map(|i| (self.sum[i] as f32 / self.n as f32 - o.sum[i] as f32 / o.n as f32).abs()).fold(0.0, f32::max)
    }
}

/// Alle Flecken einer Maske, Nachbarn sind nur Punkte mit gemeinsamer Kante. `map` nennt danach je
/// Punkt die Nummer seines Flecks, 0 ist leer.
pub(crate) fn blobs(mask: &[bool], w: usize, map: &mut Vec<u32>, bgr: impl Fn(usize) -> [u8; 3]) -> Vec<Blob> {
    let h = mask.len() / w;
    map.clear();
    map.resize(mask.len(), 0);
    let (mut out, mut todo) = (vec![], vec![]);
    for start in 0..mask.len() {
        if !mask[start] || map[start] != 0 {
            continue;
        }
        let mut b = Blob { x0: w, y0: h, x1: 0, y1: 0, n: 0, sum: [0; 3], id: out.len() as u32 + 1 };
        map[start] = b.id;
        todo.push(start);
        while let Some(i) = todo.pop() {
            let (x, y, c) = (i % w, i / w, bgr(i));
            (b.x0, b.y0, b.x1, b.y1) = (b.x0.min(x), b.y0.min(y), b.x1.max(x + 1), b.y1.max(y + 1));
            b.n += 1;
            (0..3).for_each(|k| b.sum[k] += c[k] as u32);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && mask[j] && map[j] == 0 {
                    map[j] = b.id;
                    todo.push(j);
                }
            }
        }
        out.push(b);
    }
    out
}

/// Eine Schriftzeile: Zeichen von links nach rechts, Höhe einer Ziffer und Unterkante.
#[derive(Clone, Debug)]
struct Row {
    size: f32,
    foot: f32,
    score: f32,
    glyphs: Vec<Blob>,
    /// Direkt daneben kleben gleichfarbige Zeichen aneinander, die in glyphs fehlen.
    torn: bool,
}

/// Beste Schriftzeile unter den Flecken: viele gleich hohe und gleichfarbige auf einer Grundlinie.
fn row(all: &[Blob], w: usize, h: usize, min: f32) -> Option<Row> {
    let inside = |b: &Blob| b.x0 > 0 && b.y0 > 0 && b.x1 < w && b.y1 < h;
    let big: Vec<&Blob> = all.iter().filter(|b| b.h() >= min && b.w() <= 1.6 * b.h() && b.n as f32 >= 0.18 * b.w() * b.h() && inside(b)).collect();
    let mut best: Option<(f32, &Blob)> = None;
    for r in &big {
        let (size, mut score) = (r.h(), 0.0);
        for b in &big {
            let (dh, dy, dc) = ((b.h() - size).abs(), b.y1.abs_diff(r.y1) as f32, b.apart(r));
            if dh <= 0.13 * size + 1.0 && dy <= 0.1 * size + 1.0 && dc < 50.0 {
                score += 1.0 - 2.0 * ((dh + dy) / size + dc / 200.0);
            }
        }
        if best.map_or(true, |b| score > b.0) {
            best = Some((score, r));
        }
    }
    let (score, r) = best?;
    let foot = r.y1 as f32;
    // Überwiegen Kleinbuchstaben, geben die höheren Zeichen auf derselben Linie die Größe vor.
    let mut tall: Vec<f32> = big
        .iter()
        .filter(|b| b.h() >= r.h() * 0.95 && b.h() <= 1.5 * r.h() && b.y1.abs_diff(r.y1) as f32 <= 0.1 * r.h() + 1.0 && b.apart(r) < 50.0)
        .map(|b| b.h())
        .collect();
    tall.sort_by(f32::total_cmp);
    let size = if tall.len() >= 4 { tall[tall.len() * 9 / 10] } else { r.h() };
    // Punkte, Kleinbuchstaben und Zeichen mit Unterlänge gehören auch dazu.
    let mut glyphs: Vec<Blob> = all
        .iter()
        .filter(|b| {
            let mid = (b.y0 + b.y1) as f32 / 2.0;
            inside(b)
                && b.h() <= 1.6 * size
                && b.w() <= 2.0 * size
                && b.n as f32 >= 0.006 * size * size
                && mid > foot - 1.15 * size
                && mid < foot + 0.2 * size
                && (b.y0 as f32) < foot - 0.02 * size
                && b.apart(r) < 90.0
        })
        .copied()
        .collect();
    // Löcher in 0, 6, 8 und 9 liegen ganz im Rahmen eines größeren Zeichens.
    let boxes = glyphs.clone();
    glyphs.retain(|a| !boxes.iter().any(|b| b.n > a.n && b.x0 < a.x0 && b.y0 < a.y0 && b.x1 > a.x1 && b.y1 > a.y1));
    // Schimmert zwischen zwei Umrandungen der Hintergrund durch, steht das Stück meist über der Grundlinie
    // und reicht unter oder an seine Nachbarn. Punkt, Binde- und Pluszeichen haben dort Luft.
    let boxes: Vec<Blob> = glyphs.iter().filter(|b| b.h() > 0.6 * size && b.y1 as f32 > foot - 0.07 * size).copied().collect();
    let gap = |g: &Blob, left: bool| {
        let to = |b: &Blob| if left { g.x0 as f32 - b.x1 as f32 } else { b.x0 as f32 - g.x1 as f32 };
        boxes.iter().filter(|b| if left { b.x0 < g.x0 } else { b.x1 > g.x1 }).map(|b| to(b) / size).fold(9.0, f32::min)
    };
    glyphs.retain(|g| {
        let floats = g.y1 as f32 <= foot - 0.07 * size && g.y0 as f32 >= foot - 0.95 * size && g.h() < 0.6 * size;
        let (a, z) = (gap(g, true), gap(g, false));
        let (less, more) = (a.min(z), a.max(z));
        !(floats && (more < 0.1 || (less < -0.015 && more < 0.35)) || more < -0.02 && g.h() < 0.95 * size)
    });
    glyphs.sort_by_key(|g| (g.x0, g.y0));
    // Weit entfernte Flecken sind Hintergrund.
    let at = glyphs.iter().position(|g| g.id == r.id)?;
    let joined = |i: usize| glyphs[i].x0 as f32 - glyphs[..i].iter().map(|g| g.x1).max().unwrap_or(0) as f32 <= 1.3 * size;
    let a = (1..=at).rev().find(|&i| !joined(i)).unwrap_or(0);
    let b = (at + 1..glyphs.len()).find(|&i| !joined(i)).unwrap_or(glyphs.len());
    let glyphs = glyphs[a..b].to_vec();
    let (x0, x1) = (glyphs[0].x0 as f32, glyphs.iter().map(|g| g.x1).max()? as f32);
    let torn = all.iter().any(|b| {
        let mid = (b.y0 + b.y1) as f32 / 2.0;
        inside(b)
            && b.w() > 2.0 * size
            && b.h() > 0.6 * size
            && b.h() < 1.6 * size
            && mid > foot - size
            && mid < foot
            && b.apart(r) < 50.0
            && (b.x0 as f32 - x1).max(x0 - b.x1 as f32) < 0.6 * size
    });
    Some(Row { size, foot, score, glyphs, torn })
}

/// Wie aus Farbe Helligkeit wird, ab welcher Schwelle etwas Schrift ist und ob Schrift hell ist.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    kind: u8,
    cut: u8,
    light: bool,
}

/// Helligkeit eines Punkts: hellster Kanal, dunkelster Kanal oder wie das Auge sie sieht.
pub(crate) fn tone(kind: u8, p: [u8; 3]) -> u8 {
    match kind {
        0 => p[0].max(p[1]).max(p[2]),
        1 => p[0].min(p[1]).min(p[2]),
        _ => ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8,
    }
}

/// Die drei Farbkanäle eines Bildes.
struct Paint([Sheet; 3]);

impl Paint {
    fn of(f: &Frame) -> Paint {
        Paint([0, 1, 2].map(|c| Sheet { w: f.w, h: f.h, px: f.px.chunks_exact(4).map(|p| p[c]).collect() }))
    }
    fn at(&self, i: usize) -> [u8; 3] {
        [self.0[0].px[i], self.0[1].px[i], self.0[2].px[i]]
    }
    fn size(&self) -> (usize, usize) {
        (self.0[0].w, self.0[0].h)
    }
    fn tones(&self, kind: u8) -> Sheet {
        let (w, h) = self.size();
        Sheet { w, h, px: (0..w * h).map(|i| tone(kind, self.at(i))).collect() }
    }
    /// Beste Zeile in einer Sichtweise. `map` nennt je Punkt die Nummer seines Flecks.
    fn row(&self, tones: &Sheet, l: Look, min: f32, map: &mut Vec<u32>) -> Option<Row> {
        let mask: Vec<bool> = tones.px.iter().map(|&v| (v >= l.cut) == l.light).collect();
        row(&blobs(&mask, tones.w, map, |i| self.at(i)), tones.w, tones.h, min)
    }
}

/// Beste Zeile je Helligkeitsart und Richtung, die glaubwürdigste zuerst.
fn looks(p: &Paint) -> Vec<(Look, Row)> {
    let mut out: Vec<(Look, Row)> = vec![];
    let mut map = vec![];
    for kind in 0..3u8 {
        let s = p.tones(kind);
        for light in [true, false] {
            let mut found: Vec<(Look, Row)> = vec![];
            for cut in [50u8, 75, 100, 125, 150, 175, 200, 225] {
                let l = Look { kind, cut, light };
                found.extend(p.row(&s, l, 6.0, &mut map).map(|r| (l, r)));
            }
            // Aus der Mitte der Schwellen, die fast gleich gut sind: Da ist die Schrift am saubersten getrennt.
            let top = found.iter().map(|b| b.1.score).fold(0.0, f32::max);
            let good: Vec<usize> = (0..found.len()).filter(|&i| found[i].1.score >= top - 0.3).collect();
            if let Some(&m) = good.get(good.len() / 2) {
                out.push(found.swap_remove(m));
            }
        }
    }
    out.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    out
}

/// Form eines Zeichens, zum Nachprüfen der Texterkennung.
#[derive(Clone, Copy, Debug)]
struct Glyph {
    x0: f32,
    x1: f32,
    /// Oberkante über und Unterkante unter der Grundlinie, in Ziffernhöhen.
    top: f32,
    low: f32,
    /// Lücke bis zum linken und rechten Rand, je oben, in der Mitte und unten, in Zeichenbreiten.
    left: [f32; 3],
    right: [f32; 3],
    /// Links von oben bis unten gerade, wie B.
    stem: bool,
    /// Aus zwei Teilen übereinander, wie i und j.
    dotted: bool,
}

impl Glyph {
    fn new(b: &Blob, r: &Row, map: &[u32], w: usize) -> Glyph {
        let (h, wide) = ((b.y1 - b.y0) as f32, b.w());
        let (mut left, mut right) = ([0.0; 3], [0.0; 3]);
        for (k, (from, to)) in [(0.03, 0.12), (0.45, 0.55), (0.88, 0.97)].into_iter().enumerate() {
            let (a, z) = (b.y0 + (h * from) as usize, (b.y0 + (h * to).ceil() as usize).min(b.y1));
            let mut n = 0.0f32;
            for y in a..z {
                let line = &map[y * w + b.x0..y * w + b.x1];
                if let (Some(l), Some(r)) = (line.iter().position(|&i| i == b.id), line.iter().rposition(|&i| i == b.id)) {
                    left[k] += l as f32 / wide;
                    right[k] += (line.len() - 1 - r) as f32 / wide;
                    n += 1.0;
                }
            }
            left[k] /= n.max(1.0);
            right[k] /= n.max(1.0);
        }
        let stem = (b.y0..b.y1).all(|y| map[y * w + b.x0..y * w + b.x1].iter().position(|&i| i == b.id).is_some_and(|l| l as f32 <= 0.2 * wide));
        Glyph { x0: b.x0 as f32, x1: b.x1 as f32, top: (r.foot - b.y0 as f32) / r.size, low: (b.y1 as f32 - r.foot) / r.size, left, right, stem, dotted: false }
    }

    /// Von unten links nach oben rechts, ohne Querbalken wie bei der 7.
    fn slash(&self) -> bool {
        self.top > 0.9 && self.left[0] > 0.4 && self.right[2] > 0.4 && self.left[2] < 0.2 && self.right[0] < 0.2
    }
    /// Volle Breite oben, darunter ein Stamm genau in der Mitte.
    fn tee(&self) -> bool {
        let (l, r) = (self.left, self.right);
        l[0].max(r[0]) < 0.1 && l[1].min(r[1]) > 0.2 && l[2].min(r[2]) > 0.12 && (1..3).all(|i| (l[i] - r[i]).abs() < 0.1)
    }
    fn plus(&self) -> bool {
        let (l, r) = (self.left, self.right);
        l[0].min(l[2]).min(r[0]).min(r[2]) > 0.25 && l[1].max(r[1]) < 0.2
    }
    fn seven(&self) -> bool {
        self.left[0].max(self.right[0]) < 0.12 && self.right[2] > 0.25 && self.left[1] > self.left[2] + 0.08
    }
    /// Senkrechter Stamm am rechten Rand.
    fn one(&self) -> bool {
        self.right.iter().all(|&r| r < 0.08) && self.left[1].min(self.left[2]) > 0.3
    }

    /// Was das Zeichen seiner Form nach ist, wenn die Texterkennung hier `c` gelesen hat.
    fn check(&self, c: char, inner: bool, last: bool, size: f32) -> char {
        let square = self.left[0].max(self.left[2]) < 0.07 && self.stem;
        let high = self.top > 0.9 && self.top < 1.06 && self.low < 0.05;
        let digit = c.is_ascii_digit();
        match c {
            // Klein und auf der Grundlinie: Punkt oder Komma.
            _ if self.top < 0.42 && self.low > -0.05 && self.x1 - self.x0 < 0.42 * size => if c == ',' { ',' } else { '.' },
            _ if digit && self.low < -0.08 && self.plus() => '+',
            _ if digit && self.low < -0.08 && self.top + self.low < 0.35 => '-',
            '1' | 'l' | 'I' | '|' | '7' | 'J' | '(' if self.slash() => '/',
            // Höher als jede Ziffer und unten und oben darüber hinaus.
            _ if (digit || matches!(c, 'S' | 's' | 'B')) && self.top > 1.02 && self.low > 0.02 && self.top + self.low > 1.12 => '$',
            'S' | 's' if self.top + self.low > 1.1 => '$',
            'S' | 's' if high && inner => '5',
            '3' | '6' | '8' if square && last => 'B',
            'B' if self.left[1].max(self.left[0]) > 0.12 => '8',
            '1' | '7' | '+' | 'r' | 'I' if self.tee() && last => 'T',
            'T' | '1' if self.seven() && inner => '7',
            '4' | '7' | 'T' if self.one() && inner => '1',
            '1' | 'l' | 'I' | '|' | '!' if self.dotted => 'i',
            _ if (digit || matches!(c, 'g' | 'a' | '<')) && last && self.low > 0.15 && self.top < 0.9 && self.right.iter().all(|&r| r < 0.08) && self.left[2] > 0.5 => 'q',
            _ => c,
        }
    }
}

fn glyphs(r: &Row, map: &[u32], w: usize) -> Vec<Glyph> {
    let mut out: Vec<(Glyph, Blob)> = vec![];
    for b in &r.glyphs {
        let g = Glyph::new(b, r, map, w);
        // Punkte über i, j oder in einem Doppelpunkt gehören zum selben Zeichen.
        let same = out.iter_mut().rev().take(2).find(|(_, o)| {
            let both = o.x1.min(b.x1) as f32 - o.x0.max(b.x0) as f32;
            both > 0.6 * o.w().min(b.w()) && (o.y1 <= b.y0 || b.y1 <= o.y0)
        });
        match same {
            Some((o, _)) => *o = Glyph { x0: o.x0.min(g.x0), x1: o.x1.max(g.x1), top: o.top.max(g.top), low: o.low.max(g.low), left: [0.1; 3], right: [0.1; 3], stem: false, dotted: true },
            None => out.push((g, *b)),
        }
    }
    out.into_iter().map(|g| g.0).collect()
}

/// Ein Bild für die Texterkennung und die Zeichen, die darauf stehen.
struct Page {
    sheet: Sheet,
    glyphs: Vec<Glyph>,
    size: f32,
    /// Neu gezeichnet: Dann muss jedes Zeichen im Text wieder auftauchen.
    drawn: bool,
}

/// Zeichnet die Zeile schwarz auf weiß neu, Ziffern `size` Punkte hoch.
fn redraw(p: &Paint, l: Look, r: &Row, size: f32) -> Option<Page> {
    let g = &r.glyphs;
    let m = (0.35 * r.size).max(3.0) as usize;
    let (w, h) = p.size();
    let (x0, y0) = (g.iter().map(|g| g.x0).min()?.saturating_sub(m), g.iter().map(|g| g.y0).min()?.saturating_sub(m));
    let (x1, y1) = ((g.iter().map(|g| g.x1).max()? + m).min(w), (g.iter().map(|g| g.y1).max()? + m).min(h));
    let k = (size / r.size).min(2000.0 / (x1 - x0) as f32);
    let p = Paint([0, 1, 2].map(|c| p.0[c].cut(x0, y0, x1, y1).scaled(k)));
    let (w, h) = p.size();
    let mut map = vec![];
    let mut row = p.row(&p.tones(l.kind), l, 0.5 * size, &mut map)?;
    if row.torn {
        return None;
    }
    let (size, foot) = (row.size, row.foot);
    let line = Row { glyphs: vec![], ..row };
    let g = &mut row.glyphs;
    // Währungszeichen ragen oben und unten über und werden gern als 5 oder 8 gelesen: weg damit.
    // Anders als beim Q steht oben und unten nur der Strich in der Mitte heraus.
    g.retain(|g| {
        let tall = g.w() > 0.42 * size && (g.y0 as f32) < foot - 1.05 * size && g.y1 as f32 > foot + 0.05 * size && g.n as f32 > 0.38 * g.w() * g.h();
        let s = Glyph::new(g, &line, &map, w);
        !(tall && [0, 2].iter().all(|&i| s.left[i].min(s.right[i]) > 0.2 && (s.left[i] - s.right[i]).abs() < 0.2))
    });
    // Ebenso das Prozentzeichen aus drei Teilen: Kringel oben, Strich, Kringel unten.
    let ring = |g: &Blob| g.h() < 0.68 * size && g.h() > 0.3 * size && g.w() > 0.25 * size;
    let sign = (0..g.len().saturating_sub(2)).find(|&i| {
        ring(&g[i]) && ring(&g[i + 2]) && g[i + 1].h() > 0.8 * size && (g[i].y1 as f32) < foot - 0.25 * size && g[i + 2].y0 as f32 > foot - 0.75 * size && g[i + 2].y0 as f32 > g[i].y0 as f32 + 0.25 * size
    });
    if let Some(i) = sign {
        g.drain(i..i + 3);
    }
    let most = map.iter().copied().max().unwrap_or(0) as usize;
    let mut ink = vec![255; most + 1];
    row.glyphs.iter().for_each(|g| ink[g.id as usize] = 0);
    let m = 24;
    let sheet = Sheet { w, h, px: map.iter().map(|&i| ink[i as usize]).collect() }.padded(m).soft();
    let mut glyphs = glyphs(&row, &map, w);
    glyphs.iter_mut().for_each(|g| (g.x0, g.x1) = (g.x0 + m as f32, g.x1 + m as f32));
    Some(Page { sheet, glyphs, size, drawn: true })
}

/// Der Ausschnitt in Grau, zugeschnitten auf die Zeile, falls eine gefunden wurde.
fn plain(p: &Paint, kind: u8, found: Option<&(Look, Row)>, size: f32) -> Option<Page> {
    let s = p.tones(kind);
    let m = 20;
    let fit = |s: &Sheet, k: f32| k.min(2000.0 / s.w as f32).min(1200.0 / s.h as f32);
    let Some((l, r)) = found.filter(|r| r.1.score > 1.5) else {
        let k = fit(&s, 2.0 * size / s.h as f32);
        return Some(Page { sheet: s.scaled(k).padded(m), glyphs: vec![], size, drawn: false });
    };
    let gap = (0.6 * r.size) as usize;
    let x0 = r.glyphs.iter().map(|g| g.x0).min()?.saturating_sub(gap);
    let x1 = (r.glyphs.iter().map(|g| g.x1).max()? + gap).min(s.w);
    let y0 = ((r.foot - 1.3 * r.size).max(0.0) as usize).saturating_sub(gap / 2);
    let y1 = ((r.foot + 0.3 * r.size) as usize + gap / 2).min(s.h);
    let part = s.cut(x0, y0, x1, y1);
    let k = fit(&part, size / r.size);
    let mut map = vec![];
    let row = p.row(&p.tones(l.kind), *l, 6.0, &mut map)?;
    let mut glyphs = glyphs(&row, &map, s.w);
    glyphs.iter_mut().for_each(|g| (g.x0, g.x1) = ((g.x0 - x0 as f32) * k + m as f32, (g.x1 - x0 as f32) * k + m as f32));
    Some(Page { sheet: part.scaled(k).padded(m), glyphs, size: r.size * k, drawn: false })
}

/// Setzt den Text aus den Wörtern zusammen und prüft ihn an den Formen: Schrägstrich statt 1,
/// B statt 8, q statt 9. Abstände kommen aus dem Bild. Dazu, ob in jedem Wort mit Ziffern genau so
/// viele Zeichen stehen wie im Bild. Ist das bei neu gezeichneter Schrift nicht so, gilt sie nicht.
fn proof(glyphs: &[Glyph], size: f32, drawn: bool, words: &[Word]) -> Option<(String, bool)> {
    let (mut out, mut last): (String, Option<f32>) = (String::new(), None);
    let mut sure = true;
    // Hat die Erkennung direkt neben Ziffern ein Zeichen übersehen, fehlt der Zahl etwas.
    let missed = |g: &&Glyph| !words.iter().any(|w| (w.x0..=w.x1).contains(&((g.x0 + g.x1) / 2.0)));
    let close = |g: &Glyph, w: &Word| (g.x0 - w.x1).max(w.x0 - g.x1) < 0.5 * size;
    let digits = |w: &&Word| w.text.contains(|c: char| c.is_ascii_digit());
    if drawn && glyphs.iter().filter(missed).any(|g| g.top + g.low > 0.6 && words.iter().filter(digits).any(|w| close(g, w))) {
        return None;
    }
    for w in words {
        let mut c: Vec<char> = w.text.chars().filter(|c| !is_space(*c)).collect();
        let own: Vec<&Glyph> = glyphs.iter().filter(|g| (w.x0..=w.x1).contains(&((g.x0 + g.x1) / 2.0))).collect();
        let known = own.len() == c.len() && !c.is_empty();
        if known {
            for i in 0..c.len() {
                let after = c.get(i + 1).copied().unwrap_or(' ');
                let inner = after.is_ascii_digit() || i > 0 && (c[i - 1].is_ascii_digit() || c[i - 1] == '.');
                let last = i > 0 && !after.is_alphanumeric() && !c.get(i + 2).is_some_and(|c| c.is_ascii_digit());
                c[i] = own[i].check(c[i], inner, last, size);
            }
        } else if c.iter().any(|c| c.is_ascii_digit()) {
            sure = false;
            if drawn {
                return None;
            }
        }
        // Die Erkennung reißt Zahlen an schmalen Einsen gern auseinander.
        let limit = if c.first().is_some_and(|c| !c.is_alphabetic()) && out.ends_with(|c: char| !c.is_alphabetic()) { 0.42 } else { 0.25 };
        let near = known && last.is_some_and(|x| own[0].x0 - x < limit * size);
        if !out.is_empty() && !near {
            out.push(' ');
        }
        out.extend(c);
        last = known.then(|| own[own.len() - 1].x1);
    }
    Some((out, sure))
}

// ---- Abstimmen ----

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub value: f64,
    /// Die Zahl, wie sie dort steht, etwa "6.33T".
    pub text: String,
}

/// So viele Fassungen gibt es höchstens.
const VOICES: usize = 8;

/// Text der Fassung `i` des Ausschnitts, schon an den Formen geprüft, siehe `proof`.
fn voice(p: &Paint, found: &[(Look, Row)], i: usize, until: Instant) -> Option<(String, bool)> {
    // Neu gezeichnete Fassungen kommen aus verschiedenen Helligkeitsarten, wenn beide taugen.
    let drawn = |n: usize, size: f32| {
        let (l, r) = found.get(n).filter(|o| o.1.score > 0.7 * found[0].1.score).or(found.first())?;
        redraw(p, *l, r, size)
    };
    let page = match i {
        0 => drawn(0, 34.0),
        1 => drawn(1, 70.0),
        2 => plain(p, 0, found.first(), 40.0),
        3 => drawn(2, 28.0),
        4 => plain(p, 2, found.first(), 32.0),
        5 => drawn(0, 56.0),
        6 => drawn(1, 44.0),
        _ => plain(p, 1, found.first(), 48.0),
    }?;
    let mut words = ask(Some(page.sheet.tiled(1, 1)), until)?;
    if words.is_empty() {
        // Sehr kurzen Text übergeht die Erkennung oft ganz. Mehrmals nebeneinander und untereinander
        // fällt er ihr auf, es zählt die erste Kachel, in der sie etwas findet.
        let (w, h) = (page.sheet.w as f32, page.sheet.h as f32);
        let tile = |o: &Word| (o.mid() >= h, (o.x0 / w) as usize);
        words = ask(Some(page.sheet.tiled(if w < 5.0 * h { 3 } else { 1 }, 2)), until)?;
        if let Some(first) = words.iter().map(tile).min() {
            words.retain(|o| tile(o) == first);
            let x = first.1 as f32 * w;
            words.iter_mut().for_each(|o| (o.x0, o.x1) = (o.x0 - x, o.x1 - x));
        }
    }
    proof(&page.glyphs, page.size, page.drawn, &words)
}
/// Liest die Zahl im Ausschnitt. None, wenn keine da ist oder die Fassungen sich nicht einig sind.
pub fn read(f: &Frame) -> Option<Reading> {
    if f.w < 4 || f.h < 6 || f.w > 4000 || f.h > 2000 || f.px.len() != f.w * f.h * 4 {
        return None;
    }
    let until = Instant::now() + PATIENCE;
    let p = Paint::of(f);
    let found = looks(&p);
    let mut votes: Vec<(f64, String, usize, bool)> = vec![];
    let mut all = 0;
    for i in 0..VOICES {
        let Some((t, sure)) = voice(&p, &found, i, until).filter(|t| t.0.contains(|c: char| c.is_ascii_digit())) else { continue };
        // Auch wer Ziffern sieht, aber keine klare Zahl, stimmt damit gegen die anderen.
        all += 1;
        let Some((value, text)) = glean(&t, sure) else { continue };
        match votes.iter_mut().find(|v| v.0 == value) {
            Some(v) => (v.2, v.3) = (v.2 + 1, v.3 || sure),
            None => votes.push((value, text, 1, sure)),
        }
        // Zwei verschiedene Sichtweisen einig oder drei ohne Widerspruch: Das genügt.
        if votes[0].2 == all && (all == 3 || all == 2 && i == 1) {
            break;
        }
    }
    let (value, text, n, sure) = votes.into_iter().max_by_key(|v| v.2)?;
    (sure && n >= 2 && 2 * n > all).then_some(Reading { value, text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Area;

    /// Misst an echten Bildschirmfotos. LAZYLOOP_OCR_BILDER ist der Bildordner, LAZYLOOP_OCR_LISTE eine
    /// Textdatei mit Zeilen "Gruppe Bild x y w h Sollwert" (Bild ohne .png, "-" für keine Zahl),
    /// LAZYLOOP_OCR_AUSGABE bekommt alle Fassungen zum Nachsehen.
    #[test]
    #[ignore = "braucht einen eigenen Bildordner"]
    fn measure_on_screenshots() {
        let var = |n: &str| std::path::PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} fehlt")));
        let (dir, list) = (var("LAZYLOOP_OCR_BILDER"), std::fs::read_to_string(var("LAZYLOOP_OCR_LISTE")).unwrap());
        let (mut out, mut slow, mut sum) = (String::new(), Duration::ZERO, Duration::ZERO);
        let (mut good, mut none, mut wrong, mut n) = (0, vec![], vec![], 0u32);
        assert!(available());
        for l in list.lines().filter(|l| !l.trim().is_empty()) {
            let p: Vec<&str> = l.split_whitespace().collect();
            let num = |i: usize| p[i].parse::<i32>().unwrap();
            let f = Frame::load_png(&dir.join(format!("{}.png", p[1]))).unwrap();
            let f = f.crop(Area { x: num(2), y: num(3), w: num(4), h: num(5) }).unwrap();
            let t = Instant::now();
            let r = read(&f);
            let t = t.elapsed();
            (slow, sum, n) = (slow.max(t), sum + t, n + 1);
            let want = parse(p[6]);
            let kind = match (&r, want) {
                (r, w) if r.as_ref().map(|r| r.value) == w => "ok",
                (None, _) => "NONE",
                _ => "FALSCH",
            };
            match kind {
                "ok" => good += 1,
                "NONE" => none.push(l),
                _ => wrong.push(format!("{l} => {r:?}")),
            }
            out += &format!("{kind} {l} => {r:?} {t:?}\n");
            let paint = Paint::of(&f);
            let found = looks(&paint);
            for i in 0..VOICES {
                let v = voice(&paint, &found, i, Instant::now() + PATIENCE);
                out += &format!("    {i} {v:?} {:?}\n", v.as_ref().and_then(|(t, sure)| glean(t, *sure)));
            }
        }
        let text = format!("{good} richtig, {} None, {} falsch, {:?} im Mittel, {slow:?} höchstens\nNone: {none:#?}\nFalsch: {wrong:#?}\n", none.len(), wrong.len(), sum / n);
        println!("{text}");
        std::fs::write(var("LAZYLOOP_OCR_AUSGABE"), text + &out).unwrap();
    }

    #[test]
    fn parse_understands_numbers() {
        for (text, want) in [
            ("6.33T", 6.33e12),
            ("$ 6,33 T", 6.33e12),
            ("849T", 849e12),
            ("1.234.567", 1234567.0),
            ("1,234,567.89", 1234567.89),
            ("1.234.567,8", 1234567.8),
            ("1 234 567", 1234567.0),
            ("1'234'567", 1234567.0),
            ("1,234", 1234.0),
            ("1.234", 1234.0),
            ("1.234T", 1.234e12),
            ("1,234 Mio", 1234000.0),
            ("0.123", 0.123),
            ("1.2345", 1.2345),
            ("1234.5", 1234.5),
            ("10k", 1e4),
            ("1,5 Mio", 1.5e6),
            ("+17.1B", 17.1e9),
            ("975", 975.0),
            ("27/37", 27.0),
            ("12 %", 12.0),
            ("67.1M", 67100000.0),
            ("2 Tsd", 2000.0),
            ("3,5 mrd.", 3.5e9),
            ("1Qa", 1e15),
            ("2 qi", 2e18),
            ("3Sx", 3e21),
            ("4sp", 4e24),
            ("5Oc", 5e27),
            ("6NO", 6e30),
            ("7Dc", 7e33),
            ("-5", -5.0),
            ("-$2.5k", -2500.0),
            (",5", 0.5),
            ("1e6", 1e6),
            ("Level 12", 12.0),
            ("Runde3", 3.0),
            ("Runde3: 45 Punkte", 45.0),
            ("x2", 2.0),
            ("2x", 2.0),
            ("Preis: 40,5 Mio Gold", 40.5e6),
            ("  42  ", 42.0),
        ] {
            assert_eq!(parse(text), Some(want), "{text:?}");
        }
    }

    #[test]
    fn parse_rejects_nonsense() {
        for text in ["", "   ", "abc", "T", "$", "%", "-", ".,.", "1.2.3", "1,23,456", "1.234,567,8", "04:28", "12abc", "6.3T5", "1e999", "½", "٣"] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        // Überlange Eingaben und Zeichen aus mehreren Bytes dürfen nicht abstürzen.
        let long = "9".repeat(5000);
        for text in ["€€5€", "5😀", "😀.5", "é1ü", ",,5", "--5", "5.", ".", "1e", "1e+", long.as_str()] {
            let _ = parse(text);
        }
    }

    #[test]
    fn slips_of_the_reader() {
        for (text, want) in [
            ("6. 33T", Some(6.33e12)),
            ("$ 4O7", Some(407.0)),
            ("1l5", Some(115.0)),
            ("46S7", Some(4657.0)),
            ("81. IB", Some(81.1e9)),
            ("91 Ik", Some(911e3)),
            ("62.oM", Some(62e6)),
            ("T99T", Some(799e12)),
            ("6.33TS", Some(6.33e12)),
            ("50 0/0", Some(50.0)),
            ("27/37", Some(27.0)),
            // Zerrissen oder verstümmelt: lieber nichts.
            ("46 7T", None),
            ("3-99k", None),
            ("5+9", None),
            ("142 a", None),
            ("7 IOM", None),
            ("12 ATK", Some(12.0)),
            ("3 x", Some(3.0)),
            ("5 /79", None),
            ("V.04M", None),
            ("Sl.90Qa", None),
            ("/37", None),
            ("0/0", None),
            ("a5", None),
            ("06", None),
        ] {
            assert_eq!(glean(text, true).map(|n| n.0), want, "{text:?}");
        }
        // Ist unklar, ob Zeichen fehlen, bleiben Buchstaben, was sie sind.
        assert_eq!(glean("$ 62.oM", false), None);
    }

    use windows::core::HSTRING;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Gdi::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
        fn pick<T: Copy>(&mut self, v: &[T]) -> T {
            v[self.next(v.len())]
        }
    }

    /// Schrift auf einem Hintergrund, auf Wunsch umrandet wie in Spielen. Farben als RGB.
    #[derive(Clone, Copy, Debug)]
    struct Style {
        font: &'static str,
        weight: i32,
        size: i32,
        fill: [u8; 3],
        /// Farbe und Breite der Umrandung.
        edge: Option<([u8; 3], i32)>,
        back: [u8; 3],
        /// Streifen im Hintergrund.
        busy: bool,
    }

    fn paint(text: &str, s: Style) -> Frame {
        let rgb = |c: [u8; 3]| COLORREF(u32::from_le_bytes([c[0], c[1], c[2], 0]));
        unsafe {
            let dc = CreateCompatibleDC(None);
            // 4 ist ANTIALIASED_QUALITY.
            let font = CreateFontW(-s.size, 0, 0, 0, s.weight, 0, 0, 0, 0, 0, 0, 4, 0, &HSTRING::from(s.font));
            let old_font = SelectObject(dc, font);
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut size = Default::default();
            let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
            let (w, h) = (size.cx + s.size, size.cy + s.size / 3);
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old_bmp = SelectObject(dc, bmp);
            let px = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            for (i, p) in px.chunks_exact_mut(4).enumerate() {
                let (x, y) = (i % w as usize, i / w as usize);
                let dark = s.busy && ((x + y / 2) / 23) % 3 == 0;
                (0..3).for_each(|c| p[c] = if dark { s.back[2 - c] / 4 * 3 + 20 } else { s.back[2 - c] });
            }
            SetBkMode(dc, TRANSPARENT);
            let at = (s.size / 2, s.size / 6);
            if let Some((c, width)) = s.edge {
                // Rundum versetzt gezeichnet ergibt eine glatte Umrandung.
                SetTextColor(dc, rgb(c));
                for a in 0..24 {
                    let (dy, dx) = (a as f32 * std::f32::consts::TAU / 24.0).sin_cos();
                    let _ = TextOutW(dc, at.0 + (dx * width as f32).round() as i32, at.1 + (dy * width as f32).round() as i32, &wide);
                }
            }
            SetTextColor(dc, rgb(s.fill));
            let _ = TextOutW(dc, at.0, at.1, &wide);
            let _ = GdiFlush();
            let px = px.to_vec();
            SelectObject(dc, old_bmp);
            SelectObject(dc, old_font);
            let _ = DeleteObject(bmp);
            let _ = DeleteObject(font);
            let _ = DeleteDC(dc);
            Frame { x: 0, y: 0, w: w as usize, h: h as usize, px }
        }
    }

    const GAME: Style = Style { font: "Segoe UI", weight: 900, size: 36, fill: [20, 240, 30], edge: Some(([5, 30, 5], 3)), back: [90, 150, 220], busy: true };

    fn sample(rng: &mut Rng) -> (String, Style) {
        let mut n = |max: usize| rng.next(max);
        let small = match n(3) {
            0 => format!("{}.{:02}", 1 + n(9), n(100)),
            1 => format!("{}.{}", 10 + n(90), n(10)),
            _ => format!("{}", 100 + n(900)),
        };
        let short = ["K", "M", "B", "T", "Qa", "Qi", "k"][n(7)];
        let text = match n(11) {
            0 | 1 => format!("${small}{short}"),
            2 => format!("$ {small}{short}"),
            3 => format!("{small}{short}"),
            4 => format!("+{small}{short}"),
            5 => format!("{}", 10 + n(99990)),
            6 => format!("{},{:03}", 1 + n(999), n(1000)),
            7 => format!("{}.{:03}.{:03}", 1 + n(99), n(1000), n(1000)),
            8 => format!("{}/{}", n(60), 10 + n(90)),
            9 => format!("Level {}", 1 + n(200)),
            _ => format!("{} %", 10 + n(91)),
        };
        let (fill, edge, back) = rng.pick(&[
            ([255, 255, 255], Some([20, 20, 25]), [40, 170, 60]),
            ([20, 240, 30], Some([5, 30, 5]), [50, 220, 60]),
            ([255, 80, 190], Some([60, 5, 45]), [140, 150, 215]),
            ([255, 220, 60], Some([60, 35, 5]), [120, 190, 100]),
            ([235, 235, 235], None, [40, 42, 48]),
            ([25, 25, 30], None, [240, 240, 243]),
        ]);
        let size = 16 + rng.next(44) as i32;
        let style = Style {
            font: rng.pick(&["Segoe UI", "Arial Black", "Verdana", "Tahoma", "Trebuchet MS", "Bahnschrift"]),
            weight: if edge.is_some() { 800 } else { rng.pick(&[400, 700]) },
            size,
            fill,
            edge: edge.map(|c| (c, size / 14 + (size > 20) as i32)),
            back,
            busy: edge.is_some() && rng.next(2) == 0,
        };
        (text, style)
    }

    /// Ohne Texterkennung im Windows gibt es nichts zu prüfen.
    fn ready() -> bool {
        let yes = available();
        if !yes {
            println!("Keine Texterkennung installiert, Test übersprungen");
        }
        yes
    }

    #[test]
    fn reads_outlined_and_plain_text() {
        if !ready() {
            return;
        }
        let mut none = vec![];
        let plain = Style { font: "Segoe UI", weight: 400, size: 28, fill: [25, 25, 30], edge: None, back: [240, 240, 243], busy: false };
        for (text, style) in [("$6.33T", GAME), ("849T", GAME), ("+17.1B", GAME), ("27/37", GAME), ("1.234.567", plain), ("Level 42", plain), ("6,33 T", plain)] {
            let Some(r) = read(&paint(text, style)) else {
                none.push(text);
                continue;
            };
            assert_eq!(Some(r.value), parse(text), "{text}: {r:?}");
            assert_eq!(parse(&r.text), Some(r.value));
        }
        // Welche Zahl eine Windows-Version übergeht, ist Glückssache, falsch lesen darf sie keine.
        assert!(none.len() <= 2, "nicht gelesen: {none:?}");
    }

    /// Viele Schriften, Farben und Größen. Nicht jede wird gelesen, aber falsch darf kaum eine sein.
    #[test]
    fn rarely_wrong_on_many_samples() {
        if !ready() {
            return;
        }
        let (mut rng, mut good, mut wrong) = (Rng(2718), 0, vec![]);
        for _ in 0..120 {
            let (text, style) = sample(&mut rng);
            match read(&paint(&text, style)) {
                Some(r) if Some(r.value) == parse(&text) => good += 1,
                Some(r) => wrong.push((text, r, style)),
                None => {}
            }
        }
        println!("{good} von 120 richtig, {} falsch: {wrong:?}", wrong.len());
        assert!(good >= 96 && wrong.len() <= 2, "{good} richtig, falsch: {wrong:#?}");
    }

    #[test]
    fn nothing_to_read_gives_none() {
        let frame = |w: usize, h: usize, f: &dyn Fn(usize) -> u8| Frame { x: 0, y: 0, w, h, px: (0..w * h * 4).map(f).collect() };
        for (w, h) in [(0, 0), (0, 20), (20, 0), (1, 1), (3, 200), (200, 3), (4, 6), (50, 20), (500, 120), (4000, 6), (6, 2000), (5000, 5000 / 100)] {
            assert_eq!(read(&frame(w, h, &|_| 0)), None, "{w}x{h} schwarz");
            assert_eq!(read(&frame(w, h, &|_| 255)), None, "{w}x{h} weiß");
        }
        // Verlauf, Streifen und Rauschen.
        assert_eq!(read(&frame(120, 40, &|i| (i / 4 % 120) as u8 * 2)), None);
        assert_eq!(read(&frame(120, 40, &|i| if i / 4 % 120 / 6 % 2 == 0 { 30 } else { 220 })), None);
        let mut rng = Rng(5);
        let noise: Vec<u8> = (0..160 * 50 * 4).map(|_| rng.next(256) as u8).collect();
        assert_eq!(read(&frame(160, 50, &|i| noise[i])), None);
        // Bilddaten, die nicht zur Größe passen.
        assert_eq!(read(&Frame { x: 0, y: 0, w: 50, h: 20, px: vec![0; 17] }), None);
        assert_eq!(read(&Frame { x: 0, y: 0, w: usize::MAX, h: 20, px: vec![] }), None);
        if ready() {
            assert_eq!(read(&paint("Kaufen", GAME)), None);
        }
    }

    /// Aus mehreren Threads zugleich, auch wenn COM dort schon als STA läuft.
    #[test]
    fn works_from_any_thread() {
        use windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED;
        if !ready() {
            return;
        }
        let f = &paint("$6.33T", GAME);
        std::thread::scope(|s| {
            for i in 0..6 {
                s.spawn(move || {
                    if i % 2 == 0 {
                        let _ = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) };
                    }
                    for _ in 0..5 {
                        assert_eq!(read(f).map(|r| r.value), Some(6.33e12));
                    }
                });
            }
        });
    }

    /// Eigener Prozess, damit andere Tests die Zählung nicht stören. Die volle Fassung mit 2000
    /// Durchläufen: `cargo test ocr::tests::endurance_run -- --ignored --nocapture`
    #[test]
    fn endurance_without_leaks() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ocr::tests::endurance_run", "--ignored", "--nocapture"])
            .env("LAZYLOOP_TEST_LAPS", "150")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{text}");
        assert!(out.status.success() && text.contains("1 passed"), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    #[ignore = "dauert bis zu einer Minute, endurance_without_leaks startet eine kurze Fassung"]
    fn endurance_run() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GetProcessHandleCount, GR_GDIOBJECTS};
        #[link(name = "kernel32")]
        extern "system" {
            fn K32GetProcessMemoryInfo(p: *mut std::ffi::c_void, c: *mut usize, cb: u32) -> i32;
        }
        if !ready() {
            return;
        }
        // Privater Speicher in KB, Handles und GDI-Objekte.
        let state = || unsafe {
            let (p, mut c, mut n) = (GetCurrentProcess(), [0usize; 10], 0);
            assert_ne!(K32GetProcessMemoryInfo(p.0, c.as_mut_ptr(), 80), 0);
            GetProcessHandleCount(p, &mut n).unwrap();
            (c[9] / 1024, n, GetGuiResources(p, GR_GDIOBJECTS))
        };
        let mut rng = Rng(77);
        let frames: Vec<Frame> = (0..12).map(|_| sample(&mut rng)).map(|(t, s)| paint(&t, s)).collect();
        let n: usize = std::env::var("LAZYLOOP_TEST_LAPS").ok().and_then(|s| s.parse().ok()).unwrap_or(2000);
        let laps = |n: usize| (0..n).for_each(|i| drop(read(&frames[i % frames.len()])));
        println!("vorher {:?}", state());
        // Windows lädt sein Modell und füllt Zwischenspeicher, das zählt nicht.
        laps(n / 4 + 60);
        let start = state();
        let t = Instant::now();
        for _ in 0..4 {
            laps(n / 4);
            println!("{:?} nach {:?}", state(), t.elapsed());
        }
        let end = state();
        println!("{:?} je Aufruf", t.elapsed() / n as u32);
        assert!(end.0 < start.0 + 4 * 1024, "Speicher wächst: {start:?} -> {end:?}");
        assert!(end.1 <= start.1 + 8 && end.2 <= start.2, "Handles wachsen: {start:?} -> {end:?}");
    }
}