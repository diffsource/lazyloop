//! Bildschirm abgreifen und Bilder darin wiederfinden.
//!
//! Grobe Suche auf einer verkleinerten Kopie (normierte Kreuzkorrelation), dann Stufe für
//! Stufe verfeinern und am Ende in voller Auflösung mit Farben vergleichen.

use crate::crew;
use crate::model::Area;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;

/// Ausschnitt des Bildschirms, BGRA, Ursprung in Bildschirmkoordinaten.
#[derive(Clone)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Frame {
    pub fn crop(&self, a: Area) -> Option<Frame> {
        let cut = |from: i32, len: i32, own: i32, max: usize| {
            let a = from as i64 - own as i64;
            (a.clamp(0, max as i64) as usize, (a + len as i64).clamp(0, max as i64) as usize)
        };
        let (x0, x1) = cut(a.x, a.w, self.x, self.w);
        let (y0, y1) = cut(a.y, a.h, self.y, self.h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
        for y in y0..y1 {
            px.extend_from_slice(&self.px[(y * self.w + x0) * 4..(y * self.w + x1) * 4]);
        }
        Some(Frame { x: self.x + x0 as i32, y: self.y + y0 as i32, w: x1 - x0, h: y1 - y0, px })
    }

    /// Farbe eines Bildschirmpunkts, None außerhalb des Ausschnitts.
    pub fn rgb(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        let (x, y) = (x as i64 - self.x as i64, y as i64 - self.y as i64);
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return None;
        }
        let p = self.px.get((y as usize * self.w + x as usize) * 4..)?.get(..3)?;
        Some([p[2], p[1], p[0]])
    }

    /// Mittlere Farbe im 3×3-Feld um einen Punkt, None wenn der Punkt selbst fehlt.
    pub fn mean3(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        self.rgb(x, y)?;
        let (mut sum, mut n) = ([0u32; 3], 0);
        for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = self.rgb(x.saturating_add(dx), y.saturating_add(dy)) {
                    (0..3).for_each(|i| sum[i] += c[i] as u32);
                    n += 1;
                }
            }
        }
        Some(sum.map(|s| ((s + n / 2) / n) as u8))
    }

    /// Alles nahezu schwarz: so sehen Spiele im exklusiven Vollbild für Bildschirmfotos aus.
    pub fn is_black(&self) -> bool {
        !self.px.is_empty() && self.px.chunks_exact(4).all(|p| p[0].max(p[1]).max(p[2]) <= 10)
    }

    /// Passen Maße und Daten zusammen?
    fn sound(&self) -> bool {
        self.w > 0 && self.h > 0 && self.px.len() == self.w * self.h * 4
    }

    /// Kopie in anderer Größe, weich gerechnet wie auf der Grafikkarte.
    pub fn resized(&self, w: usize, h: usize) -> Frame {
        // Anteile der Quellpunkte an jedem Zielpunkt einer Achse.
        let axis = |from: usize, to: usize| -> Vec<Vec<(usize, f32)>> {
            let ratio = from as f32 / to as f32;
            let reach = ratio.max(1.0);
            (0..to)
                .map(|i| {
                    let mid = (i as f32 + 0.5) * ratio - 0.5;
                    let (a, b) = ((mid - reach).ceil() as i64, (mid + reach).floor() as i64);
                    let v: Vec<(usize, f32)> = (a..=b)
                        .map(|s| (s.clamp(0, from as i64 - 1) as usize, 1.0 - (s as f32 - mid).abs() / reach))
                        .collect();
                    let sum: f32 = v.iter().map(|x| x.1).sum();
                    v.into_iter().map(|x| (x.0, x.1 / sum)).collect()
                })
                .collect()
        };
        let (ax, ay) = (axis(self.w, w), axis(self.h, h));
        let mut mid = vec![0f32; w * self.h * 4];
        for y in 0..self.h {
            for (x, part) in ax.iter().enumerate() {
                for &(s, k) in part {
                    (0..4).for_each(|c| mid[(y * w + x) * 4 + c] += self.px[(y * self.w + s) * 4 + c] as f32 * k);
                }
            }
        }
        let mut px = vec![0u8; w * h * 4];
        for (y, part) in ay.iter().enumerate() {
            for i in 0..w * 4 {
                px[y * w * 4 + i] = part.iter().map(|&(s, k)| mid[s * w * 4 + i] * k).sum::<f32>().round() as u8;
            }
        }
        Frame { x: self.x, y: self.y, w, h, px }
    }

    /// Als PNG. `made` ist die Größe des Fensters bei der Aufnahme, sie wächst später mit.
    pub fn png(&self, made: Option<(i32, i32)>) -> std::io::Result<Vec<u8>> {
        let mut out = vec![];
        let mut enc = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        if let Some((w, h)) = made {
            enc.add_text_chunk(MADE.into(), format!("{w}x{h}")).map_err(std::io::Error::other)?;
        }
        let rgb: Vec<u8> = self.px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        enc.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(std::io::Error::other)?;
        Ok(out)
    }

    pub fn save_png(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.png(None)?)
    }

    pub fn load_png(path: &Path) -> std::io::Result<Frame> {
        Self::read_png(path).map(|p| p.0)
    }

    /// Bild und, falls vermerkt, die Größe des Fensters bei der Aufnahme.
    pub fn read_png(path: &Path) -> std::io::Result<(Frame, Option<(i32, i32)>)> {
        let f = std::io::BufReader::new(std::fs::File::open(path)?);
        let mut dec = png::Decoder::new(f);
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = dec.read_info().map_err(std::io::Error::other)?;
        let made = r.info().uncompressed_latin1_text.iter().find(|t| t.keyword == MADE).and_then(|t| {
            let (w, h) = t.text.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?)).filter(|(w, h)| *w > 0 && *h > 0)
        });
        let mut buf = vec![0; r.output_buffer_size()];
        let i = r.next_frame(&mut buf).map_err(std::io::Error::other)?;
        let n = i.color_type.samples();
        let px = buf[..i.buffer_size()]
            .chunks_exact(n)
            .flat_map(|p| if n >= 3 { [p[2], p[1], p[0], 255] } else { [p[0], p[0], p[0], 255] })
            .collect();
        Ok((Frame { x: 0, y: 0, w: i.width as usize, h: i.height as usize, px }, made))
    }
}

