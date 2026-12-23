//! Nachrichten aufs Handy, über einen Discord-Webhook oder ntfy. Die Adresse ist geheim und taucht
//! deshalb in keiner Meldung auf.

use crate::lang::tr;
use crate::model::b64_encode;
use std::ffi::c_void;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

pub struct Note {
    pub url: String,
    pub text: String,
    /// Fertiges PNG.
    pub photo: Option<Vec<u8>>,
    /// Bei Netzproblemen mehrmals versuchen, außer jemand wartet gerade auf die Antwort.
    pub retry: bool,
    /// Erfährt, ob es geklappt hat.
    pub done: Option<Box<dyn FnOnce(Result<(), String>) + Send>>,
}

/// Verschickt der Reihe nach auf einem eigenen Thread.
#[derive(Clone)]
pub struct Phone(SyncSender<Note>);

/// So viele Nachrichten dürfen warten, der Rest fällt weg.
const QUEUE: usize = 20;
/// Discord bremst ab etwa 30 Nachrichten pro Minute.
const GAP: Duration = Duration::from_secs(2);
/// Sekunden bis zum nächsten Versuch. Zusammen länger, als ein Router zum Neustarten braucht.
const RETRY: [u64; 5] = if cfg!(test) { [0; 5] } else { [3, 15, 60, 300, 900] };

impl Phone {
    pub fn start() -> Phone {
        let (tx, rx) = sync_channel(QUEUE);
        let _ = std::thread::Builder::new().name("handy".into()).spawn(move || work(rx));
        Phone(tx)
    }
    pub fn send(&self, n: Note) {
        if let Err(TrySendError::Full(n) | TrySendError::Disconnected(n)) = self.0.try_send(n) {
            if let Some(f) = n.done {
                f(Err(answer(429)));
            }
        }
    }
}

fn work(rx: Receiver<Note>) {
    let mut last: Option<Instant> = None;
    for n in rx {
        if let Some(rest) = last.and_then(|t| GAP.checked_sub(t.elapsed())) {
            std::thread::sleep(rest);
        }
        let r = deliver(&n);
        last = Some(Instant::now());
        if let Some(f) = n.done {
            f(r);
        }
    }
}

/// Klappt es mit Foto gar nicht, geht wenigstens der Text raus.
fn deliver(n: &Note) -> Result<(), String> {
    let Some(to) = Address::parse(&n.url) else {
        return Err(tr("Diese Adresse passt nicht. Nimm einen Discord-Webhook oder eine ntfy-Adresse, die mit https:// beginnt.").into());
    };
    let (verb, head, body) = compose(&to, &n.text, n.photo.as_deref());
    let mut waits = RETRY.iter();
    loop {
        let code = request(&to, verb, &head, &body);
        match code {
            Ok(200..=299) => return Ok(()),
            Ok(429 | 500..=599) | Err(()) if n.retry => {
                if let Some(s) = waits.next() {
                    std::thread::sleep(Duration::from_secs(*s));
                    continue;
                }
            }
            _ => {}
        }
        if n.photo.is_some() {
            let (verb, head, body) = compose(&to, &n.text, None);
            if matches!(request(&to, verb, &head, &body), Ok(200..=299)) {
                return Ok(());
            }
        }
        return Err(code.map_or_else(|_| offline(), answer));
    }
}

pub fn offline() -> String {
    tr("Keine Verbindung. Prüf dein Internet und versuch es noch einmal.").into()
}

fn answer(code: u32) -> String {
    match code {
        400..=404 => tr("Diese Adresse gibt es nicht mehr. Leg sie neu an und füg sie hier ein.").into(),
        429 => tr("Das waren gerade zu viele Nachrichten. Warte einen Moment.").into(),
        _ => tf!("Der Dienst hat mit Fehler {} geantwortet.", code),
    }
}

#[derive(Debug, PartialEq)]
pub struct Address {
    discord: bool,
    host: String,
    port: u16,
    path: String,
    tls: bool,
}

