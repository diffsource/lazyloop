//! Neue Versionen von GitHub: suchen, laden, prüfen und an die Stelle der laufenden exe legen.
//!
//! Windows lässt eine laufende exe umbenennen, aber nicht löschen. Die alte heißt deshalb bis zum
//! nächsten Start "LazyLoop.exe.old".

use crate::lang::tr;
use crate::phone::{offline, open, Address};
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

const NEWEST: &str = "https://api.github.com/repos/diffsource/lazyloop/releases/latest";
/// Nur von hier kommt eine neue exe.
const FILES: &str = "https://github.com/diffsource/lazyloop/releases/download/";
const NAME: &str = "LazyLoop.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX: usize = 64 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Update {
    #[default]
    Unknown,
    Search,
    Load(String),
    /// Es gibt nichts Neueres.
    Current,
    /// Liegt bereit und gilt ab dem nächsten Start.
    Ready(String),
    Failed(String),
}

impl Update {
    pub fn busy(&self) -> bool {
        matches!(self, Update::Search | Update::Load(_))
    }
}

/// Sucht eine neuere Version und legt sie bereit. `tell` erfährt jeden Stand, der letzte ist nie `busy`.
pub fn run(tell: impl Fn(Update)) {
    let exe = std::env::current_exe().map_err(|_| stuck());
    let r = exe.and_then(|exe| renew(NEWEST, FILES, VERSION, &exe, &tell));
    tell(match r {
        Ok(Some(v)) => Update::Ready(v),
        Ok(None) => Update::Current,
        Err(e) => Update::Failed(e),
    });
}

fn renew(newest: &str, files: &str, now: &str, exe: &Path, tell: &dyn Fn(Update)) -> Result<Option<String>, String> {
    let json = get(newest, 4 << 20)?;
    let Some(r) = Release::newer(&json, files, now)? else { return Ok(None) };
    tell(Update::Load(r.version.clone()));
    let data = get(&r.url, MAX)?;
    if sha256(&data) != Some(r.sha) || !data.starts_with(b"MZ") {
        return Err(tr("Die neue Version kam beschädigt an. Es bleibt alles, wie es ist.").into());
    }
    swap(exe, &data).map_err(|_| stuck())?;
    Ok(Some(r.version))
}

fn stuck() -> String {
    tr("LazyLoop darf in seinem Ordner nichts ändern. Leg die exe zum Beispiel unter Dokumente ab.").into()
}

struct Release {
    version: String,
    url: String,
    sha: [u8; 32],
}

impl Release {
    /// Liest die Antwort von GitHub. None: Es ist nichts Neueres dabei.
    fn newer(json: &[u8], files: &str, now: &str) -> Result<Option<Release>, String> {
        let odd = || tr("GitHub hat etwas Unerwartetes geantwortet. Versuch es später noch einmal.").to_string();
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| odd())?;
        let version = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v');
        let new = number(version).ok_or_else(odd)?;
        if Some(new) <= number(now) {
            return Ok(None);
        }
        // Ein frisches Release kann kurz noch ohne Datei dastehen, dann klappt es beim nächsten Mal.
        let Some(a) = v["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == NAME)) else { return Ok(None) };
        let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(files)).ok_or_else(odd)?;
        let sha = a["digest"].as_str().and_then(|d| unhex(d.strip_prefix("sha256:")?)).ok_or_else(odd)?;
        Ok(Some(Release { version: version.into(), url: url.into(), sha }))
    }
}

/// "1.12.0" als vergleichbare Zahlen.
fn number(v: &str) -> Option<[u32; 3]> {
    let mut n = v.split('.').map(|p| p.parse().ok());
    let out = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(out)
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok().then_some(out)
}

/// Lädt eine Adresse. Weiterleitungen gehen nur von https zu https, das ist bei WinHTTP so voreingestellt.
fn get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let to = Address::parse(url).ok_or_else(offline)?;
    match request(&to, max) {
        Ok((200, data)) => Ok(data),
        Ok((code, _)) => Err(tf!("GitHub hat mit Fehler {} geantwortet. Versuch es später noch einmal.", code)),
        Err(()) => Err(offline()),
    }
}

/// Antwortcode und Inhalt, Err heißt keine Verbindung oder zu groß.
fn request(to: &Address, max: usize) -> Result<(u32, Vec<u8>), ()> {
    let r = open(to, w!("GET"))?;
    unsafe {
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(|_| ())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| ())?;
        let (mut code, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some(&mut code as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut()).map_err(|_| ())?;
        let (mut out, mut buf) = (vec![], vec![0u8; 64 << 10]);
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).map_err(|_| ())?;
            if n == 0 {
                return Ok((code, out));
            }
            out.extend(&buf[..n as usize]);
            if out.len() > max {
                return Err(());
            }
        }
    }
}

