//! Statistik: was jedes Makro an welchem Tag geschafft hat.

use crate::player::Tally;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use windows::Win32::System::SystemInformation::GetLocalTime;

/// So viele Tage bleiben gespeichert.
pub const KEEP: u32 = 90;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub starts: u64,
    pub secs: u64,
    pub rounds: u64,
    pub hits: u64,
    pub stuck: u64,
    /// Treffer je Bilddatei.
    pub pics: BTreeMap<String, u64>,
    /// Durchläufe je Ablauf-Id.
    pub runs: BTreeMap<String, u64>,
}

impl Day {
    pub fn add(&mut self, o: &Day) {
        self.starts += o.starts;
        self.secs += o.secs;
        self.rounds += o.rounds;
        self.hits += o.hits;
        self.stuck += o.stuck;
        for (k, n) in &o.pics {
            *self.pics.entry(k.clone()).or_default() += n;
        }
        for (k, n) in &o.runs {
            *self.runs.entry(k.clone()).or_default() += n;
        }
    }
}

impl From<Tally> for Day {
    fn from(t: Tally) -> Day {
        let wide = |m: BTreeMap<String, u32>| m.into_iter().map(|(k, n)| (k, n as u64)).collect();
        Day { starts: 0, secs: 0, rounds: t.rounds as u64, hits: t.hits as u64, stuck: t.stuck as u64, pics: wide(t.pics), runs: wide(t.runs) }
    }
}

/// Tag als "2026-01-31", darunter die Makros mit ihrer Id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Stats(BTreeMap<String, BTreeMap<String, Day>>);

impl Stats {
    pub fn add(&mut self, date: &str, id: &str, d: &Day) {
        self.0.entry(date.into()).or_default().entry(id.into()).or_default().add(d);
        let oldest = back(date, KEEP - 1);
        self.0.retain(|k, _| *k >= oldest);
    }

    /// Alles eines Makros ab einem Tag.
    pub fn since(&self, id: &str, date: &str) -> Day {
        let mut sum = Day::default();
        self.0.range(date.to_string()..).filter_map(|(_, m)| m.get(id)).for_each(|d| sum.add(d));
        sum
    }

    pub fn day(&self, id: &str, date: &str) -> Option<&Day> {
        self.0.get(date)?.get(id)
    }

    /// Das Bild heißt jetzt anders.
    pub fn renamed(&mut self, from: &str, to: &str) {
        for d in self.0.values_mut().flat_map(|m| m.values_mut()) {
            if let Some(n) = d.pics.remove(from) {
                *d.pics.entry(to.into()).or_default() += n;
            }
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.0.values_mut().for_each(|m| {
            m.remove(id);
        });
        self.0.retain(|_, m| !m.is_empty());
    }
}

pub fn today() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Minuten eines Tages und einer Woche.
pub const DAY: u32 = 24 * 60;
const WEEK: u32 = 7 * DAY;

/// Minuten seit Montag 0 Uhr.
pub fn week_minute() -> u32 {
    let t = unsafe { GetLocalTime() };
    (t.wDayOfWeek as u32 + 6) % 7 * DAY + t.wHour as u32 * 60 + t.wMinute as u32
}

/// Alle Minuten der Woche nach `from` bis einschließlich `now`. Wurde die Uhr zurückgestellt, nur die jetzige.
pub fn minutes(from: u32, now: u32) -> impl ExactSizeIterator<Item = u32> {
    let gap = (now + WEEK - from) % WEEK;
    let gap = if gap > WEEK / 2 { 1 } else { gap };
    (0..gap).rev().map(move |k| (now + WEEK - k) % WEEK)
}

/// Der Tag n Tage vorher.
pub fn back(date: &str, n: u32) -> String {
    let mut p = date.split('-').filter_map(|s| s.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (p.next(), p.next(), p.next()) else { return date.into() };
    // Tage seit 1970 und zurück, nach Howard Hinnant.
    let y0 = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y0.div_euclid(400), y0.rem_euclid(400));
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let z = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - n as i64;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + (m <= 2) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(back("2026-03-01", 1), "2026-02-28");
        assert_eq!(back("2024-03-01", 1), "2024-02-29");
        assert_eq!(back("2027-01-01", 1), "2026-12-31");
        assert_eq!(back("2026-12-22", 0), "2026-12-22");
        assert_eq!(back("2026-12-22", 365), "2025-12-22");
        assert_eq!(back("kaputt", 3), "kaputt");
        assert_eq!(back(&today(), 0), today());
    }

    #[test]
    fn minutes_since_the_last_look() {
        let list = |a, b| minutes(a, b).collect::<Vec<_>>();
        assert!(list(10, 10).is_empty());
        assert_eq!(list(10, 13), [11, 12, 13]);
        assert_eq!(list(WEEK - 2, 1), [WEEK - 1, 0, 1]);
        assert_eq!(list(180, 121), [121]);
    }

    #[test]
    fn sums_and_forgets() {
        let mut s = Stats::default();
        let one = |hits, pic: &str| Day { hits, pics: [(pic.to_string(), hits)].into(), ..Day::default() };
        s.add("2026-01-01", "a", &one(1, "x.png"));
        s.add("2026-04-01", "a", &one(2, "x.png"));
        s.add("2026-04-02", "a", &one(3, "y.png"));
        s.add("2026-04-02", "b", &one(9, "x.png"));
        assert_eq!(s.since("a", "2026-01-01").hits, 5, "älter als 90 Tage fällt weg");
        assert_eq!(s.since("a", "2026-04-02").hits, 3);
        s.renamed("x.png", "y.png");
        assert_eq!(s.since("a", "2026-01-01").pics, [("y.png".to_string(), 5)].into());
        s.forget("a");
        assert!(s.day("a", "2026-04-02").is_none() && s.day("b", "2026-04-02").is_some());
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Stats>(&text).unwrap(), s);
    }
}
