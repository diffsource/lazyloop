//! Bearbeitung der Makros ohne Oberfläche und ohne Windows: Auswahl, Einfügen, Verschieben,
//! Rückgängig, dazu die kleinen Rechnungen für Zeitfelder.

use crate::lang::tr;
use crate::model::*;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

const UNDO_MAX: usize = 100;
/// So lange zählen gleichartige Änderungen als ein Schritt beim Rückgängigmachen.
const GROUP_GAP: Duration = Duration::from_millis(1500);

/// Nimmt eine Änderung zurück. Beim Anwenden entsteht das Gegenstück für die andere Richtung.
enum Undo {
    Swap(Box<Macro>),
    /// Gelöschtes Makro zurückholen. Der Lückenfüller verschwindet dabei, wenn er leer blieb.
    Insert(usize, Box<Macro>, Option<String>),
    Remove(String),
}

pub struct Doc {
    /// Nie leer.
    pub macros: Vec<Macro>,
    pub cur: usize,
    pub track: usize,
    pub sel: BTreeSet<usize>,
    anchor: usize,
    head: usize,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    group: u64,
    touched: Instant,
    /// Ids, die noch auf die Platte müssen. Fehlt das Makro inzwischen, wird die Datei gelöscht.
    pub dirty: BTreeSet<String>,
    /// Zählt jede Änderung, damit das Speichern auf eine Pause warten kann.
    pub version: u64,
}

/// "Name", sonst "Name 2", "Name 3" und so weiter.
pub fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut name = base.to_string();
    let mut n = 2;
    while taken(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

fn mode_name(m: TrackMode) -> &'static str {
    match m {
        TrackMode::Side => tr("Nebenbei"),
        TrackMode::OnCall => tr("Auf Abruf"),
    }
}

/// Neuer Ablauf mit laufender Nummer: "Nebenbei 1", "Auf Abruf 2".
pub fn new_track(m: &Macro, mode: TrackMode) -> Track {
    let base = mode_name(mode);
    let n = (1..).find(|n| !m.tracks.iter().any(|t| t.name == format!("{base} {n}"))).unwrap_or(1);
    Track::new(&format!("{base} {n}"), mode)
}

fn blank(m: &Macro) -> bool {
    m.tracks.len() == 1 && m.tracks[0].steps.is_empty()
}

/// Bilddateien, die ein Makro benutzt.
pub fn images(m: &Macro) -> Vec<&str> {
    let mut v = vec![];
    for s in m.tracks.iter().flat_map(|t| &t.steps) {
        match &s.action {
            Action::Image(i) => v.push(i.file.as_str()),
            Action::Branch(b) => v.extend(b.cases.iter().filter_map(|c| match &c.sight {
                Sight::Image { file, .. } => Some(file.as_str()),
                _ => None,
            })),
            _ => {}
        }
    }
    v
}

/// Zeigt ein Fall oder Zähler auf einen Ablauf, den es nicht mehr gibt?
pub fn broken(m: &Macro, a: &Action) -> bool {
    let gone = |run: &Option<String>| run.as_ref().is_some_and(|r| m.track(r).is_none());
    match a {
        Action::Branch(b) => b.cases.iter().any(|c| gone(&c.run)),
        Action::Count(c) => gone(&c.run),
        _ => false,
    }
}

/// Schleifen-Anfänge und -Enden ohne Gegenstück.
fn loose(steps: &[Step]) -> usize {
    let marks = steps.iter().filter(|s| s.is_loop()).count();
    marks - 2 * loops(steps).iter().filter(|l| l.1 < steps.len()).count()
}

/// Wie tief jeder Schritt in Schleifen steckt. Anfang und Ende stehen auf der Höhe drumherum.
pub fn depths(steps: &[Step]) -> Vec<usize> {
    let mut v = vec![0; steps.len()];
    for (a, z) in loops(steps) {
        v[a + 1..z].iter_mut().for_each(|d| *d += 1);
    }
    v
}