fn beside(exe: &Path, end: &str) -> PathBuf {
    let mut s = exe.as_os_str().to_owned();
    s.push(end);
    s.into()
}

/// Legt die neue exe an die Stelle der alten. Geht etwas schief, bleibt die alte an ihrem Platz.
fn swap(exe: &Path, data: &[u8]) -> std::io::Result<()> {
    let (new, old) = (beside(exe, ".new"), beside(exe, ".old"));
    let write = || {
        let mut f = fs::File::create(&new)?;
        f.write_all(data)?;
        f.sync_all()
    };
    let _ = fs::remove_file(&old);
    let r = write().and_then(|_| patient(exe, &old)).and_then(|_| {
        patient(&new, exe).inspect_err(|_| {
            let _ = patient(&old, exe);
        })
    });
    if r.is_err() {
        let _ = fs::remove_file(&new);
    }
    r
}

/// Virenscanner halten frische Dateien gern kurz fest.
fn patient(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut left = if cfg!(test) { 1 } else { 20 };
    loop {
        match fs::rename(from, to) {
            Err(_) if left > 0 => left -= 1,
            r => return r,
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Räumt die alte exe weg, sobald sie nicht mehr läuft.
pub fn tidy() {
    let Ok(old) = std::env::current_exe().map(|e| beside(&e, ".old")) else { return };
    for _ in 0..40 {
        if !old.exists() || fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Startet die exe an diesem Platz. Lässt Windows die neue nicht zu, kommt die alte zurück.
pub fn relaunch(args: &[&str]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let go = || std::process::Command::new(&exe).args(args).spawn().is_ok();
    go() || (take_back(&exe).is_ok() && go())
}

fn take_back(exe: &Path) -> std::io::Result<()> {
    let old = beside(exe, ".old");
    fs::metadata(&old)?;
    fs::remove_file(exe)?;
    patient(&old, exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::new_id;
    use std::cell::RefCell;
    use std::io::Read;
    use std::net::TcpListener;

    /// Antwortet auf jede Anfrage mit dem Inhalt zu diesem Pfad.
    fn server(files: impl FnOnce(&str) -> Vec<(&'static str, u32, Vec<u8>)>, times: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
        let files = files(&base);
        let j = std::thread::spawn(move || {
            (0..times)
                .map(|_| {
                    let (mut s, _) = l.accept().unwrap();
                    let (mut got, mut buf) = (vec![], [0u8; 4096]);
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = s.read(&mut buf).unwrap();
                        got.extend(&buf[..n]);
                    }
                    let head = String::from_utf8_lossy(&got).to_string();
                    let path = head.split(' ').nth(1).unwrap().trim_start_matches('/').to_string();
                    let (code, body) = files.iter().find(|f| f.0 == path).map_or((404, &[][..]), |f| (f.1, &f.2[..]));
                    // Eine Weiterleitung trägt ihr Ziel im Inhalt.
                    let to = if code == 302 { format!("Location: {}\r\n", String::from_utf8_lossy(body)) } else { String::new() };
                    write!(s, "HTTP/1.1 {code} X\r\n{to}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                    let _ = s.write_all(body);
                    head
                })
                .collect()
        });
        (base, j)
    }

    fn release(version: &str, url: &str, data: &[u8]) -> Vec<u8> {
        let hex: String = sha256(data).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        let asset = |name: &str| serde_json::json!({ "name": name, "digest": format!("sha256:{hex}"), "browser_download_url": url });
        serde_json::json!({ "tag_name": format!("v{version}"), "assets": [asset("THIRD-PARTY.txt"), asset(NAME)] }).to_string().into_bytes()
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Dir {
            let d = std::env::temp_dir().join(format!("lazyloop-update-{}", new_id()));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join(NAME), b"MZ alt").unwrap();
            Dir(d)
        }
        fn exe(&self) -> PathBuf {
            self.0.join(NAME)
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<_> = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn versions_and_hashes() {
        assert!(number("1.10.0") > number("1.9.9") && number("2.0.0") > number("1.99.99"));
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.0-beta", "-1.2.3"] {
            assert_eq!(number(bad), None, "{bad}");
        }
        assert!(number(VERSION).is_some());
        let abc = unhex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(abc.is_some() && sha256(b"abc") == abc);
        assert_eq!((unhex("ba78"), unhex(&"ä".repeat(32)), unhex(&"g".repeat(64))), (None, None, None));
    }

    #[test]
    fn only_newer_ones_from_the_right_place() {
        let files = "https://github.com/diffsource/lazyloop/releases/download/";
        let good = format!("{files}v1.2.0/LazyLoop.exe");
        let find = |v: &str, url: &str| Release::newer(&release(v, url, b"MZ"), files, "1.1.0").map(|r| r.map(|r| r.version));
        assert_eq!(find("1.2.0", &good), Ok(Some("1.2.0".into())));
        assert_eq!((find("1.1.0", &good), find("1.0.9", &good)), (Ok(None), Ok(None)));
        assert!(find("1.2.0", "https://example.org/LazyLoop.exe").is_err() && find("neu", &good).is_err());
        // Noch ohne Datei, ohne Prüfsumme, Unsinn
        assert!(matches!(Release::newer(br#"{"tag_name":"v9.0.0","assets":[]}"#, files, "1.1.0"), Ok(None)));
        let bare = format!(r#"{{"tag_name":"v9.0.0","assets":[{{"name":"LazyLoop.exe","browser_download_url":"{good}"}}]}}"#);
        assert!(Release::newer(bare.as_bytes(), files, "1.1.0").is_err());
        assert!(Release::newer(b"<html>", files, "1.1.0").is_err());
    }

    #[test]
    fn new_version_takes_the_place_of_the_old() {
        let data: Vec<u8> = b"MZ neu".iter().copied().cycle().take(300_000).collect();
        let body = data.clone();
        let pages = move |base: &str| {
            let to = format!("{base}ablage/x").into_bytes();
            vec![("neueste", 200, release("1.2.0", &format!("{base}v1.2.0/LazyLoop.exe"), &body)), ("v1.2.0/LazyLoop.exe", 302, to), ("ablage/x", 200, body)]
        };
        let (base, j) = server(pages, 3);
        let d = Dir::new();
        fs::write(beside(&d.exe(), ".old"), b"von vorgestern").unwrap();
        let seen = RefCell::new(vec![]);
        let r = renew(&format!("{base}neueste"), &base, "1.1.0", &d.exe(), &|u| seen.borrow_mut().push(u));
        assert_eq!(r, Ok(Some("1.2.0".into())));
        assert_eq!(seen.into_inner(), [Update::Load("1.2.0".into())]);
        assert!(fs::read(d.exe()).unwrap() == data);
        assert_eq!(fs::read(beside(&d.exe(), ".old")).unwrap(), b"MZ alt");
        assert_eq!(d.names(), ["LazyLoop.exe", "LazyLoop.exe.old"]);
        let heads = j.join().unwrap();
        assert!(heads.iter().all(|h| h.contains("User-Agent: LazyLoop\r\n")), "{heads:?}");
        // Lässt sich die neue nicht starten, kommt die alte zurück.
        take_back(&d.exe()).unwrap();
        assert_eq!((fs::read(d.exe()).unwrap(), d.names()), (b"MZ alt".to_vec(), vec!["LazyLoop.exe".to_string()]));
        assert!(take_back(&d.exe()).is_err() && d.exe().exists());
    }

    #[test]
    fn trouble_leaves_everything_as_it_was() {
        let d = Dir::new();
        let same = |d: &Dir| fs::read(d.exe()).unwrap() == b"MZ alt" && d.names() == ["LazyLoop.exe"];
        // Andere Bytes als angekündigt
        let (base, j) = server(|b| vec![("neueste", 200, release("1.2.0", &format!("{b}x"), b"MZ neu")), ("x", 200, b"MZ boese".to_vec())], 2);
        assert!(renew(&format!("{base}neueste"), &base, "1.1.0", &d.exe(), &|_| {}).unwrap_err().contains("beschädigt"));
        j.join().unwrap();
        assert!(same(&d));
        // Prüfsumme stimmt, aber es ist kein Programm
        let (base, j) = server(|b| vec![("neueste", 200, release("1.2.0", &format!("{b}x"), b"<html>")), ("x", 200, b"<html>".to_vec())], 2);
        assert!(renew(&format!("{base}neueste"), &base, "1.1.0", &d.exe(), &|_| {}).is_err());
        j.join().unwrap();
        // Fehler vom Server, dann gar keiner da
        let (base, j) = server(|_| vec![("neueste", 403, vec![])], 1);
        assert!(renew(&format!("{base}neueste"), &base, "1.1.0", &d.exe(), &|_| {}).unwrap_err().contains("403"));
        j.join().unwrap();
        assert_eq!(renew("http://127.0.0.1:9/neueste", "http://127.0.0.1:9/", "1.1.0", &d.exe(), &|_| {}), Err(offline()));
        assert!(same(&d));
        // Die alte exe hält jemand fest: Der Tausch wird rückgängig gemacht.
        use std::os::windows::fs::OpenOptionsExt;
        let hold = fs::OpenOptions::new().read(true).share_mode(1).open(d.exe()).unwrap();
        assert!(swap(&d.exe(), b"MZ neu").is_err());
        drop(hold);
        assert!(same(&d));
    }
}