const MADE: &str = "Fenster";

pub fn color_near(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

/// Bildschirmfoto. Was über den Bildschirm hinausragt, wird abgeschnitten, ganz daneben ist None.
pub fn capture(a: Area) -> Option<Frame> {
    let v = crate::input::virtual_screen();
    let cut = |from: i32, len: i32, own: i32, max: i32| {
        let end = own as i64 + max.max(0) as i64;
        let p = (from as i64).clamp(own as i64, end);
        (p as i32, ((from as i64 + len as i64).clamp(own as i64, end) - p) as i32)
    };
    let ((x, w), (y, h)) = (cut(a.x, a.w, v.x, v.w), cut(a.y, a.h, v.y, v.h));
    if w <= 0 || h <= 0 {
        return None;
    }
    let a = Area { x, y, w, h };
    let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
    if unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_invalid() {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: a.w,
            biHeight: -a.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, None, 0);
        let mut out = None;
        if let Ok(bmp) = bmp {
            let old = SelectObject(mem, bmp);
            if BitBlt(mem, 0, 0, a.w, a.h, screen, a.x, a.y, SRCCOPY).is_ok() {
                let _ = GdiFlush();
                let n = a.w as usize * a.h as usize * 4;
                let px = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                out = Some(Frame { x: a.x, y: a.y, w: a.w as usize, h: a.h as usize, px });
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bmp);
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

#[derive(Clone)]
struct Gray {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// Anteile von B, G und R am Grauwert, zusammen 256.
type Mix = [u32; 3];
const LUMA: Mix = [29, 150, 77];

impl Gray {
    fn of(f: &Frame, m: Mix) -> Gray {
        let px = f
            .px
            .chunks_exact(4)
            .map(|p| ((p[0] as u32 * m[0] + p[1] as u32 * m[1] + p[2] as u32 * m[2]) >> 8) as u8)
            .collect();
        Gray { w: f.w, h: f.h, px }
    }
    fn half(&self) -> Gray {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let a = &self.px[y * 2 * self.w..][..w * 2];
            let b = &self.px[(y * 2 + 1) * self.w..][..w * 2];
            px.extend(
                a.chunks_exact(2)
                    .zip(b.chunks_exact(2))
                    .map(|(p, q)| ((p[0] as u16 + p[1] as u16 + q[0] as u16 + q[1] as u16 + 2) >> 2) as u8),
            );
        }
        Gray { w, h, px }
    }

    fn cut(&self, dx: usize, dy: usize) -> Gray {
        let (w, h) = (self.w - dx, self.h - dy);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            px.extend_from_slice(&self.px[(y + dy) * self.w + dx..][..w]);
        }
        Gray { w, h, px }
    }
}

/// Schablone einer Stufe mit vorberechneten Summen.
#[derive(Clone)]
struct Pat {
    g: Gray,
    sum: f64,
    /// Wurzel aus der Summe der quadrierten Abweichungen.
    norm: f64,
}

impl Pat {
    fn new(g: Gray) -> Pat {
        let n = (g.px.len() as f64).max(1.0);
        let sum: f64 = g.px.iter().map(|&v| v as f64).sum();
        let sq: f64 = g.px.iter().map(|&v| (v as f64) * (v as f64)).sum();
        Pat { g, sum, norm: (sq - sum * sum / n).max(0.0).sqrt() }
    }

    /// Streuung der Helligkeit.
    fn spread(&self) -> f64 {
        self.norm / (self.g.px.len() as f64).max(1.0).sqrt()
    }
}
#[inline(always)]
fn dot_impl(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b).map(|(&x, &y)| (x as i16 as i32 * y as i16 as i32) as u32).sum()
}

#[target_feature(enable = "avx2")]
unsafe fn dot_avx2(a: &[u8], b: &[u8]) -> u32 {
    dot_impl(a, b)
}

type Dot = fn(&[u8], &[u8]) -> u32;

fn dot_fn() -> Dot {
    if std::is_x86_feature_detected!("avx2") {
        |a, b| unsafe { dot_avx2(a, b) }
    } else {
        dot_impl
    }
}

fn cross(i: &Gray, p: &Gray, x: usize, y: usize, dot: Dot) -> f64 {
    let mut s = 0u64;
    for r in 0..p.h {
        s += dot(&i.px[(y + r) * i.w + x..][..p.w], &p.px[r * p.w..][..p.w]) as u64;
    }
    s as f64
}

/// Korrelation an einer einzelnen Stelle, ohne Hilfstabellen.
fn zncc_at(i: &Gray, p: &Pat, x: usize, y: usize, dot: Dot) -> f32 {
    let (mut s, mut q) = (0u64, 0u64);
    for r in 0..p.g.h {
        for &v in &i.px[(y + r) * i.w + x..][..p.g.w] {
            s += v as u64;
            q += (v as u64) * (v as u64);
        }
    }
    score(cross(i, &p.g, x, y, dot), s as f64, q as f64, p)
}

fn score(cross: f64, s: f64, q: f64, p: &Pat) -> f32 {
    let n = p.g.px.len() as f64;
    let var = (q - s * s / n).max(0.0).sqrt();
    if var < 1e-6 || p.norm < 1e-6 {
        return 0.0;
    }
    ((cross - s * p.sum / n) / (var * p.norm)) as f32
}

pub struct Template {
    px: Frame,
    levels: Vec<Pat>,
    mix: Mix,
    /// Praktisch einfarbig: hier zählt nur die Farbe.
    flat: bool,
    /// Größe des Fensters bei der Aufnahme.
    pub made: Option<(i32, i32)>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Linke obere Ecke in Bildschirmkoordinaten.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub score: f32,
}

impl Hit {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

impl Template {
    pub fn new(f: Frame) -> Template {
        // Unstimmige Daten werden zur leeren Vorlage, die nie etwas findet.
        let f = if f.sound() { f } else { Frame { x: 0, y: 0, w: 0, h: 0, px: vec![] } };
        // Gleich helle Farben (Rot auf Grün) verschwinden im Grauwert, dann zählt der deutlichste Kanal.
        let mut mix = LUMA;
        let mut first = Pat::new(Gray::of(&f, LUMA));
        let mut most = first.spread() * 3.0;
        for m in [[256, 0, 0], [0, 256, 0], [0, 0, 256]] {
            let p = Pat::new(Gray::of(&f, m));
            if p.spread() > most {
                most = p.spread();
                (mix, first) = (m, p);
            }
        }
        let flat = first.spread() < 2.5;
        let mut levels = vec![first];
        while levels.len() < 4 {
            let l = &levels[levels.len() - 1].g;
            if l.w.min(l.h) < 18 {
                break;
            }
            let h = l.half();
            levels.push(Pat::new(h));
        }
        Template { px: f, levels, mix, flat, made: None }
    }

    pub fn width(&self) -> usize {
        self.px.w
    }

    /// Dieselbe Vorlage in anderer Größe, None wenn nichts Sinnvolles übrig bleibt.
    pub fn scaled(&self, k: f32) -> Option<Template> {
        let size = |n: usize| (n as f32 * k).round() as usize;
        let (w, h) = (size(self.px.w), size(self.px.h));
        (self.px.sound() && w >= 6 && h >= 6 && w <= 8000 && h <= 8000).then(|| Template::new(self.px.resized(w, h)))
    }
    pub fn load(path: &Path) -> std::io::Result<Template> {
        let (f, made) = Frame::read_png(path)?;
        Ok(Template { made, ..Template::new(f) })
    }

    /// Farbähnlichkeit 0..1 in voller Auflösung.
    fn color(&self, f: &Frame, x: usize, y: usize) -> f32 {
        let mut d = 0u64;
        for r in 0..self.px.h {
            let a = &f.px[((y + r) * f.w + x) * 4..][..self.px.w * 4];
            let b = &self.px.px[r * self.px.w * 4..][..self.px.w * 4];
            for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
                d += p[0].abs_diff(q[0]).max(p[1].abs_diff(q[1])).max(p[2].abs_diff(q[2])) as u64;
            }
        }
        let mean = d as f32 / (self.px.w * self.px.h) as f32;
        (1.0 - mean / 60.0).max(0.0)
    }
}

/// (Güte, x, y) relativ zum Ausschnitt.
type Cand = (f32, i32, i32);

/// Vollständige Ordnung, damit das Ergebnis nie von der Verteilung auf die Kerne abhängt.
fn order(a: &Cand, b: &Cand) -> std::cmp::Ordering {
    b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)).then(a.1.cmp(&b.1))
}

