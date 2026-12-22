//! Programmsymbol: Schleife mit Pfeil um einen Aufnahmepunkt.

use crate::gfx::{Gfx, C, R};
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    /// Für exe, Fenster und Taskleiste.
    App,
    /// Infobereich: Ruhe, Aufnahme, Wiedergabe. Unterscheiden sich in Grundfarbe und Mitte.
    Idle,
    Record,
    Play,
}

impl Sign {
    /// Grund oben und unten.
    fn ground(self) -> (C, C) {
        let (a, b) = match self {
            Sign::App | Sign::Idle => (0x4C5BE0, 0x23267A),
            Sign::Record => (0xFF6A5E, 0xC81E2C),
            Sign::Play => (0x3CCB72, 0x137A45),
        };
        (C::hex(a), C::hex(b))
    }
}

/// Maße in Pixeln: Rand, Eckenradius (0 = stetig gekrümmt), Schleife, Strich, Pfeil halb breit und lang, Punkt.
fn plan(size: u32) -> [f32; 7] {
    let s = size as f32;
    match size {
        // Kleine Größen liegen auf dem Pixelraster und haben kräftigere Striche.
        0..=17 => [0.0, 4.0, 4.7, 1.7, 2.6, 3.0, 1.9],
        18..=21 => [0.0, 5.0, 5.9, 2.0, 3.1, 3.6, 2.4],
        22..=27 => [0.0, 6.0, 7.1, 2.3, 3.6, 4.2, 2.9],
        28..=35 => [1.0, 7.5, 9.0, 2.7, 4.2, 4.9, 3.7],
        36..=43 => [1.0, 9.5, 11.2, 3.2, 5.0, 5.8, 4.6],
        _ => [s * 0.03, 0.0, s * 0.275, s * 0.066, s * 0.100, s * 0.120, s * 0.112],
    }
}

fn draw(g: &mut Gfx, size: u32, sign: Sign) {
    let (s, c) = (size as f32, size as f32 / 2.0);
    let [pad, corner, rad, width, wide, long, dot] = plan(size);
    let r = R::new(0.0, 0.0, s, s).inset(pad);
    let (top, bottom) = sign.ground();
    if corner > 0.0 {
        g.fill_gradient(r, corner, top, bottom);
    } else {
        // Lichtkante: ein hellerer Umriss, der unter der Fläche hervorschaut.
        g.squircle(r, top.mix(C::WHITE, 0.42), bottom.mix(C::WHITE, 0.10));
        g.squircle(r.inset((s / 180.0).max(0.7)), top, bottom);
    }
    let (from, to) = (0.225, 1.03);
    g.arc(c, c, rad, width, from, to, C::WHITE);
    // Spitze am Ende des Bogens in Laufrichtung, leicht nach innen gedreht, damit sie der Krümmung folgt.
    let a = to * std::f32::consts::TAU;
    let out = (a.sin(), -a.cos());
    let (y, x) = (a + 0.22).sin_cos();
    let at = |o: f32, l: f32| (c + out.0 * rad + y * o + x * l, c + out.1 * rad - x * o + y * l);
    g.poly(&[at(wide, 0.0), at(0.0, long), at(-wide, 0.0)], s * 0.022, C::WHITE);
    match sign {
        Sign::App => g.circle(c, c, dot, C::hex(0xFF4A3F)),
        Sign::Idle => g.circle(c, c, dot * 0.8, C::WHITE),
        Sign::Record => g.circle(c, c, dot * 1.1, C::WHITE),
        Sign::Play => {
            let k = dot * 1.15;
            g.poly(&[(c - 0.62 * k, c - k), (c + 1.05 * k, c), (c - 0.62 * k, c + k)], s * 0.008, C::WHITE);
        }
    }
}

