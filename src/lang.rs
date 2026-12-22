//! Texte in mehreren Sprachen. Im Code stehen sie auf Deutsch, `lang/*.json` übersetzt sie.
//!
//! `{}` steht für einen eingesetzten Wert, `{0}`, `{1}` erlauben eine andere Reihenfolge.
//! Hinter `##` steht ein Hinweis für die Übersetzung, der nie zu sehen ist. Formen für die
//! Mehrzahl sind mit `|` getrennt.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    De,
    En,
    Fr,
    Es,
    Ru,
    Zh,
}

/// Jede Sprache mit ihrem eigenen Namen.
pub const ALL: [(Lang, &str); 6] = [
    (Lang::En, "English"),
    (Lang::De, "Deutsch"),
    (Lang::Fr, "Français"),
    (Lang::Es, "Español"),
    (Lang::Ru, "Русский"),
    (Lang::Zh, "简体中文"),
];

type Book = HashMap<String, String>;

static NOW: AtomicU8 = AtomicU8::new(0);
static BOOKS: [OnceLock<Book>; 6] = [const { OnceLock::new() }; 6];

fn book(l: Lang) -> &'static Book {
    BOOKS[l as usize].get_or_init(|| {
        let s = match l {
            Lang::De => "{}",
            Lang::En => include_str!("../lang/en.json"),
            Lang::Fr => include_str!("../lang/fr.json"),
            Lang::Es => include_str!("../lang/es.json"),
            Lang::Ru => include_str!("../lang/ru.json"),
            Lang::Zh => include_str!("../lang/zh.json"),
        };
        serde_json::from_str(s).unwrap_or_default()
    })
}

pub fn now() -> Lang {
    ALL.iter().map(|l| l.0).find(|l| *l as u8 == NOW.load(Ordering::Relaxed)).unwrap_or_default()
}

/// None nimmt die Sprache von Windows, sonst Englisch.
pub fn set(l: Option<Lang>) {
    NOW.store(l.unwrap_or_else(system) as u8, Ordering::Relaxed);
}

pub fn system() -> Lang {
    match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF {
        0x07 => Lang::De,
        0x0C => Lang::Fr,
        0x0A => Lang::Es,
        0x19 => Lang::Ru,
        0x04 => Lang::Zh,
        _ => Lang::En,
    }
}

/// Text in der eingestellten Sprache.
pub fn tr(key: &'static str) -> &'static str {
    in_lang(now(), key)
}

fn in_lang(l: Lang, key: &'static str) -> &'static str {
    match book(l).get(key) {
        Some(s) => s,
        None => key.split("##").next().unwrap_or(key),
    }
}

/// `tf!("{} von {}", a, b)`: übersetzt und setzt die Werte ein.
macro_rules! tf {
    ($k:literal $(, $a:expr)+ $(,)?) => {
        $crate::lang::fill($crate::lang::tr($k), &[$(&$a as &dyn std::fmt::Display),+])
    };
}

/// Merkt einen Text für die Übersetzung vor, den erst `tr` später nachschlägt.
macro_rules! key {
    ($k:literal) => {
        $k
    };
}

pub fn fill(s: &str, args: &[&dyn Display]) -> String {
    let (mut out, mut next, mut rest) = (String::with_capacity(s.len() + 16), 0, s);
    while let Some((a, z)) = rest.find('{').and_then(|a| Some((a, a + rest[a..].find('}')?))) {
        out += &rest[..a];
        let at = rest[a + 1..z].parse().unwrap_or_else(|_| {
            next += 1;
            next - 1
        });
        if let Some(v) = args.get(at) {
            out += &v.to_string();
        }
        rest = &rest[z + 1..];
    }
    out + rest
}

/// Welche Form der Mehrzahl zu n gehört.
fn form(l: Lang, n: usize) -> usize {
    match l {
        Lang::De | Lang::En | Lang::Es => (n != 1) as usize,
        Lang::Fr => (n > 1) as usize,
        Lang::Zh => 0,
        Lang::Ru => match (n % 10, n % 100) {
            (_, 11..=14) => 2,
            (1, _) => 0,
            (2..=4, _) => 1,
            _ => 2,
        },
    }
}

/// Anzahl mit passendem Wort: `plural(3, "Schritt|Schritte")` ergibt "3 Schritte".
pub fn plural(n: usize, forms: &'static str) -> String {
    let all: Vec<&str> = tr(forms).split('|').collect();
    format!("{} {}", thousands(n as u64), all[form(now(), n).min(all.len() - 1)])
}

/// Zahl mit Punkt oder Komma, je nach Sprache.
pub fn number(s: &str) -> String {
    if matches!(now(), Lang::En | Lang::Zh) { s.into() } else { s.replace('.', ",") }
}

/// Anteil von 0 bis 1 in Prozent.
pub fn percent(v: f32) -> String {
    let gap = if matches!(now(), Lang::En | Lang::Zh) { "" } else { " " };
    format!("{}{gap}%", (v * 100.0).round())
}

/// Große Zahl in Dreiergruppen.
pub fn thousands(n: u64) -> String {
    let gap = match now() {
        Lang::En | Lang::Zh => ',',
        Lang::De | Lang::Es => '.',
        Lang::Fr | Lang::Ru => '\u{a0}',
    };
    let (s, mut out) = (n.to_string(), String::new());
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(gap);
        }
        out.push(c);
    }
    out
}