/// So viele Kandidaten bleiben je Suchlauf höchstens übrig.
const KEEP: usize = 8192;
/// Mehr Treffer sind nie sinnvoll (z. B. ein weißer Punkt auf weißer Fläche).
const MAX_HITS: usize = 500;
/// Rechenaufwand je Verfeinerungsstufe in Bildpunkten.
const BUDGET: usize = 60_000_000;

fn shrink(c: &mut Vec<Cand>) {
    if c.len() > KEEP {
        c.select_nth_unstable_by(KEEP, order);
        c.truncate(KEEP);
    }
}

/// Alle Fundstellen ohne Überlappung in fester Reihenfolge, noch ohne Mindestgüte.
fn search(f: &Frame, t: &Template) -> Vec<Hit> {
    let (tw, th) = (t.px.w, t.px.h);
    if !f.sound() || !t.px.sound() || tw > f.w || th > f.h {
        return vec![];
    }
    let mut c = if t.flat {
        search_flat(f, t)
    } else if t.levels.len() == 1 {
        search_small(f, t)
    } else {
        search_large(f, t)
    };
    // Bei Überlappung gewinnt der genauere Treffer.
    c.sort_unstable_by(order);
    let mut out: Vec<Cand> = vec![];
    for k in c {
        if out.len() >= MAX_HITS {
            break;
        }
        if out.iter().all(|o| (o.1 - k.1).unsigned_abs() as usize >= tw || (o.2 - k.2).unsigned_abs() as usize >= th) {
            out.push(k);
        }
    }
    out.sort_by_key(|k| (-(k.0 * 100.0).round() as i32, k.2, k.1));
    out.into_iter()
        .map(|(score, x, y)| Hit { x: f.x + x, y: f.y + y, w: tw as i32, h: th as i32, score })
        .collect()
}

/// Kleine Vorlagen: jede Stelle in voller Auflösung samt Farbe bewerten.
fn search_small(f: &Frame, t: &Template) -> Vec<Cand> {
    let img = Gray::of(f, t.mix);
    let color = |s: f32, x: usize, y: usize| 0.5 * s + 0.5 * t.color(f, x, y);
    scan(&img, &Sums::new(&img), &t.levels[0], dot_fn(), half_tile(t), &color)
}