impl Doc {
    pub fn new(mut macros: Vec<Macro>, last: &str) -> Doc {
        if macros.is_empty() {
            macros.push(Macro::new(tr("Mein erstes Makro")));
        }
        let cur = macros.iter().position(|m| m.id == last).unwrap_or(0);
        Doc {
            macros,
            cur,
            track: 0,
            sel: BTreeSet::new(),
            anchor: 0,
            head: 0,
            undo: vec![],
            redo: vec![],
            group: 0,
            touched: Instant::now(),
            dirty: BTreeSet::new(),
            version: 0,
        }
    }

    pub fn mac(&self) -> &Macro {
        &self.macros[self.cur]
    }
    pub fn trk(&self) -> &Track {
        &self.mac().tracks[self.track]
    }
    pub fn steps(&self) -> &[Step] {
        &self.trk().steps
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    /// Läuft der gewählte Ablauf nebenbei in Dauerschleife?
    pub fn in_side(&self) -> bool {
        self.track > 0 && self.trk().mode == TrackMode::Side
    }

    fn mark(&mut self, id: String) {
        self.dirty.insert(id);
        self.version += 1;
    }

    fn remember(&mut self, u: Undo) {
        self.undo.push(u);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Ändert das offene Makro. Änderungen mit derselben Gruppe kurz hintereinander (Tippen,
    /// Schieberegler) lassen sich gemeinsam rückgängig machen, 0 steht immer für sich.
    pub fn change(&mut self, group: u64, f: impl FnOnce(&mut Macro)) -> bool {
        let before = self.mac().clone();
        f(&mut self.macros[self.cur]);
        if *self.mac() == before {
            return false;
        }
        let joined = group != 0 && group == self.group && self.touched.elapsed() < GROUP_GAP;
        self.mark(before.id.clone());
        if joined {
            self.redo.clear();
        } else {
            self.remember(Undo::Swap(Box::new(before)));
        }
        self.group = group;
        self.touched = Instant::now();
        self.settle();
        true
    }

    /// Bringt Auswahl und Ablauf in gültige Grenzen.
    fn settle(&mut self) {
        self.cur = self.cur.min(self.macros.len() - 1);
        self.track = self.track.min(self.mac().tracks.len() - 1);
        let n = self.steps().len();
        self.sel.retain(|i| *i < n);
        self.anchor = self.anchor.min(n.saturating_sub(1));
        self.head = self.head.min(n.saturating_sub(1));
    }

    fn apply(&mut self, u: Undo) -> Option<Undo> {
        let back = match u {
            Undo::Swap(m) => {
                let i = self.macros.iter().position(|x| x.id == m.id)?;
                self.mark(m.id.clone());
                self.cur = i;
                Undo::Swap(Box::new(std::mem::replace(&mut self.macros[i], *m)))
            }
            Undo::Insert(i, m, filler) => {
                self.macros.retain(|x| filler.as_ref() != Some(&x.id) || !blank(x));
                let id = m.id.clone();
                let i = i.min(self.macros.len());
                self.macros.insert(i, *m);
                self.cur = i;
                self.mark(id.clone());
                Undo::Remove(id)
            }
            Undo::Remove(id) => {
                let i = self.macros.iter().position(|x| x.id == id)?;
                self.take_macro(i)
            }
        };
        self.settle();
        Some(back)
    }

    pub fn undo(&mut self) -> bool {
        self.group = 0;
        let Some(back) = self.undo.pop().and_then(|u| self.apply(u)) else { return false };
        self.redo.push(back);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.group = 0;
        let Some(back) = self.redo.pop().and_then(|u| self.apply(u)) else { return false };
        self.undo.push(back);
        true
    }

    // Makros

    pub fn find(&self, id: &str) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }

    /// Sucht nach Id, dann nach Namen, zuletzt ohne Groß- und Kleinschreibung.
    pub fn lookup(&self, key: &str) -> Option<&Macro> {
        let low = key.trim().to_lowercase();
        self.find(key)
            .or_else(|| self.macros.iter().find(|m| m.name == key))
            .or_else(|| self.macros.iter().find(|m| m.name.trim().to_lowercase() == low))
    }

    pub fn open(&mut self, i: usize) {
        if i < self.macros.len() && i != self.cur {
            self.cur = i;
            self.track = 0;
        }
        self.group = 0;
        self.clear_sel();
    }

    fn add_macro(&mut self, i: usize, m: Macro) {
        let id = m.id.clone();
        self.macros.insert(i, m);
        self.mark(id.clone());
        self.remember(Undo::Remove(id));
        self.cur = i;
        self.track = 0;
        self.group = 0;
        self.clear_sel();
    }

    pub fn new_macro(&mut self) {
        let name = free_name(tr("Neues Makro"), |n| self.macros.iter().any(|m| m.name == n));
        self.add_macro(self.macros.len(), Macro::new(&name));
    }

    /// Ablauf-Ids bleiben gleich, damit Wenn-dann-Schritte weiter auf die richtigen zeigen.
    pub fn duplicate_macro(&mut self, i: usize) {
        let Some(mut m) = self.macros.get(i).cloned() else { return };
        m.id = new_id();
        m.name = free_name(&tf!("{} Kopie", m.name), |n| self.macros.iter().any(|m| m.name == n));
        // Eigene Taste und Startzeit gehören dem Original.
        m.hotkey = None;
        m.plan.on = false;
        self.add_macro(i + 1, m);
    }

    /// Fügt ein Makro aus einer Datei ein. Gibt es die Id schon, wird es ersetzt.
    pub fn import(&mut self, m: Macro) {
        match self.macros.iter().position(|x| x.id == m.id) {
            Some(i) => {
                self.mark(m.id.clone());
                let old = std::mem::replace(&mut self.macros[i], m);
                self.remember(Undo::Swap(Box::new(old)));
                self.cur = i;
                self.track = 0;
                self.group = 0;
                self.clear_sel();
            }
            None => {
                // Ein fremdes Makro startet nicht von allein.
                let mut m = m;
                m.plan.on = false;
                // Der leere Lückenfüller vom ersten Start hat ausgedient.
                if self.macros.len() == 1 && blank(&self.macros[0]) && self.undo.is_empty() {
                    self.dirty.remove(&self.macros[0].id);
                    self.macros.clear();
                }
                self.add_macro(self.macros.len(), m);
            }
        }
    }

    fn take_macro(&mut self, i: usize) -> Undo {
        let m = self.macros.remove(i);
        self.mark(m.id.clone());
        let filler = self.macros.is_empty().then(|| {
            self.macros.push(Macro::new(tr("Neues Makro")));
            self.macros[0].id.clone()
        });
        if self.cur > i || self.cur == self.macros.len() {
            self.cur = self.cur.saturating_sub(1);
        }
        Undo::Insert(i, Box::new(m), filler)
    }

    pub fn delete_macro(&mut self, i: usize) {
        if i < self.macros.len() {
            if i == self.cur {
                self.track = 0;
                self.clear_sel();
            }
            let u = self.take_macro(i);
            self.remember(u);
            self.group = 0;
            self.settle();
        }
    }

    // Bilder

    /// Namen der Makros, die ein Bild benutzen.
    pub fn users(&self, file: &str) -> Vec<String> {
        self.macros.iter().filter(|m| images(m).contains(&file)).map(|m| m.name.clone()).collect()
    }

    /// Zieht einen neuen Dateinamen überall nach, auch in allem, was rückgängig gemacht werden kann.
    pub fn rename_image(&mut self, old: &str, new: &str) {
        let fix = |m: &mut Macro| {
            let mut hit = false;
            for f in m.images_mut() {
                if f == old {
                    *f = new.to_string();
                    hit = true;
                }
            }
            hit
        };
        let mut changed = vec![];
        for m in &mut self.macros {
            if fix(m) {
                changed.push(m.id.clone());
            }
        }
        for u in self.undo.iter_mut().chain(&mut self.redo) {
            if let Undo::Swap(m) | Undo::Insert(_, m, _) = u {
                fix(m);
            }
        }
        for id in changed {
            self.mark(id);
        }
        self.group = 0;
    }

    // Abläufe

    pub fn open_track(&mut self, t: usize) {
        if t < self.mac().tracks.len() {
            self.track = t;
            self.group = 0;
            self.clear_sel();
        }
    }

    pub fn add_track(&mut self, mode: TrackMode) {
        self.change(0, |m| m.tracks.push(new_track(m, mode)));
        self.open_track(self.mac().tracks.len() - 1);
    }

    /// Stellt zwischen Nebenbei und Auf Abruf um. Ein selbst vergebener Name bleibt.
    pub fn switch_track(&mut self, t: usize) {
        if t == 0 {
            return;
        }
        self.change(0, |m| {
            let Some(x) = m.tracks.get(t) else { return };
            let mode = if x.mode == TrackMode::Side { TrackMode::OnCall } else { TrackMode::Side };
            let generic = x.name.strip_prefix(mode_name(x.mode)).is_some_and(|r| r.trim().parse::<u32>().is_ok());
            let name = if generic { new_track(m, mode).name } else { x.name.clone() };
            m.tracks[t].mode = mode;
            m.tracks[t].name = name;
        });
    }

    pub fn delete_track(&mut self, t: usize) {
        if t == 0 || t >= self.mac().tracks.len() {
            return;
        }
        self.clear_sel();
        if self.track >= t {
            self.track -= 1;
        }
        self.change(0, |m| {
            m.tracks.remove(t);
        });
    }

    // Auswahl

    pub fn clear_sel(&mut self) {
        self.sel.clear();
        self.anchor = 0;
        self.head = 0;
    }

    pub fn select_only(&mut self, i: usize) {
        self.sel = BTreeSet::from([i]);
        self.anchor = i;
        self.head = i;
        self.settle();
    }

    fn select_range(&mut self, a: usize, b: usize) {
        self.sel = (a.min(b)..=a.max(b)).collect();
        self.head = b;
    }

    pub fn click(&mut self, i: usize, shift: bool, ctrl: bool) {
        if shift && !self.sel.is_empty() {
            self.select_range(self.anchor, i);
        } else if ctrl {
            if !self.sel.remove(&i) {
                self.sel.insert(i);
            }
            self.anchor = i;
            self.head = i;
        } else {
            self.select_only(i);
        }
    }

    /// Pfeiltasten. Liefert die Zeile, die sichtbar sein soll.
    pub fn arrow(&mut self, d: isize, shift: bool) -> Option<usize> {
        let n = self.steps().len();
        if n == 0 {
            return None;
        }
        let to = if self.sel.is_empty() {
            if d > 0 { 0 } else { n - 1 }
        } else {
            self.head.saturating_add_signed(d).min(n - 1)
        };
        if shift && !self.sel.is_empty() {
            self.select_range(self.anchor, to);
        } else {
            self.select_only(to);
        }
        Some(to)
    }

    pub fn select_all(&mut self) {
        self.sel = (0..self.steps().len()).collect();
        self.anchor = 0;
        self.head = self.steps().len().saturating_sub(1);
    }

    // Schritte

    /// Hinter der Auswahl, sonst am Ende. Die neuen Schritte sind danach ausgewählt.
    pub fn insert(&mut self, new: Vec<Step>) -> usize {
        let at = self.sel.last().map_or(self.steps().len(), |i| i + 1);
        let (t, n) = (self.track, new.len());
        if n > 0 {
            self.change(0, |m| {
                m.tracks[t].steps.splice(at..at, new);
            });
            self.anchor = at;
            self.select_range(at, at + n - 1);
        }
        at
    }

    /// Die Auswahl, ergänzt um das Gegenstück jedes gewählten Anfangs oder Endes einer Schleife.
    pub fn with_partners(&self) -> BTreeSet<usize> {
        let mut sel = self.sel.clone();
        for (a, z) in loops(self.steps()) {
            if z < self.steps().len() && (sel.contains(&a) || sel.contains(&z)) {
                sel.extend([a, z]);
            }
        }
        sel
    }

    /// Die Auswahl, ergänzt um den ganzen Inhalt der Schleifen, deren Anfang gewählt ist, mit `ends`
    /// auch derer, von denen nur das Ende gewählt ist.
    fn with_bodies(&self, ends: bool) -> BTreeSet<usize> {
        let mut sel = self.sel.clone();
        for (a, z) in loops(self.steps()) {
            if sel.contains(&a) || (ends && sel.contains(&z)) {
                sel.extend(a..(z + 1).min(self.steps().len()));
            }
        }
        sel
    }

    /// Beim Ziehen am Anfang einer Schleife kommt sie ganz mit.
    pub fn grab(&mut self) {
        self.sel = self.with_bodies(false);
    }

    /// Legt eine Schleife um die Auswahl oder, wenn `empty`, eine leere dahinter. Danach ist ihr
    /// Anfang gewählt, deshalb landen neue Schritte in ihr.
    pub fn wrap(&mut self, times: Option<u32>, empty: bool) -> usize {
        let n = self.steps().len();
        let (mut a, mut z) = match (self.sel.first(), self.sel.last()) {
            (Some(_), Some(z)) if empty => (z + 1, z + 1),
            (Some(a), Some(z)) => (*a, z + 1),
            _ => (n, n),
        };
        // Schleifen, die nur halb gewählt sind, kommen ganz hinein.
        loop {
            let before = (a, z);
            for (s, e) in loops(self.steps()) {
                if a < z && (a..z).contains(&s) != (a..z).contains(&e) {
                    (a, z) = (a.min(s), z.max(e + 1).min(n));
                }
            }
            if (a, z) == before {
                break;
            }
        }
        let t = self.track;
        self.change(0, |m| {
            let steps = &mut m.tracks[t].steps;
            steps.insert(z, Step::new(Action::LoopEnd, 0));
            steps.insert(a, Step::new(Action::Loop { times }, 0));
        });
        self.select_only(a);
        a
    }

    pub fn remove_selected(&mut self) -> usize {
        let sel = self.with_partners();
        self.sel.clear();
        let Some(&first) = sel.first() else { return 0 };
        let t = self.track;
        self.change(0, |m| {
            let mut i = 0;
            m.tracks[t].steps.retain(|_| {
                i += 1;
                !sel.contains(&(i - 1))
            });
        });
        if !self.steps().is_empty() {
            self.select_only(first.min(self.steps().len() - 1));
        }
        sel.len()
    }

    pub fn duplicate_selected(&mut self) {
        self.sel = self.with_bodies(true);
        let copy: Vec<Step> = self.sel.iter().filter_map(|i| self.steps().get(*i).cloned()).collect();
        self.insert(copy);
    }

    /// Schaltet alle ausgewählten aus, wenn noch einer an ist, sonst alle ein.
    pub fn toggle_selected(&mut self) {
        let on = !self.any_enabled();
        let (t, sel) = (self.track, self.with_partners());
        self.change(0, |m| {
            for i in sel {
                m.tracks[t].steps[i].enabled = on;
            }
        });
    }

    pub fn any_enabled(&self) -> bool {
        self.sel.iter().any(|i| self.steps()[*i].enabled)
    }

    /// Verschiebt die Auswahl vor die Zeile `to` (gezählt in der jetzigen Liste). Der Anfang einer
    /// Schleife nimmt sie ganz mit, das Ende lässt sich allein verschieben, aber nie vor den Anfang.
    pub fn move_selected(&mut self, to: usize) {
        if self.sel.is_empty() {
            return;
        }
        let (t, sel) = (self.track, self.with_bodies(false));
        let to = to.min(self.steps().len());
        let at = to - sel.iter().filter(|i| **i < to).count();
        let (mut moved, mut rest) = (vec![], vec![]);
        for (i, s) in self.steps().iter().cloned().enumerate() {
            if sel.contains(&i) { moved.push(s) } else { rest.push(s) }
        }
        rest.splice(at..at, moved);
        if loose(&rest) > loose(self.steps()) {
            return;
        }
        self.change(0, |m| m.tracks[t].steps = rest);
        self.anchor = at;
        self.select_range(at, at + sel.len() - 1);
    }
}

// Zeitfelder

pub fn split_hms(s: u64) -> (u64, u64, u64) {
    (s / 3600, s / 60 % 60, s % 60)
}

/// Null Sekunden wären sofort vorbei, deshalb mindestens eine.
pub fn join_hms(h: u64, m: u64, s: u64) -> u64 {
    (h * 3600 + m * 60 + s).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(ms: u64) -> Step {
        Step::new(Action::Wait { ms, random_ms: 0 }, 0)
    }

    fn doc(n: u64) -> Doc {
        let mut m = Macro::new("A");
        m.tracks[0].steps = (0..n).map(wait).collect();
        Doc::new(vec![m], "")
    }

    fn order(d: &Doc) -> Vec<u64> {
        d.steps().iter().map(|s| if let Action::Wait { ms, .. } = s.action { ms } else { 99 }).collect()
    }

    fn picked(d: &Doc) -> Vec<usize> {
        d.sel.iter().copied().collect()
    }

    #[test]
    fn insert_behind_selection_or_at_end() {
        let mut d = doc(3);
        assert_eq!(d.insert(vec![wait(7)]), 3);
        assert_eq!((order(&d), picked(&d)), (vec![0, 1, 2, 7], vec![3]));
        d.select_only(0);
        d.insert(vec![wait(8), wait(9)]);
        assert_eq!((order(&d), picked(&d)), (vec![0, 8, 9, 1, 2, 7], vec![1, 2]));
        d.insert(vec![]);
        assert_eq!(d.steps().len(), 6);
    }

    #[test]
    fn move_keeps_order_and_selection() {
        let mut d = doc(6);
        d.click(1, false, false);
        d.click(3, false, true);
        d.move_selected(6);
        assert_eq!((order(&d), picked(&d)), (vec![0, 2, 4, 5, 1, 3], vec![4, 5]));
        d.move_selected(0);
        assert_eq!((order(&d), picked(&d)), (vec![1, 3, 0, 2, 4, 5], vec![0, 1]));
        // Auf die eigene Stelle ziehen ändert nichts und hinterlässt keinen Undo-Schritt.
        let n = d.undo.len();
        d.move_selected(1);
        assert_eq!((order(&d), d.undo.len()), (vec![1, 3, 0, 2, 4, 5], n));
        d.move_selected(999);
        assert_eq!(order(&d), [0, 2, 4, 5, 1, 3]);
    }

    #[test]
    fn selection_by_click_shift_and_arrows() {
        let mut d = doc(5);
        d.click(1, false, false);
        d.click(3, true, false);
        assert_eq!(picked(&d), [1, 2, 3]);
        d.click(0, true, false);
        assert_eq!(picked(&d), [0, 1]);
        assert_eq!(d.arrow(-1, false), Some(0));
        assert_eq!(d.arrow(1, true), Some(1));
        assert_eq!(picked(&d), [0, 1]);
        d.clear_sel();
        assert_eq!(d.arrow(-1, false), Some(4));
        assert_eq!(d.arrow(1, false), Some(4));
        d.select_all();
        assert_eq!(d.remove_selected(), 5);
        assert_eq!((d.arrow(1, false), d.sel.len()), (None, 0));
    }

    #[test]
    fn delete_duplicate_toggle() {
        let mut d = doc(4);
        d.click(1, false, false);
        d.click(2, true, false);
        d.duplicate_selected();
        assert_eq!((order(&d), picked(&d)), (vec![0, 1, 2, 1, 2, 3], vec![3, 4]));
        d.toggle_selected();
        assert!(!d.steps()[3].enabled && !d.steps()[4].enabled && d.steps()[1].enabled);
        d.toggle_selected();
        assert!(d.steps()[3].enabled);
        d.remove_selected();
        assert_eq!((order(&d), picked(&d)), (vec![0, 1, 2, 3], vec![3]));
        d.remove_selected();
        assert_eq!(picked(&d), [2]);
    }

    /// a = Anfang und e = Ende einer Schleife, Ziffern sind Schritte.
    fn looped(s: &str) -> Doc {
        let mut d = doc(0);
        d.insert(s.chars().map(|c| match c {
            'a' => Step::new(Action::Loop { times: Some(2) }, 0),
            'e' => Step::new(Action::LoopEnd, 0),
            c => wait(c as u64 - 48),
        }).collect());
        d
    }

    fn drawn(d: &Doc) -> String {
        d.steps().iter().map(|s| match s.action {
            Action::Loop { .. } => 'a',
            Action::LoopEnd => 'e',
            Action::Wait { ms, .. } => (ms as u8 + 48) as char,
            _ => '?',
        }).collect()
    }

    #[test]
    fn loops_stay_whole() {
        let after = |s: &str, sel: &[usize], act: &dyn Fn(&mut Doc)| {
            let mut d = looped(s);
            d.sel = sel.iter().copied().collect();
            act(&mut d);
            assert!(d.sel.iter().all(|i| *i < d.steps().len()));
            drawn(&d)
        };
        let wrap = |empty| move |d: &mut Doc| { d.wrap(Some(5), empty); };
        assert_eq!(after("0123", &[1, 2], &wrap(false)), "0a12e3");
        assert_eq!(after("0123", &[1], &wrap(true)), "01ae23");
        assert_eq!(after("0123", &[], &wrap(true)), "0123ae");
        // Halb gewählte Schleifen kommen ganz hinein.
        assert_eq!(after("0a1e2", &[2, 4], &wrap(false)), "0aa1e2e");
        assert_eq!(after("0a1e2", &[0, 1], &wrap(false)), "a0a1ee2");
        let del = |d: &mut Doc| { d.remove_selected(); };
        assert_eq!((after("0a1e2", &[1], &del), after("0a1e2", &[3], &del)), ("012".into(), "012".into()));
        assert_eq!((after("0a1e2", &[2], &del), after("0e1", &[1], &del)), ("0ae2".into(), "01".into()));
        let twice = |d: &mut Doc| d.duplicate_selected();
        assert_eq!((after("0a1e2", &[1], &twice), after("0a1e2", &[3], &twice)), ("0a1ea1e2".into(), "0a1ea1e2".into()));
        let to = |n: usize| move |d: &mut Doc| d.move_selected(n);
        assert_eq!((after("0a1e2", &[1], &to(5)), after("0a1e2", &[3], &to(5))), ("02a1e".into(), "0a12e".into()));
        // Das Ende kommt nie vor den Anfang, und eine Schleife nie in sich selbst.
        assert_eq!((after("0a1e2", &[3], &to(0)), after("0a1e2", &[1], &to(3))), ("0a1e2".into(), "0a1e2".into()));
        // Ein- und ausschalten gilt für beide Enden.
        let mut d = looped("0a1e2");
        d.select_only(3);
        d.toggle_selected();
        assert_eq!(d.steps().iter().map(|s| s.enabled).collect::<Vec<_>>(), [true, false, true, false, true]);
        assert_eq!(depths(looped("0a1a2ee3a4").steps()), [0, 0, 1, 1, 2, 1, 0, 0, 0, 1]);
    }

    #[test]
    fn undo_groups_typing_and_is_limited() {
        let mut d = doc(1);
        for s in ["B", "Bo", "Bot"] {
            d.change(5, |m| m.name = s.into());
        }
        d.change(0, |m| m.repeat.count = 3);
        assert!(!d.change(0, |m| m.repeat.count = 3));
        assert!(d.undo() && d.mac().repeat.count == 1);
        assert!(d.undo() && d.mac().name == "A");
        assert!(!d.undo());
        assert!(d.redo() && d.mac().name == "Bot");
        // Nach dem Zurücknehmen beginnt eine neue Gruppe.
        d.change(5, |m| m.name = "Neu".into());
        assert!(!d.can_redo());
        assert!(d.undo() && d.mac().name == "Bot");
        // Nach einer Pause ebenfalls.
        d.change(6, |m| m.name = "x".into());
        d.touched = Instant::now().checked_sub(GROUP_GAP).unwrap();
        d.change(6, |m| m.name = "xy".into());
        assert!(d.undo() && d.mac().name == "x");
        for i in 0..150 {
            d.change(0, |m| m.repeat.count = i + 10);
        }
        assert_eq!(d.undo.len(), UNDO_MAX);
    }

    #[test]
    fn deleted_macro_comes_back() {
        let mut d = Doc::new(vec![Macro::new("A"), Macro::new("B"), Macro::new("C")], "");
        let id = d.macros[1].id.clone();
        d.open(2);
        d.delete_macro(1);
        assert_eq!((d.macros.len(), d.mac().name.as_str()), (2, "C"));
        assert!(d.dirty.contains(&id));
        d.undo();
        assert_eq!((d.macros[1].id.as_str(), d.cur), (id.as_str(), 1));
        d.redo();
        assert_eq!(d.macros.len(), 2);
    }

    #[test]
    fn last_macro_is_replaced_by_empty_one() {
        let mut d = doc(2);
        d.delete_macro(0);
        assert_eq!((d.macros.len(), d.steps().len()), (1, 0));
        d.undo();
        assert_eq!((d.macros.len(), d.steps().len()), (1, 2));
        // Ein inzwischen benutzter Lückenfüller bleibt.
        d.delete_macro(0);
        d.macros[0].tracks[0].steps.push(wait(1));
        d.undo();
        assert_eq!(d.macros.len(), 2);
    }

    #[test]
    fn copies_keep_branch_links_but_not_the_hotkey() {
        let mut d = doc(0);
        d.add_track(TrackMode::OnCall);
        let run = Some(d.trk().id.clone());
        let sight = Sight::Color { x: 0, y: 0, rgb: [0; 3], tolerance: 0 };
        let cases = vec![Case { sight, found: Found::Nothing, run }];
        d.open_track(0);
        d.insert(vec![Step::new(Action::Branch(BranchStep { cases, timeout_ms: None, missing: Missing::Stop }), 0)]);
        d.change(0, |m| (m.hotkey, m.plan.on) = (Some(0x75), true));
        d.duplicate_macro(0);
        d.duplicate_macro(0);
        assert!(!d.mac().plan.on);
        assert_eq!(d.macros.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["A", "A Kopie 2", "A Kopie"]);
        assert!(d.mac().hotkey.is_none() && d.macros[0].id != d.macros[1].id);
        assert!(!broken(d.mac(), &d.steps()[0].action));
        d.delete_track(1);
        assert!(broken(d.mac(), &d.steps()[0].action));
        d.undo();
        assert!(!broken(d.mac(), &d.steps()[0].action));
    }

    #[test]
    fn tracks_are_numbered_and_switchable() {
        let mut d = doc(1);
        d.add_track(TrackMode::Side);
        d.add_track(TrackMode::Side);
        assert_eq!((d.track, d.trk().name.as_str()), (2, "Nebenbei 2"));
        d.switch_track(2);
        assert_eq!((d.trk().name.as_str(), d.trk().mode), ("Auf Abruf 1", TrackMode::OnCall));
        d.change(0, |m| m.tracks[1].name = "Tasten".into());
        d.switch_track(1);
        assert_eq!(d.mac().tracks[1].name, "Tasten");
        d.delete_track(0);
        assert_eq!(d.mac().tracks.len(), 3);
        d.delete_track(2);
        assert_eq!((d.track, d.mac().tracks.len()), (1, 2));
    }

    #[test]
    fn import_replaces_same_id_and_first_filler() {
        let mut d = Doc::new(vec![], "");
        let mut m = Macro::new("Neu");
        d.import(m.clone());
        assert_eq!((d.macros.len(), d.mac().name.as_str()), (1, "Neu"));
        m.name = "Neuer".into();
        d.import(m.clone());
        assert_eq!((d.macros.len(), d.mac().name.as_str()), (1, "Neuer"));
        d.undo();
        assert_eq!(d.mac().name, "Neu");
        d.import(Macro::new("Zwei"));
        assert_eq!((d.macros.len(), d.cur), (2, 1));
        assert_eq!(d.lookup("neu").map(|x| x.id.clone()), Some(m.id.clone()));
        assert_eq!(d.lookup(&m.id).map(|x| x.name.as_str()), Some("Neu"));
        assert!(d.lookup("fehlt").is_none());
    }

    #[test]
    fn renaming_an_image_reaches_undo_history() {
        let image = |f: &str| {
            Step::new(
                Action::Image(ImageStep {
                    file: f.into(),
                    accuracy: 0.9,
                    area: None,
                    wait_for: WaitFor::Appear,
                    found: Found::Click,
                    offset: (0, 0),
                    all: false,
                    any_size: false,
                    timeout_ms: None,
                    missing: Missing::Stop,
                }),
                0,
            )
        };
        let mut d = doc(0);
        d.insert(vec![image("a.png")]);
        d.remove_selected();
        assert!(d.users("a.png").is_empty());
        d.rename_image("a.png", "b.png");
        d.undo();
        assert_eq!((d.users("b.png"), d.users("a.png")), (vec!["A".to_string()], vec![]));
    }

    #[test]
    fn time_fields() {
        assert_eq!(split_hms(5400), (1, 30, 0));
        assert_eq!(join_hms(1, 30, 5), 5405);
        assert_eq!(join_hms(0, 0, 0), 1);
        let (h, m, s) = split_hms(99 * 3600 + 59 * 60 + 59);
        assert_eq!(join_hms(h, m, s), 359_999);
    }
}