/// Tag und Monat, wie man sie in der Sprache schreibt.
pub fn day(day: &str, month: &str) -> String {
    match now() {
        Lang::De => format!("{day}.{month}."),
        Lang::Ru => format!("{day}.{month}"),
        Lang::Fr | Lang::Es => format!("{day}/{month}"),
        Lang::En => format!("{month}/{day}"),
        Lang::Zh => format!("{month}-{day}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Alle Texte aus dem Quelltext: tr("…"), tf!("…"), key!("…") und plural(…, "…").
    fn keys() -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            if ["lang.rs", "player_tests.rs"].contains(&f.file_name().to_str().unwrap()) {
                continue;
            }
            let s = std::fs::read_to_string(f.path()).unwrap();
            let s = s.split("#[cfg(test)]\nmod tests").next().unwrap();
            for (i, _) in s.match_indices('"') {
                let before = s[..i].trim_end();
                let open = ["tr(", "tf!(", "key!("].iter().any(|p| {
                    before.strip_suffix(p).is_some_and(|r| !r.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '!' || c == '.'))
                });
                let line = &before[before.rfind('\n').map_or(0, |n| n + 1)..];
                let many = before.ends_with(',') && line.rfind("plural(").is_some_and(|p| !line[p..].contains(')'));
                if open || many {
                    out.insert(literal(&s[i + 1..]));
                }
            }
        }
        out
    }

    /// Inhalt eines Textes bis zum schließenden Anführungszeichen.
    fn literal(s: &str) -> String {
        let (mut out, mut it) = (String::new(), s.chars());
        while let Some(c) = it.next() {
            match c {
                '"' => break,
                '\\' => out.extend(it.next().map(|c| if c == 'n' { '\n' } else { c })),
                c => out.push(c),
            }
        }
        out
    }

    fn holes(s: &str) -> Vec<String> {
        let mut n = 0;
        let mut v: Vec<String> = s
            .split('{')
            .skip(1)
            .filter_map(|p| p.split_once('}'))
            .map(|(h, _)| {
                if h.is_empty() {
                    n += 1;
                    (n - 1).to_string()
                } else {
                    h.into()
                }
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn every_text_is_translated() {
        let keys = keys();
        assert!(keys.len() > 300, "nur {} Texte gefunden", keys.len());
        let mut bad = vec![];
        for (l, name) in ALL.iter().filter(|l| l.0 != Lang::De) {
            let b = book(*l);
            assert!(!b.is_empty(), "{name}: Datei ist leer oder kaputt");
            for k in &keys {
                match b.get(k) {
                    None => bad.push(format!("{name} fehlt: {k}")),
                    Some(v) if holes(k) != holes(v) => bad.push(format!("{name} andere Platzhalter: {k} -> {v}")),
                    Some(v) if v.contains("##") => bad.push(format!("{name} enthält einen Hinweis: {v}")),
                    _ => {}
                }
            }
            bad.extend(b.keys().filter(|k| !keys.contains(*k)).map(|k| format!("{name} unbenutzt: {k}")));
        }
        assert!(bad.is_empty(), "{} Mängel\n{}", bad.len(), bad.join("\n"));
    }

    /// Schreibt alle deutschen Texte als Vorlage für eine neue Sprache.
    #[test]
    #[ignore]
    fn template() {
        let to = std::env::var("LAZYLOOP_TEXTE").expect("Zieldatei in LAZYLOOP_TEXTE");
        let all: std::collections::BTreeMap<String, String> = keys().into_iter().map(|k| (k, String::new())).collect();
        std::fs::write(to, serde_json::to_string_pretty(&all).unwrap()).unwrap();
    }

    #[test]
    fn big_numbers_are_grouped() {
        assert_eq!(percent(0.976), "98 %");
        assert_eq!([7, 999, 1000, 1_234_567].map(thousands), ["7", "999", "1.000", "1.234.567"]);
    }

    #[test]
    fn values_and_forms() {
        assert_eq!(fill("{} von {}", &[&1, &"zwei"]), "1 von zwei");
        assert_eq!(fill("{1}: {0}{0}", &[&1, &2]), "2: 11");
        assert_eq!(fill("offen {", &[&1]), "offen {");
        assert_eq!((plural(1, "Schritt|Schritte"), plural(0, "Schritt|Schritte")), ("1 Schritt".into(), "0 Schritte".into()));
        assert_eq!([1, 2, 5, 11, 21, 22, 112].map(|n| form(Lang::Ru, n)), [0, 1, 2, 2, 0, 1, 2]);
        assert_eq!((form(Lang::Fr, 0), form(Lang::En, 0), form(Lang::Zh, 9)), (0, 1, 0));
        assert_eq!(tr("Aufnehmen##ein Bild"), "Aufnehmen");
    }
}