/// In einem Feld dieser Größe überlappen sich alle Fundstellen, eine davon reicht.
fn half_tile(t: &Template) -> (usize, usize) {
    ((t.px.w / 2).max(1), (t.px.h / 2).max(1))
}

fn search_large(f: &Frame, t: &Template) -> Vec<Cand> {
    let (tw, th) = (t.px.w, t.px.h);
    let dot = dot_fn();
    let top = t.levels.len() - 1;
    let mut img = vec![Gray::of(f, t.mix)];
    for _ in 0..top {
        let h = img[img.len() - 1].half();
        img.push(h);
    }

    // Auf der groben Stufe liegt das Raster selten passend, deshalb mehrere Versätze probieren.
    let step = 1usize << top;
    let mut cands: Vec<Cand> = vec![];
    let sums = Sums::new(&img[top]);
    for (px, py) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let (dx, dy) = (px * step / 2, py * step / 2);
        let mut g = t.levels[0].g.cut(dx, dy);
        for _ in 0..top {
            g = g.half();
        }
        for (s, x, y) in scan(&img[top], &sums, &Pat::new(g), dot, (1, 1), &|s, _, _| s) {
            cands.push((s, x * step as i32 - dx as i32, y * step as i32 - dy as i32));
        }
    }
    cands.sort_unstable_by(order);
    // Die Kandidaten liegen auf einem Raster von step/2. Jeder belegt zwei Felder rundum.
    let unit = (step / 2) as i32;
    let grid = f.w / unit as usize + 8;
    let mut taken = vec![false; grid * (f.h / unit as usize + 8)];
    let mut picked: Vec<Cand> = vec![];
    for c in cands {
        let (gx, gy) = ((c.1 / unit + 3) as usize, (c.2 / unit + 3) as usize);
        if taken[gy * grid + gx] {
            continue;
        }
        for y in gy - 2..=gy + 2 {
            taken[y * grid + gx - 2..=y * grid + gx + 2].fill(true);
        }
        picked.push(c);
    }

    for l in (0..top).rev() {
        let s = 1i32 << l;
        let (i, p) = (&img[l], &t.levels[l]);
        picked.truncate((BUDGET / (25 * p.g.px.len())).clamp(if l == 0 { 12 } else { 24 }, 600));
        let (mx, my) = ((i.w - p.g.w) as i32, (i.h - p.g.h) as i32);
        for c in picked.iter_mut() {
            let (cx, cy) = ((c.1 + s / 2).div_euclid(s), (c.2 + s / 2).div_euclid(s));
            let mut b = (-1.0f32, c.1, c.2);
            for y in (cy - 2).max(0)..=(cy + 2).min(my) {
                for x in (cx - 2).max(0)..=(cx + 2).min(mx) {
                    let v = zncc_at(i, p, x as usize, y as usize, dot);
                    if v > b.0 {
                        b = (v, x * s, y * s);
                    }
                }
            }
            *c = b;
        }
        picked.sort_unstable_by(order);
        picked.dedup_by_key(|c| (c.1, c.2));
    }

    picked
        .into_iter()
        .filter(|c| c.0 > 0.0 && c.1 >= 0 && c.2 >= 0 && c.1 as usize + tw <= f.w && c.2 as usize + th <= f.h)
        .map(|(s, x, y)| (0.5 * s + 0.5 * t.color(f, x as usize, y as usize), x, y))
        .collect()
}

/// Einfarbige Vorlage: mittlere Farbabweichung jeder Stelle über eine Summentabelle.
fn search_flat(f: &Frame, t: &Template) -> Vec<Cand> {
    let (tw, th, w) = (t.px.w, t.px.h, f.w + 1);
    let n = (tw * th) as u64;
    let mut mean = [0u64; 3];
    for p in t.px.px.chunks_exact(4) {
        (0..3).for_each(|i| mean[i] += p[i] as u64);
    }
    let mean = mean.map(|s| ((s + n / 2) / n) as u8);
    // Überlauf ist harmlos, gebraucht werden nur Differenzen.
    let mut sum = vec![0u32; w * (f.h + 1)];
    for y in 0..f.h {
        let mut row = 0u32;
        for (x, p) in f.px[y * f.w * 4..][..f.w * 4].chunks_exact(4).enumerate() {
            let d = p[0].abs_diff(mean[0]).max(p[1].abs_diff(mean[1])).max(p[2].abs_diff(mean[2]));
            row = row.wrapping_add(d as u32);
            sum[(y + 1) * w + x + 1] = sum[y * w + x + 1].wrapping_add(row);
        }
    }
    let (cols, rows) = (f.w - tw + 1, f.h - th + 1);
    let (cw, ch) = half_tile(t);
    // Größte Abweichungssumme, bei der noch eine Güte über 0.4 herauskommt.
    let limit = (n * 36).min(u32::MAX as u64) as u32;
    let mut out: Vec<Cand> = vec![];
    for y0 in (0..rows).step_by(ch) {
        let mut best: Vec<(u32, usize, usize)> = vec![(u32::MAX, 0, 0); cols.div_ceil(cw)];
        for y in y0..(y0 + ch).min(rows) {
            let (a, b) = (&sum[y * w..][..w], &sum[(y + th) * w..][..w]);
            for x in 0..cols {
                let d = b[x + tw].wrapping_sub(b[x]).wrapping_sub(a[x + tw]).wrapping_add(a[x]);
                if d < limit && d < best[x / cw].0 {
                    best[x / cw] = (d, x, y);
                }
            }
        }
        out.extend(best.iter().filter(|b| b.0 < limit).map(|b| (1.0 - b.0 as f32 / n as f32 / 60.0, b.1 as i32, b.2 as i32)));
        if out.len() > 4 * KEEP {
            shrink(&mut out);
        }
    }
    shrink(&mut out);
    for c in out.iter_mut() {
        c.0 = t.color(f, c.1 as usize, c.2 as usize);
    }
    out
}