/// Vormultipliziertes BGRA, size × size. Legt kurz ein eigenes Zeichengerät an, Ergebnis also aufheben.
/// Leere Fläche, wenn das nicht klappt.
pub fn bitmap(size: u32, sign: Sign) -> Vec<u8> {
    let size = size.max(1);
    let make = || -> Result<Vec<u8>> {
        let mut g = Gfx::offscreen(size, size, 1.0)?;
        g.begin();
        draw(&mut g, size, sign);
        g.end()?;
        g.pixels()
    };
    make().unwrap_or_else(|_| vec![0; (size * size * 4) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn dot_in_the_middle_and_clear_corners() {
        for size in [1, 16, 20, 24, 32, 40, 48, 256] {
            for sign in [Sign::App, Sign::Idle, Sign::Record, Sign::Play] {
                let px = bitmap(size, sign);
                assert_eq!(px.len(), (size * size * 4) as usize);
                if size > 1 {
                    let c = ((size / 2 * size + size / 2) * 4) as usize;
                    let want = if sign == Sign::App { [0x3F, 0x4A, 0xFF, 0xFF] } else { [0xFF; 4] };
                    let far = px[c..c + 4].iter().zip(want).map(|(a, b): (&u8, u8)| a.abs_diff(b)).max();
                    assert!(far < Some(24), "{size} {sign:?}: {:?}", &px[c..c + 4]);
                    assert!(px[3] < 40, "{size}: {}", px[3]);
                }
            }
        }
    }

    /// Alle Größen auf dunkler und heller Taskleiste, Kleines vergrößert: cargo test -- --ignored logo::tests::bogen
    #[test]
    #[ignore]
    fn bogen() {
        let dir = std::env::var_os("LAZYLOOP_SHOTS").map_or_else(std::env::temp_dir, Into::into);
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (1180.0, 640.0);
        let mut g = Gfx::offscreen(w as u32, h as u32, 1.0).unwrap();
        let sizes = [16u32, 20, 24, 32, 40, 48, 64];
        let mut pics = vec![];
        for sign in [Sign::App, Sign::Idle, Sign::Record, Sign::Play] {
            for size in sizes.into_iter().chain([256]) {
                pics.push((sign, size, bitmap(size, sign)));
            }
        }
        g.begin();
        for (half, back) in [(0.0, C::hex(0x1C1C1E)), (h / 2.0, C::hex(0xEEF1F5))] {
            g.fill(R::new(0.0, half, w, h / 2.0), 0.0, back);
            for (i, sign) in [Sign::App, Sign::Idle, Sign::Record, Sign::Play].into_iter().enumerate() {
                let mut x = 10.0;
                for (_, size, px) in pics.iter().filter(|p| p.0 == sign && p.1 <= 64) {
                    let y = half + 10.0 + i as f32 * 76.0;
                    for zoom in [1.0, if *size <= 24 { 3.0 } else { 0.0 }] {
                        let n = *size as usize;
                        for (k, p) in px.chunks_exact(4).enumerate().filter(|_| zoom > 0.0) {
                            let a = p[3] as f32 / 255.0;
                            if a > 0.0 {
                                let c = C(p[2] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[0] as f32 / 255.0 / a, a);
                                g.fill(R::new(x + (k % n) as f32 * zoom, y + (k / n) as f32 * zoom, zoom, zoom), 0.0, c);
                            }
                        }
                        x += *size as f32 * zoom + 8.0;
                    }
                }
            }
            for (i, (_, size, px)) in pics.iter().filter(|p| p.1 == 256 && matches!(p.0, Sign::App | Sign::Play)).enumerate() {
                let n = *size as usize;
                for (k, p) in px.chunks_exact(4).enumerate() {
                    let a = p[3] as f32 / 255.0;
                    if a > 0.0 {
                        let c = C(p[2] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[0] as f32 / 255.0 / a, a);
                        g.fill(R::new(640.0 + i as f32 * 266.0 + (k % n) as f32, half + 30.0 + (k / n) as f32, 1.0, 1.0), 0.0, c);
                    }
                }
            }
        }
        g.end().unwrap();
        g.shot(&dir.join("symbole.png"), 0.0).unwrap();
    }

    /// RGBA ohne vormultiplizierte Farben.
    fn straight(px: &[u8]) -> Vec<u8> {
        let un = |c: u8, a: u8| if a == 0 { 0 } else { (c as u32 * 255 / a as u32).min(255) as u8 };
        px.chunks_exact(4).flat_map(|p| [un(p[2], p[3]), un(p[1], p[3]), un(p[0], p[3]), p[3]]).collect()
    }

    fn png(size: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, size, size);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Best);
        e.write_header().unwrap().write_image_data(rgba).unwrap();
        out
    }

    /// Bild einer ico-Datei im alten Format: Kopf, Zeilen von unten nach oben, dazu die Maske.
    fn dib(size: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = vec![];
        for v in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend(v.to_le_bytes());
        }
        for row in rgba.chunks_exact(size as usize * 4).rev() {
            out.extend(row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
        }
        for row in rgba.chunks_exact(size as usize * 4).rev() {
            let mut bits = vec![0u8; (size as usize).div_ceil(32) * 4];
            for (x, _) in row.chunks_exact(4).enumerate().filter(|(_, p)| p[3] < 128) {
                bits[x / 8] |= 0x80 >> (x % 8);
            }
            out.extend(bits);
        }
        out
    }

    /// Schreibt assets\lazyloop.ico und assets\logo.png neu: cargo test -- --ignored logo::tests::dateien
    #[test]
    #[ignore]
    fn dateien() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        std::fs::create_dir_all(&dir).unwrap();
        let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
        let all: Vec<Vec<u8>> = sizes
            .iter()
            .map(|&n| {
                let px = straight(&bitmap(n, Sign::App));
                if n < 128 { dib(n, &px) } else { png(n, &px) }
            })
            .collect();
        let mut out: Vec<u8> = [0u16, 1, sizes.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut at = 6 + 16 * sizes.len() as u32;
        for (n, data) in sizes.iter().zip(&all) {
            out.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]);
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(at.to_le_bytes());
            at += data.len() as u32;
        }
        out.extend(all.concat());
        std::fs::write(dir.join("lazyloop.ico"), out).unwrap();
        std::fs::write(dir.join("logo.png"), png(512, &straight(&bitmap(512, Sign::App)))).unwrap();
    }
}
