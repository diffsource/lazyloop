//! Gespeicherte Configs: fertige Makros samt Bildern als .lazyloop-Dateien im Ordner `configs`.

use crate::app::*;
use crate::doc::free_name;
use crate::lang::{plural, tr};
use crate::model::*;
use crate::player::seconds_today;
use crate::stats;
use std::path::PathBuf;
use std::time::SystemTime;

pub struct Config {
    /// Dateiname mit Endung.
    pub file: String,
    /// Makro und Namen seiner Bilder. None: Die Datei ist nicht lesbar.
    pub inside: Option<(Macro, Vec<String>)>,
    /// Tag, an dem sie gespeichert wurde, "2026-01-31".
    pub day: String,
    at: SystemTime,
}

/// Dateiname ohne Endung.
pub fn stem(file: &str) -> &str {
    file.strip_suffix(".lazyloop").unwrap_or(file)
}

/// Der Kalendertag, der so viele Sekunden zurückliegt.
fn day_of(age: u64, today: u64) -> String {
    let n = if age <= today { 0 } else { 1 + (age - today) / 86_400 };
    stats::back(&stats::today(), n as u32)
}

impl App {
    /// Liest den Ordner neu, das Neueste zuerst.
    pub fn refresh_configs(&mut self) {
        let mut v: Vec<Config> = std::fs::read_dir(self.store.configs())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().and_then(|m| m.modified()).ok()?)))
            .filter(|(n, _)| n.ends_with(".lazyloop"))
            .map(|(file, at)| {
                let age = at.elapsed().map_or(0, |d| d.as_secs());
                Config { inside: self.store.peek(&self.store.config(&file)).ok(), file, day: day_of(age, seconds_today()), at }
            })
            .collect();
        v.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.file.cmp(&b.file)));
        self.configs = v;
        if self.config.as_ref().is_some_and(|c| !self.configs.iter().any(|x| x.file == *c)) {
            self.select_config(None);
        }
    }

    pub fn select_config(&mut self, file: Option<String>) {
        self.config_name = file.as_deref().map_or(String::new(), |f| stem(f).to_string());
        self.config = file;
    }

    fn free_config(&self, name: &str) -> String {
        free_name(name, |n| self.store.config(&format!("{n}.lazyloop")).exists()) + ".lazyloop"
    }

    /// Legt das Makro als neue Config ab. Eine vorhandene gleichen Namens bleibt, wie sie ist.
    pub fn save_config(&mut self, i: usize) {
        let Some(m) = self.doc.macros.get(i) else { return };
        if m.tracks.iter().all(|t| t.steps.is_empty()) {
            return self.say(Tone::Info, tr("Dieses Makro ist noch leer, da gibt es nichts zu speichern."));
        }
        let name = clean_name(&m.name).unwrap_or_else(|| tr("Makro").into());
        self.write_config(i, self.free_config(&name), None);
    }

    /// Ersetzt die gewählte Config durch das, was gerade in der Makroliste steht.
    pub fn update_config(&mut self) {
        let Some(c) = self.config.as_ref().and_then(|f| self.configs.iter().find(|c| c.file == *f)) else { return };
        let Some((m, _)) = &c.inside else { return };
        let Some(i) = self.doc.macros.iter().position(|x| x.id == m.id) else { return };
        let file = c.file.clone();
        let old = std::fs::read(self.store.config(&file)).ok();
        self.write_config(i, file, old);
    }

    fn write_config(&mut self, i: usize, file: String, old: Option<Vec<u8>>) {
        match self.store.export(&self.doc.macros[i], &self.store.config(&file)) {
            Ok(()) => {
                self.view = View::Configs;
                self.refresh_configs();
                let act = old.map(|o| (tr("Rückgängig"), Act::Config(file.clone(), o)));
                self.show(Tone::Good, tf!("„{}“ ist in den Configs gespeichert.", stem(&file)), act);
                self.select_config(Some(file));
            }
            Err(e) => self.say(Tone::Bad, tf!("Speichern hat nicht geklappt: {} Fehlt vielleicht ein Bild im Makro?", e)),
        }
    }

    /// Macht das Ersetzen einer Config rückgängig.
    pub fn restore_config(&mut self, file: &str, data: &[u8]) {
        if let Err(e) = std::fs::write(self.store.config(file), data) {
            self.say(Tone::Bad, tf!("Speichern hat nicht geklappt: {}", e));
        }
        self.refresh_configs();
    }

    /// Holt das Makro aus der Config in die Liste. Ist es schon da, tritt der gespeicherte Stand an seine Stelle.
    pub fn load_config(&mut self, file: &str) {
        let known = self.configs.iter().find(|c| c.file == file).and_then(|c| c.inside.as_ref());
        let again = known.is_some_and(|(m, _)| self.doc.find(&m.id).is_some());
        match self.bring(&self.store.config(file)) {
            Ok((_, name, note)) => {
                self.log.line(&tf!("Config geladen: {}", name));
                let act = again.then(|| (tr("Rückgängig"), Act::Undo));
                self.show(Tone::Good, tf!("„{}“ ist geladen.{}", name, note), act);
            }
            Err(e) => self.say(Tone::Bad, tf!("Diese Datei ließ sich nicht öffnen: {}", e)),
        }
    }

    /// Kopiert Dateien in den Ordner, ohne sie zu laden.
    pub fn add_configs(&mut self, paths: &[PathBuf]) {
        let (mut last, mut good, mut bad) = (None, 0, 0);
        for p in paths {
            let name = p.file_stem().and_then(|s| s.to_str()).and_then(clean_name).unwrap_or_else(|| tr("Makro").into());
            let file = self.free_config(&name);
            // Den Inhalt neu schreiben statt die Datei zu kopieren: So zählt sie als gerade gespeichert.
            let copy = |_| std::fs::write(self.store.config(&file), std::fs::read(p)?);
            match self.store.peek(p).and_then(copy) {
                Ok(()) => {
                    last = Some(file);
                    good += 1;
                }
                Err(_) => bad += 1,
            }
        }
        self.refresh_configs();
        if last.is_some() {
            self.view = View::Configs;
            self.select_config(last);
        }
        match (good, bad) {
            (0, 0) => {}
            (_, 0) => self.say(Tone::Good, tf!("{} hinzugefügt.", plural(good, "Config|Configs"))),
            (0, _) => self.say(Tone::Bad, tr("Das hat nicht geklappt. Die Datei ist beschädigt oder stammt aus einer neueren Version.")),
            _ => self.say(Tone::Info, tf!("{} hinzugefügt, {} nicht lesbar.", plural(good, "Config|Configs"), bad)),
        }
    }

    pub fn rename_config(&mut self) {
        let Some(old) = self.config.clone() else { return };
        let name = clean_name(stem(self.config_name.trim()));
        let new = name.map(|n| n + ".lazyloop").filter(|n| *n != old);
        let Some(new) = new else { return self.select_config(Some(old)) };
        let taken = self.store.config(&new).exists() && !new.eq_ignore_ascii_case(&old);
        if taken {
            self.say(Tone::Bad, tf!("„{}“ gibt es schon. Nimm einen anderen Namen.", stem(&new)));
            return self.select_config(Some(old));
        }
        match std::fs::rename(self.store.config(&old), self.store.config(&new)) {
            Ok(()) => {
                self.config = Some(new.clone());
                self.refresh_configs();
                self.select_config(Some(new));
            }
            Err(e) => {
                self.say(Tone::Bad, tf!("Umbenennen hat nicht geklappt: {}", e));
                self.select_config(Some(old));
            }
        }
    }

    pub fn config_trashed(&mut self, file: &str, ok: bool) {
        self.refresh_configs();
        if ok {
            self.say(Tone::Info, tf!("„{}“ liegt jetzt im Papierkorb.", stem(file)));
        } else {
            self.say(Tone::Bad, tr("Die Config ließ sich nicht löschen. Vielleicht ist sie noch in einem anderen Programm offen."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut a = App::demo_in(&std::env::temp_dir().join(format!("lazyloop-configs-{}", new_id())));
        a.flush();
        a
    }

    fn says(a: &App, s: &str) -> bool {
        a.toast.as_ref().is_some_and(|t| t.text.contains(s))
    }

    #[test]
    fn save_change_load_and_undo() {
        let mut a = app();
        a.save_config(0);
        assert_eq!((a.view, a.config.as_deref()), (View::Configs, Some("Bericht bestätigen.lazyloop")));
        let (m, pics) = a.configs[0].inside.as_ref().unwrap();
        assert_eq!((m, pics.len()), (&a.doc.macros[0], 2));
        assert_eq!(a.configs[0].day, stats::today());

        // Geändertes Makro: Laden holt den alten Stand zurück und lässt sich rückgängig machen.
        let saved = a.doc.macros[0].clone();
        a.doc.open(0);
        a.doc.change(0, |m| m.tracks[0].steps.truncate(2));
        a.load_config("Bericht bestätigen.lazyloop");
        assert_eq!((a.view, a.doc.macros.len(), &a.doc.macros[0]), (View::Macro, 4, &saved));
        assert!(matches!(a.toast.as_ref().unwrap().act, Some((_, Act::Undo))));
        assert!(a.doc.undo());
        assert_eq!(a.doc.macros[0].tracks[0].steps.len(), 2);

        // Noch einmal speichern ergibt eine zweite Config, Ersetzen ändert die gewählte.
        a.save_config(0);
        assert_eq!(a.configs.len(), 2);
        a.select_config(Some("Bericht bestätigen.lazyloop".into()));
        a.update_config();
        let steps = |a: &App| a.configs.iter().map(|c| c.inside.as_ref().unwrap().0.tracks[0].steps.len()).sum::<usize>();
        assert_eq!((a.configs.len(), steps(&a)), (2, 4));
        let Some((_, Act::Config(file, old))) = a.toast.take().unwrap().act else { panic!() };
        a.restore_config(&file, &old);
        assert_eq!(steps(&a), 2 + saved.tracks[0].steps.len());

        // Gelöschtes Makro kommt als neues zurück.
        a.doc.delete_macro(0);
        a.load_config("Bericht bestätigen.lazyloop");
        assert_eq!((a.doc.macros.len(), a.doc.mac().name.as_str()), (4, "Bericht bestätigen"));
        a.save_config(a.doc.macros.iter().position(|m| m.name == "Neues Makro").unwrap());
        assert!(says(&a, "noch leer") && a.configs.len() == 2);
        std::fs::remove_dir_all(&a.store.root).unwrap();
    }

    #[test]
    fn files_are_added_renamed_and_checked() {
        let (mut a, b) = (app(), app());
        let (file, junk) = (b.store.root.join("Von Freunden.lazyloop"), b.store.root.join("kaputt.lazyloop"));
        b.store.export(&b.doc.macros[1], &file).unwrap();
        std::fs::write(&junk, "nichts").unwrap();
        let n = a.doc.macros.len();
        a.open_view(View::Configs);
        a.dropped(vec![file.clone(), junk.clone()]);
        assert_eq!((a.configs.len(), a.doc.macros.len(), a.view), (1, n, View::Configs));
        assert!(says(&a, "1 nicht lesbar"));
        a.add_configs(&[junk.clone()]);
        assert!(says(&a, "beschädigt") && a.configs.len() == 1);
        a.add_configs(&[file]);
        assert_eq!(a.config.as_deref(), Some("Von Freunden 2.lazyloop"));

        // Vergebener, unmöglicher und neuer Name
        for (name, want) in [("Von Freunden", "Von Freunden 2"), (" .. ", "Von Freunden 2"), ("Boss: Runde?.lazyloop", "Boss Runde")] {
            a.config_name = name.into();
            a.rename_config();
            assert_eq!((a.config.as_deref().map(stem), a.config_name.as_str()), (Some(want), want));
        }
        // Was nicht lesbar ist, steht trotzdem in der Liste.
        std::fs::copy(&junk, a.store.config("kaputt.lazyloop")).unwrap();
        a.refresh_configs();
        assert!(a.configs.iter().any(|c| c.file == "kaputt.lazyloop" && c.inside.is_none()));
        a.load_config("kaputt.lazyloop");
        assert_eq!(a.doc.macros.len(), n);
        std::fs::remove_file(a.store.config("Boss Runde.lazyloop")).unwrap();
        a.config_trashed("Boss Runde.lazyloop", true);
        assert!(a.config.is_none() && a.configs.len() == 2);
        for x in [&a, &b] {
            std::fs::remove_dir_all(&x.store.root).unwrap();
        }
    }

    #[test]
    fn age_becomes_a_calendar_day() {
        let day = |age, today| day_of(age, today);
        assert_eq!(day(3_600, 3_600), stats::today());
        assert_eq!(day(3_601, 3_600), stats::back(&stats::today(), 1));
        assert_eq!(day(3_600 + 86_400, 3_600), stats::back(&stats::today(), 2));
    }
}