/// Beste Fundstelle, unabhängig von der Mindestgenauigkeit. None, wenn nichts auch nur ähnlich ist.
pub fn best(f: &Frame, t: &Template) -> Option<Hit> {
    search(f, t).into_iter().next()
}

pub fn find(f: &Frame, t: &Template, accuracy: f32) -> Option<Hit> {
    find_all(f, t, accuracy).into_iter().next()
}

/// Alle Treffer ohne Überlappung: beste Güte zuerst (auf 0.01 gerundet), dann von oben nach unten,
/// dann von links nach rechts.
pub fn find_all(f: &Frame, t: &Template, accuracy: f32) -> Vec<Hit> {
    let mut hits = search(f, t);
    hits.retain(|h| h.score >= accuracy.min(0.995));
    hits
}

/// Wie `find_all`, ohne Treffer aber mit der ähnlichsten Stelle.
pub fn find_or_best(f: &Frame, t: &Template, accuracy: f32) -> (Vec<Hit>, Option<Hit>) {
    let mut hits = search(f, t);
    let best = hits.first().copied();
    hits.retain(|h| h.score >= accuracy.min(0.995));
    let none = hits.is_empty();
    (hits, best.filter(|_| none))
}

/// Summentabellen für Mittelwert und Streuung in konstanter Zeit.
struct Sums {
    w: usize,
    s: Vec<u32>,
    q: Vec<u64>,
}

impl Sums {
    fn new(g: &Gray) -> Sums {
        let w = g.w + 1;
        let mut s = vec![0u32; w * (g.h + 1)];
        let mut q = vec![0u64; w * (g.h + 1)];
        for y in 0..g.h {
            let (mut a, mut b) = (0u32, 0u64);
            for x in 0..g.w {
                let v = g.px[y * g.w + x] as u32;
                a = a.wrapping_add(v);
                b += (v * v) as u64;
                s[(y + 1) * w + x + 1] = s[y * w + x + 1].wrapping_add(a);
                q[(y + 1) * w + x + 1] = q[y * w + x + 1] + b;
            }
        }
        Sums { w, s, q }
    }
    #[inline(always)]
    fn get(&self, x: usize, y: usize, w: usize, h: usize) -> (f64, f64) {
        let (a, b) = (y * self.w + x, (y + h) * self.w + x);
        let s = self.s[b + w].wrapping_sub(self.s[b]).wrapping_sub(self.s[a + w]).wrapping_add(self.s[a]);
        let q = self.q[b + w] - self.q[b] + self.q[a] - self.q[a + w];
        (s as f64, q as f64)
    }
}