impl Address {
    pub fn parse(url: &str) -> Option<Address> {
        let url = url.trim();
        let (tls, rest) = match url.strip_prefix("https://") {
            Some(r) => (true, r),
            // Nur für die eigenen Tests: ohne Verschlüsselung nie zu einem anderen Rechner.
            None if cfg!(test) => (false, url.strip_prefix("http://").filter(|r| r.starts_with("127.0.0.1:"))?),
            None => return None,
        };
        let (host, path) = rest.split_once('/')?;
        let (host, port) = match host.split_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (host, 443),
        };
        let clean = |s: &str| s.bytes().all(|b| b.is_ascii_graphic() && !b"\"<>\\^`{|}#".contains(&b));
        let named = host.contains('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
        if !named || path.is_empty() || !clean(path) {
            return None;
        }
        let host = host.to_ascii_lowercase();
        let discord = ["discord.com", "discordapp.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
        if discord && !path.contains("api/webhooks/") {
            return None;
        }
        Some(Address { discord, host, port, path: format!("/{path}"), tls })
    }
}

pub fn valid(url: &str) -> bool {
    Address::parse(url).is_some()
}

/// Name des Dienstes zur Anzeige, ohne den geheimen Teil.
pub fn service(url: &str) -> Option<String> {
    Address::parse(url).map(|a| if a.discord { "Discord".into() } else { a.host })
}

/// Methode, Kopfzeilen und Inhalt.
fn compose(to: &Address, text: &str, photo: Option<&[u8]>) -> (PCWSTR, String, Vec<u8>) {
    let short: String = text.chars().take(1800).collect();
    match (to.discord, photo) {
        (true, None) => (w!("POST"), "Content-Type: application/json\r\n".into(), json(&short)),
        (true, Some(p)) => {
            const LINE: &str = "lazyloop-7d1f0c5a9b";
            let mut b = format!("--{LINE}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n").into_bytes();
            b.extend(json(&short));
            b.extend(format!("\r\n--{LINE}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"lazyloop.png\"\r\nContent-Type: image/png\r\n\r\n").bytes());
            b.extend(p);
            b.extend(format!("\r\n--{LINE}--\r\n").bytes());
            (w!("POST"), format!("Content-Type: multipart/form-data; boundary={LINE}\r\n"), b)
        }
        (false, None) => (w!("POST"), "Title: LazyLoop\r\nContent-Type: text/plain; charset=utf-8\r\n".into(), short.into_bytes()),
        // Der Inhalt ist hier das Foto, der Text steht kodiert in einer Kopfzeile.
        (false, Some(p)) => {
            let word = b64_encode(short.chars().take(600).collect::<String>().as_bytes());
            (w!("PUT"), format!("Title: LazyLoop\r\nFilename: lazyloop.png\r\nMessage: =?UTF-8?B?{word}?=\r\n"), p.to_vec())
        }
    }
}

fn json(text: &str) -> Vec<u8> {
    // Ohne Erwähnungen: Ein Makroname wie "@everyone" soll niemanden wecken.
    serde_json::json!({ "username": "LazyLoop", "content": text, "allowed_mentions": { "parse": [] } }).to_string().into_bytes()
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Eine offene Anfrage. Die Griffe gehen von innen nach außen wieder zu.
pub struct Request(pub *mut c_void, [Handle; 3]);

/// Bereitet eine Anfrage vor, ohne sie abzuschicken.
pub fn open(to: &Address, verb: PCWSTR) -> Result<Request, ()> {
    let open = |h: *mut c_void| if h.is_null() { Err(()) } else { Ok(Handle(h)) };
    let (host, path) = (HSTRING::from(&to.host), HSTRING::from(&to.path));
    unsafe {
        let s = open(WinHttpOpen(w!("LazyLoop"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 30_000, 30_000).map_err(|_| ())?;
        let c = open(WinHttpConnect(s.0, &host, to.port, 0))?;
        let flags = if to.tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = open(WinHttpOpenRequest(c.0, verb, &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        Ok(Request(r.0, [r, c, s]))
    }
}

/// Antwortcode, Err heißt keine Verbindung.
fn request(to: &Address, verb: PCWSTR, head: &str, body: &[u8]) -> Result<u32, ()> {
    let head: Vec<u16> = head.encode_utf16().collect();
    let r = open(to, verb)?;
    unsafe {
        // Keine Weiterleitung, sonst ginge die Nachricht an eine fremde Adresse.
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never)).map_err(|_| ())?;
        let n = body.len() as u32;
        WinHttpSendRequest(r.0, Some(&head), Some(body.as_ptr() as *const c_void), n, n, 0).map_err(|_| ())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| ())?;
        let (mut code, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some(&mut code as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut()).map_err(|_| ())?;
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn addresses() {
        let a = Address::parse(" https://discord.com/api/webhooks/12/geheim ").unwrap();
        assert!(a.discord && a.port == 443 && a.path == "/api/webhooks/12/geheim");
        let n = Address::parse("https://ntfy.example.org:8443/mein-thema").unwrap();
        assert!(!n.discord && n.port == 8443 && n.host == "ntfy.example.org");
        assert_eq!(service("https://ptb.discord.com/api/webhooks/1/x").unwrap(), "Discord");
        for bad in ["", "ntfy.sh/x", "http://ntfy.sh/x", "https://ntfy.sh/", "https://ntfy.sh", "https://a@b.de/x", "https://x.de/a b", "https://discord.com/channels/1/2", "https://localhost/x"] {
            assert!(!valid(bad), "{bad}");
        }
    }

    /// Antwortet nacheinander mit den Codes und liefert, was ankam.
    fn server(codes: &'static [u32]) -> (String, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/thema", l.local_addr().unwrap().port());
        let j = std::thread::spawn(move || {
            codes
                .iter()
                .map(|c| {
                    let (mut s, _) = l.accept().unwrap();
                    let (mut got, mut buf) = (vec![], [0u8; 65536]);
                    loop {
                        let n = s.read(&mut buf).unwrap();
                        got.extend(&buf[..n]);
                        let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let head = String::from_utf8_lossy(&got[..end]).to_lowercase();
                        let len: usize = head.split("content-length: ").nth(1).and_then(|r| r.lines().next()?.parse().ok()).unwrap_or(0);
                        if got.len() >= end + 4 + len {
                            break;
                        }
                    }
                    write!(s, "HTTP/1.1 {c} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    got
                })
                .collect()
        });
        (url, j)
    }

    #[test]
    fn text_and_photo_arrive() {
        let (url, j) = server(&[200, 200, 404]);
        let send = |photo: Option<Vec<u8>>| {
            let (tx, rx) = std::sync::mpsc::channel();
            let done: Option<Box<dyn FnOnce(Result<(), String>) + Send>> = Some(Box::new(move |r| tx.send(r).unwrap()));
            let r = deliver(&Note { url: url.clone(), text: "Farm: Grüße".into(), photo, retry: false, done: None });
            done.unwrap()(r);
            rx.recv().unwrap()
        };
        assert_eq!(send(None), Ok(()));
        assert_eq!(send(Some(vec![7u8; 200_000])), Ok(()));
        let e = send(None).unwrap_err();
        assert!(!e.contains("127.0.0.1"), "die Adresse steht in der Meldung: {e}");
        let got = j.join().unwrap();
        assert!(got[0].starts_with(b"POST /thema") && got[0].ends_with("Farm: Grüße".as_bytes()));
        let head = String::from_utf8_lossy(&got[1][..400]).to_string();
        assert!(head.starts_with("PUT /thema") && head.contains(&format!("=?UTF-8?B?{}?=", b64_encode("Farm: Grüße".as_bytes()))));
        assert!(got[1].ends_with(&[7u8; 1000]));
    }

    #[test]
    fn tries_again_and_falls_back_to_text() {
        let note = |url: &str, photo: Option<Vec<u8>>, retry| Note { url: url.into(), text: "Farm".into(), photo, retry, done: None };
        let (url, j) = server(&[503, 429, 200]);
        assert_eq!(deliver(&note(&url, None, true)), Ok(()));
        assert_eq!(j.join().unwrap().len(), 3);

        // Das Foto will der Dienst nicht, der Text kommt trotzdem an.
        let (url, j) = server(&[403, 200]);
        assert_eq!(deliver(&note(&url, Some(vec![7; 100]), true)), Ok(()));
        let got = j.join().unwrap();
        assert!(got[0].starts_with(b"PUT") && got[1].starts_with(b"POST") && got[1].ends_with(b"Farm"));

        // Wer auf die Antwort wartet, bekommt sie sofort.
        let (url, j) = server(&[500]);
        assert!(deliver(&note(&url, None, false)).is_err());
        assert_eq!(j.join().unwrap().len(), 1);
    }

    #[test]
    fn discord_body() {
        let to = Address::parse("https://discord.com/api/webhooks/1/x").unwrap();
        let (_, _, b) = compose(&to, "@everyone \"hi\"", None);
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!((v["content"].as_str(), v["allowed_mentions"]["parse"].as_array().map(|a| a.len())), (Some("@everyone \"hi\""), Some(0)));
        let (_, head, b) = compose(&to, "x", Some(b"PNG"));
        assert!(head.contains("boundary=") && String::from_utf8_lossy(&b).contains("\r\n\r\nPNG\r\n--"));
        assert!(compose(&to, &"ä".repeat(5000), None).2.len() < 4000);
    }
}
