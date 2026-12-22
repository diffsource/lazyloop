//! Protokoll der Wiedergabe: eine Textdatei, die sich selbst klein hält.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX: u64 = 2 * 1024 * 1024;

struct Inner {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
    on: bool,
    error: Option<String>,
}

/// Darf aus jedem Thread beschrieben werden.
#[derive(Clone)]
pub struct Log(Arc<Mutex<Inner>>);

impl Log {
    pub fn new(root: &Path) -> Log {
        Self::with_max(root, MAX)
    }

    fn with_max(root: &Path, max: u64) -> Log {
        let path = root.join("protokoll").join("lazyloop.log");
        Log(Arc::new(Mutex::new(Inner { path, file: None, size: 0, max, on: true, error: None })))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_on(&self, on: bool) {
        self.lock().on = on;
    }

    pub fn line(&self, text: &str) {
        let mut l = self.lock();
        if l.on {
            let t = unsafe { GetLocalTime() };
            let stamp = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
            l.error = l.write(&format!("{stamp} {}\n", text.replace(['\r', '\n'], " "))).err().map(|e| e.to_string());
        }
    }

    /// Grund, warum gerade nichts geschrieben werden kann.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// Die letzten n Zeilen, neueste zuerst.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let path = self.lock().path.clone();
        let mut out = last_lines(&path, n);
        if out.len() < n {
            out.extend(last_lines(&path.with_extension("alt"), n - out.len()));
        }
        out
    }
}

impl Inner {
    fn write(&mut self, s: &str) -> std::io::Result<()> {
        if self.size + s.len() as u64 > self.max {
            // Unter Windows lässt sich eine offene Datei nicht umbenennen.
            self.file = None;
            std::fs::rename(&self.path, self.path.with_extension("alt"))?;
        }
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let f = OpenOptions::new().create(true).append(true).open(&self.path)?;
            self.size = f.metadata()?.len();
            self.file = Some(f);
        }
        if let Some(f) = &mut self.file {
            if let Err(e) = f.write_all(s.as_bytes()) {
                self.file = None;
                return Err(e);
            }
            self.size += s.len() as u64;
        }
        Ok(())
    }
}

fn last_lines(path: &Path, n: usize) -> Vec<String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        // 400 Zeichen je Zeile reichen reichlich.
        f.seek(SeekFrom::Start(len.saturating_sub(n as u64 * 400)))?;
        let mut b = vec![];
        f.read_to_end(&mut b)?;
        Ok(b)
    };
    let Ok(b) = read() else { return vec![] };
    let text = String::from_utf8_lossy(&b);
    text.lines().rev().filter(|l| !l.is_empty()).take(n).map(|l| l.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("lazyloop-log-{}", crate::model::new_id()));
        let log = Log::with_max(&dir, 400);
        for i in 0..20 {
            log.line(&format!("Zeile {i}\nmit Umbruch"));
        }
        assert_eq!(log.error(), None);
        let t = log.tail(5);
        assert_eq!(t.len(), 5);
        assert!(t[0].ends_with("Zeile 19 mit Umbruch") && t[4].ends_with("Zeile 15 mit Umbruch"), "{t:?}");
        let size = |f: &str| std::fs::metadata(dir.join("protokoll").join(f)).unwrap().len();
        assert!(size("lazyloop.log") <= 400 && size("lazyloop.alt") <= 400);
        log.set_on(false);
        log.line("still");
        assert!(!log.tail(1)[0].contains("still"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