/// Alle vielversprechenden Stellen einer Stufe, auf mehrere Kerne verteilt. `rate` macht aus der
/// Korrelation die endgültige Güte, aus jedem Feld der Größe `tile` kommt nur die beste Stelle.
fn scan(i: &Gray, sums: &Sums, p: &Pat, dot: Dot, tile: (usize, usize), rate: &(dyn Fn(f32, usize, usize) -> f32 + Sync)) -> Vec<Cand> {
    if p.g.w > i.w || p.g.h > i.h || p.g.w == 0 || p.g.h == 0 {
        return vec![];
    }
    let rows = i.h - p.g.h + 1;
    let cols = i.w - p.g.w + 1;
    let n = p.g.px.len() as f64;
    // Ein Helfer lohnt sich erst ab etwa einer Viertelmillisekunde eigener Arbeit.
    let helpers = (rows * cols / 1000 * p.g.px.len() / 1000).min(crew::limit() - 1).min(rows - 1);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out: Vec<Cand> = vec![];
        let mut best: Vec<Cand> = vec![];
        loop {
            let y0 = next.fetch_add(tile.1, Ordering::Relaxed);
            if y0 >= rows {
                break;
            }
            best.clear();
            best.resize(cols.div_ceil(tile.0), (0.0, 0, 0));
            for y in y0..(y0 + tile.1).min(rows) {
                for x in 0..cols {
                    let (s, q) = sums.get(x, y, p.g.w, p.g.h);
                    let var = (q - s * s / n).max(0.0).sqrt();
                    // Viel ruhiger oder unruhiger als die Schablone: kann nicht passen.
                    if var < p.norm * 0.35 || var > p.norm * 2.8 {
                        continue;
                    }
                    let v = score(cross(i, &p.g, x, y, dot), s, q, p);
                    if v > 0.4 {
                        let v = rate(v, x, y);
                        let b = &mut best[x / tile.0];
                        if v > b.0 {
                            *b = (v, x as i32, y as i32);
                        }
                    }
                }
            }
            out.extend(best.iter().filter(|b| b.0 > 0.0));
            if out.len() > 4 * KEEP {
                shrink(&mut out);
            }
        }
        shrink(&mut out);
        out
    };
    let all = Mutex::new(vec![]);
    crew::share(helpers, &|| {
        let found = work();
        all.lock().unwrap_or_else(|e| e.into_inner()).extend(found);
    });
    let mut all = all.into_inner().unwrap_or_else(|e| e.into_inner());
    shrink(&mut all);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// Künstlicher Desktop: Flächen, Rahmen und textartiges Muster.
    fn desktop(rng: &mut Rng, w: usize, h: usize) -> Frame {
        let mut f = Frame { x: -100, y: 50, w, h, px: vec![40; w * h * 4] };
        let mut rect = |x: usize, y: usize, rw: usize, rh: usize, c: [u8; 3]| {
            for yy in y..(y + rh).min(h) {
                for xx in x..(x + rw).min(w) {
                    f.px[(yy * w + xx) * 4..][..3].copy_from_slice(&c);
                }
            }
        };
        for _ in 0..80 {
            let c = [rng.next(256) as u8, rng.next(256) as u8, rng.next(256) as u8];
            let (x, y, a, b) = (rng.next(w), rng.next(h), 30 + rng.next(300), 20 + rng.next(120));
            rect(x, y, a, b, c);
        }
        for _ in 0..1200 {
            let (x, y) = (rng.next(w), rng.next(h));
            let c = rng.next(256) as u8;
            for i in 0..12 {
                if rng.next(3) > 0 {
                    rect(x + i * 4, y + rng.next(5), 2, 3 + rng.next(8), [c, c, c]);
                }
            }
        }
        f
    }

    #[test]
    fn finds_every_position_and_size() {
        let mut rng = Rng(0x1234_5678_9abc);
        let f = desktop(&mut rng, 1280, 720);
        let mut tried = 0;
        for n in 0..60 {
            let (w, h) = match n % 4 {
                0 => (14 + rng.next(10), 14 + rng.next(10)),
                1 => (30 + rng.next(40), 20 + rng.next(20)),
                2 => (80 + rng.next(120), 40 + rng.next(60)),
                _ => (200 + rng.next(200), 150 + rng.next(150)),
            };
            let (x, y) = (rng.next(1280 - w) as i32 - 100, rng.next(720 - h) as i32 + 50);
            let t = Template::new(f.crop(Area { x, y, w: w as i32, h: h as i32 }).unwrap());
            if t.flat {
                continue;
            }
            tried += 1;
            let hit = find(&f, &t, 0.95).unwrap_or_else(|| panic!("nicht gefunden: {w}x{h} bei {x},{y}, beste {:?}", best(&f, &t)));
            assert!(hit.score > 0.99, "{hit:?}");
            // Bei echten Doppelgängern ist eine andere Stelle in Ordnung, aber nur mit identischen Pixeln.
            if (hit.x, hit.y) != (x, y) {
                let twin = f.crop(Area { x: hit.x, y: hit.y, w: hit.w, h: hit.h }).unwrap();
                assert!(twin.px == t.px.px, "falsche Stelle {hit:?} statt {x},{y}");
            }
        }
        assert!(tried > 40, "nur {tried} brauchbare Fälle");
    }

    #[test]
    fn tolerates_noise_and_rejects_missing() {
        let mut rng = Rng(77);
        let f = desktop(&mut rng, 1280, 720);
        let mut other = Rng(4242);
        let g = desktop(&mut other, 1280, 720);
        let area = Area { x: 200, y: 300, w: 90, h: 60 };
        let t = Template::new(f.crop(area).unwrap());
        let mut noisy = f.clone();
        for v in noisy.px.iter_mut() {
            *v = v.saturating_add(rng.next(9) as u8);
        }
        let hit = find(&noisy, &t, 0.9).expect("mit Rauschen");
        assert_eq!((hit.x, hit.y), (200, 300));
        assert!(find(&g, &t, 0.85).is_none(), "{:?}", best(&g, &t));
    }

    #[test]
    fn color_matters() {
        // Gleiche Form, andere Farbe (z. B. ausgegrauter Knopf) darf nicht zählen.
        let mut rng = Rng(5);
        let mut f = desktop(&mut rng, 600, 400);
        for p in f.px.chunks_exact_mut(4) {
            p[2] = p[2] / 2 + 120;
            p[0] /= 4;
        }
        let t = Template::new(f.crop(Area { x: 100, y: 150, w: 80, h: 50 }).unwrap());
        let mut gray = f.clone();
        for p in gray.px.chunks_exact_mut(4) {
            let v = ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8;
            p[..3].copy_from_slice(&[v, v, v]);
        }
        assert!(find(&f, &t, 0.95).is_some());
        assert!(find(&gray, &t, 0.85).is_none(), "{:?}", best(&gray, &t));
    }

    #[test]
    fn full_desktop_speed() {
        let mut rng = Rng(9);
        let f = desktop(&mut rng, 3840, 1080);
        for (w, h) in [(16, 16), (40, 40), (120, 48), (400, 300)] {
            let t = Template::new(f.crop(Area { x: 1500, y: 500, w, h }).unwrap());
            let t0 = std::time::Instant::now();
            let r = best(&f, &t);
            println!("{w}x{h}: {:?} {:?}", t0.elapsed(), r.map(|r| r.score));
        }
    }

    /// Kleines Symbol mit Rand, Muster aus dem Startwert.
    fn icon(seed: u64, w: usize, h: usize) -> Frame {
        let mut r = Rng(seed);
        let mut f = Frame { x: 0, y: 0, w, h, px: vec![255; w * h * 4] };
        for y in 0..h {
            for x in 0..w {
                let c = if x < 2 || y < 2 { [90, 60, 30] } else { [r.next(256) as u8, r.next(256) as u8, r.next(256) as u8] };
                f.px[(y * w + x) * 4..][..3].copy_from_slice(&c);
            }
        }
        f
    }
    fn paste(f: &mut Frame, i: &Frame, x: i32, y: i32) {
        for r in 0..i.h {
            let at = (((y - f.y) as usize + r) * f.w + (x - f.x) as usize) * 4;
            f.px[at..][..i.w * 4].copy_from_slice(&i.px[r * i.w * 4..][..i.w * 4]);
        }
    }
    fn places(h: &[Hit]) -> Vec<(i32, i32)> {
        h.iter().map(|h| (h.x, h.y)).collect()
    }

    #[test]
    fn finds_all_identical_in_fixed_order() {
        // Winzig (volle Auflösung), mittel und groß (über mehrere Stufen), an krummen Stellen.
        for (n, (w, h)) in [(12, 12), (24, 24), (47, 33), (90, 80)].into_iter().enumerate() {
            let mut rng = Rng(31 + n as u64);
            let mut f = desktop(&mut rng, 1280, 720);
            let sym = icon(99, w, h);
            let mut want = vec![];
            for i in 0..30 {
                let p = (-100 + (i % 6) * 200 + rng.next(60) as i32, 50 + (i / 6) * 140 + rng.next(50) as i32);
                paste(&mut f, &sym, p.0, p.1);
                want.push(p);
            }
            want.sort_by_key(|p| (p.1, p.0));
            let t = Template::new(sym);
            let hits = find_all(&f, &t, 0.95);
            assert_eq!(places(&hits), want, "{w}x{h}");
            assert_eq!(find(&f, &t, 0.95), hits.first().copied());
            assert_eq!(best(&f, &t), hits.first().copied());
            assert_eq!(find_all(&f, &t, 0.95), hits, "zweiter Lauf");
        }
    }

    #[test]
    fn better_match_comes_first_and_neighbours_do_not_overlap() {
        let mut rng = Rng(8);
        let mut f = desktop(&mut rng, 800, 600);
        let sym = icon(5, 40, 40);
        let mut faded = sym.clone();
        for v in faded.px.iter_mut() {
            *v = v.saturating_sub(12);
        }
        paste(&mut f, &faded, 0, 60);
        // Direkt aneinander ist noch keine Überlappung.
        paste(&mut f, &sym, 100, 300);
        paste(&mut f, &sym, 140, 300);
        let hits = find_all(&f, &Template::new(sym), 0.8);
        assert_eq!(places(&hits), [(100, 300), (140, 300), (0, 60)]);
        assert!(hits[2].score < 0.95, "{hits:?}");
    }

    #[test]
    fn odd_templates_never_panic() {
        let mut rng = Rng(3);
        let f = desktop(&mut rng, 320, 200);
        let solid = |w: usize, h: usize, c: u8| Frame { x: 0, y: 0, w, h, px: vec![c; w * h * 4] };
        let sizes = [(0, 0), (0, 5), (1, 1), (1, 2), (2, 1), (3, 40), (40, 3), (17, 17), (18, 18), (72, 72), (320, 200), (321, 5), (5, 201), (900, 900)];
        for (w, h) in sizes {
            for tpl in [solid(w, h, 40), solid(w, h, 255), icon(4, w, h)] {
                let t = Template::new(tpl);
                for t in [t.scaled(0.8), t.scaled(1.25), Some(t)].iter().flatten() {
                    for frame in [&f, &solid(1, 1, 40), &solid(0, 0, 0), &solid(320, 200, 40)] {
                        let all = find_all(frame, t, 0.5);
                        assert!(all.len() <= MAX_HITS);
                        assert!(all.iter().all(|h| h.x >= frame.x && h.y >= frame.y), "{all:?}");
                        let _ = (find(frame, t, 0.0), best(frame, t), find_all(frame, t, f32::NAN));
                    }
                }
            }
        }
        // Unpassende Daten zählen als nicht gefunden.
        let broken = Frame { x: 0, y: 0, w: 50, h: 50, px: vec![0; 7] };
        assert!(find_all(&broken, &Template::new(icon(1, 5, 5)), 0.5).is_empty());
        assert!(find_all(&f, &Template::new(broken), 0.5).is_empty());
    }

    #[test]
    fn tiny_and_flat_templates_find_the_right_place() {
        let mut f = Frame { x: 0, y: 0, w: 400, h: 300, px: vec![40; 400 * 300 * 4] };
        let red = |w: usize, h: usize| Frame { x: 0, y: 0, w, h, px: [20, 30, 230, 255].repeat(w * h) };
        for (x, y) in [(300, 20), (17, 20), (201, 133)] {
            paste(&mut f, &red(15, 11), x, y);
        }
        let hits = find_all(&f, &Template::new(red(15, 11)), 0.9);
        assert_eq!(places(&hits), [(17, 20), (300, 20), (201, 133)]);
        paste(&mut f, &icon(2, 3, 40), 77, 200);
        assert_eq!(find(&f, &Template::new(icon(2, 3, 40)), 0.95).map(|h| (h.x, h.y)), Some((77, 200)));
        f.px[(250 * 400 + 390) * 4..][..3].copy_from_slice(&[200, 10, 90]);
        let dot = f.crop(Area { x: 390, y: 250, w: 1, h: 1 }).unwrap();
        assert_eq!(places(&find_all(&f, &Template::new(dot), 0.95)), [(390, 250)]);
    }

    #[test]
    fn equal_brightness_is_not_flat() {
        // Rot und Grün gleicher Helligkeit: im Grauwert unsichtbar, in den Farbkanälen klar.
        let mut rng = Rng(12);
        let mut px = vec![];
        for _ in 0..200 * 150 {
            px.extend(if rng.next(2) == 0 { [0, 0, 195, 255] } else { [0, 100, 0, 255] });
        }
        let f = Frame { x: 0, y: 0, w: 200, h: 150, px };
        let t = Template::new(f.crop(Area { x: 61, y: 47, w: 30, h: 30 }).unwrap());
        assert!(!t.flat);
        assert_eq!(places(&find_all(&f, &t, 0.95)), [(61, 47)]);
    }

    #[test]
    fn other_sizes_match_after_scaling() {
        let mut rng = Rng(21);
        // Weiche Formen wie in einer Oberfläche, kein reines Rauschen.
        let big = desktop(&mut rng, 1280, 720).crop(Area { x: 300, y: 300, w: 200, h: 160 }).unwrap();
        let base = big.resized(100, 80);
        for k in [0.8f32, 0.9, 1.1, 1.25] {
            let mut f = desktop(&mut Rng(77), 640, 480);
            let shown = big.resized((100.0 * k) as usize, (80.0 * k) as usize);
            paste(&mut f, &shown, 100, 200);
            let t = Template::new(base.clone());
            let hit = find(&f, &t.scaled(k).unwrap(), 0.85).unwrap_or_else(|| panic!("Größe {k}"));
            assert!((hit.x - 100).abs() <= 1 && (hit.y - 200).abs() <= 1, "{hit:?}");
        }
        assert!(Template::new(icon(1, 6, 6)).scaled(0.8).is_none());
    }

    #[test]
    fn colors_and_black_frames() {
        let mut f = Frame { x: -10, y: 5, w: 4, h: 3, px: vec![0; 48] };
        assert!(f.is_black());
        f.px[(4 + 1) * 4..][..3].copy_from_slice(&[10, 20, 90]);
        assert!(!f.is_black());
        assert_eq!(f.rgb(-9, 6), Some([90, 20, 10]));
        assert_eq!((f.rgb(-11, 6), f.rgb(-6, 6), f.rgb(-9, 8), f.rgb(i32::MIN, i32::MAX)), (None, None, None, None));
        assert_eq!(f.mean3(-9, 6), Some([10, 2, 1]));
        assert_eq!(f.mean3(-10, 5), Some([23, 5, 3]));
        assert_eq!(f.mean3(-11, 5), None);
        assert!(color_near([10, 20, 30], [15, 15, 30], 5) && !color_near([10, 20, 30], [16, 20, 30], 5));
        assert!(!Frame { x: 0, y: 0, w: 0, h: 0, px: vec![] }.is_black());
        assert!(f.crop(Area { x: i32::MAX, y: 5, w: i32::MAX, h: 1 }).is_none());
        assert!(capture(Area { x: i32::MAX - 1, y: i32::MIN, w: 3, h: 3 }).is_none());
    }

    #[test]
    fn many_and_flat_speed() {
        let mut rng = Rng(9);
        let mut f = desktop(&mut rng, 3840, 1080);
        let sym = icon(7, 48, 48);
        for i in 0..30 {
            paste(&mut f, &sym, 100 + i * 100, 200);
        }
        let white = Frame { x: 0, y: 0, w: 3840, h: 1080, px: vec![250; 3840 * 1080 * 4] };
        for (name, f, t) in [
            ("30 Symbole", &f, Template::new(sym)),
            ("fast weiß auf weiß", &white, Template::new(Frame { x: 0, y: 0, w: 40, h: 40, px: vec![245; 6400] })),
            ("ein Punkt auf weiß", &white, Template::new(Frame { x: 0, y: 0, w: 1, h: 1, px: vec![250; 4] })),
        ] {
            let t0 = std::time::Instant::now();
            let n = find_all(f, &t, 0.9).len();
            println!("{name}: {:?}, {n} Treffer", t0.elapsed());
        }
    }

    /// Eigener Prozess, damit andere Tests die Zählung nicht stören. Kurz, weil jedes Bildschirmfoto
    /// auf den Bildtakt wartet. Die vollen 3000 Durchläufe: `cargo test endurance_run -- --ignored`
    #[test]
    fn endurance_without_leaks() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "vision::tests::endurance_run", "--ignored", "--nocapture"])
            .env("LAZYLOOP_TEST_LAPS", "200")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{text}");
        assert!(out.status.success() && text.contains("1 passed"), "{}", String::from_utf8_lossy(&out.stderr));
    }
    #[test]
    #[ignore = "dauert fast eine Minute, endurance_without_leaks startet eine kurze Fassung"]
    fn endurance_run() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
        #[link(name = "kernel32")]
        extern "system" {
            fn K32GetProcessMemoryInfo(p: *mut std::ffi::c_void, c: *mut usize, cb: u32) -> i32;
        }
        let gdi = || unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        let memory = || unsafe {
            // PROCESS_MEMORY_COUNTERS_EX, das letzte Feld ist der private Speicher.
            let mut c = [0usize; 10];
            assert_ne!(K32GetProcessMemoryInfo(GetCurrentProcess().0, c.as_mut_ptr(), 80), 0);
            c[9]
        };
        let t = Template::new(icon(1, 20, 20));
        let laps = |n: usize| {
            for _ in 0..n {
                if let Some(f) = capture(Area { x: 0, y: 0, w: 64, h: 64 }) {
                    let _ = find_all(&f, &t, 0.9);
                }
            }
        };
        let n = std::env::var("LAZYLOOP_TEST_LAPS").ok().and_then(|s| s.parse().ok()).unwrap_or(3000);
        let t0 = std::time::Instant::now();
        laps(40);
        let start = (gdi(), memory());
        laps(n);
        let end = (gdi(), memory());
        println!("GDI {} -> {}, Speicher {} -> {} KB, {:?}", start.0, end.0, start.1 / 1024, end.1 / 1024, t0.elapsed());
        assert!(end.0 <= start.0, "GDI-Objekte wachsen: {start:?} -> {end:?}");
        assert!(end.1 < start.1 + 1024 * 1024, "Speicher wächst: {start:?} -> {end:?}");
    }
}