//! Programmfenster finden, nach vorn holen und ihre Innenfläche bestimmen.

use crate::model::{Area, Target};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    /// Innenfläche in Bildschirmkoordinaten.
    pub area: Area,
    pub active: bool,
    pub minimized: bool,
}

/// Zuletzt gefundenes Fenster, damit nicht jede Eingabe alle Fenster durchsucht.
static LAST: Mutex<Option<(Target, isize, u32)>> = Mutex::new(None);

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut _)
}

fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut p));
    }
    p
}

/// Dateiname des Programms, z. B. "spiel.exe".
fn exe(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        let path = ok.then(|| String::from_utf16_lossy(&buf[..n as usize]))?;
        path.rsplit('\\').next().map(str::to_string)
    }
}

fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Sichtbares Hauptfenster eines Programms, von vorn nach hinten.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }
    let mut v: Vec<HWND> = Vec::with_capacity(512);
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.retain(|&h| usable(h));
    v
}

fn usable(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        cloaked == 0
    }
}

fn root(h: HWND) -> HWND {
    unsafe { GetAncestor(h, GA_ROOT) }
}

fn view(h: HWND) -> Win {
    unsafe {
        let mut r = RECT::default();
        let mut o = POINT::default();
        let _ = GetClientRect(h, &mut r);
        let _ = ClientToScreen(h, &mut o);
        Win {
            hwnd: h.0 as isize,
            area: Area { x: o.x, y: o.y, w: r.right, h: r.bottom },
            active: root(GetForegroundWindow()) == h,
            minimized: IsIconic(h).as_bool(),
        }
    }
}

pub fn find(t: &Target) -> Option<Win> {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((known, h, p)) = last.as_ref() {
        let h = hwnd(*h);
        // Windows vergibt Fensternummern neu, deshalb auch das Programm vergleichen.
        if known == t && unsafe { IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() } && pid(h) == *p {
            return Some(view(h));
        }
    }
    let wins = windows().into_iter().filter(|&h| {
        if t.exe.is_empty() { title(h) == t.title } else { exe(pid(h)).is_some_and(|e| e.eq_ignore_ascii_case(&t.exe)) }
    });
    // Bei mehreren Fenstern: gleicher Titel, dann das aktive, dann das größte.
    let best = wins.max_by_key(|&h| {
        let v = view(h);
        (title(h) == t.title, v.active, v.area.w as i64 * v.area.h as i64)
    });
    *last = best.map(|h| (t.clone(), h.0 as isize, pid(h)));
    best.map(view)
}

/// Holt das Fenster nach vorn. true, wenn es danach wirklich aktiv ist.
pub fn focus(t: &Target) -> bool {
    let Some(w) = find(t) else { return false };
    let h = hwnd(w.hwnd);
    unsafe {
        // Ein hängendes Programm würde uns beim Umschalten mitreißen.
        if IsHungAppWindow(h).as_bool() {
            return false;
        }
        if w.minimized {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        let there = |ms: u64| {
            let t0 = Instant::now();
            loop {
                let v = view(h);
                if v.active && !v.minimized {
                    // Viele Spiele verschlucken Eingaben direkt nach dem Wechsel.
                    std::thread::sleep(Duration::from_millis(80));
                    return view(h).active;
                }
                if t0.elapsed() >= Duration::from_millis(ms) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let _ = SetForegroundWindow(h);
        if there(if w.minimized { 150 } else { 40 }) {
            return true;
        }
        // Windows erlaubt den Wechsel nur dem Thread, der gerade die Eingaben hat. Also kurz anhängen.
        let front = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let other = GetWindowThreadProcessId(front, None);
        let hung = !front.is_invalid() && IsHungAppWindow(front).as_bool();
        let joined = other != 0 && other != me && !hung && AttachThreadInput(me, other, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if joined {
            let _ = AttachThreadInput(me, other, false);
        }
        there(100)
    }
}

/// Bringt die Innenfläche auf diese Größe. false, wenn das Programm oder der Bildschirm das nicht zulässt.
pub fn resize(t: &Target, w: i32, h: i32) -> bool {
    let Some(now) = find(t) else { return false };
    let win = hwnd(now.hwnd);
    unsafe {
        if IsHungAppWindow(win).as_bool() {
            return false;
        }
        // Alles ohne zu warten: Hängt das Programm, soll nicht auch noch LazyLoop stehen.
        if IsZoomed(win).as_bool() {
            let _ = ShowWindowAsync(win, SW_RESTORE);
            for _ in 0..50 {
                if !IsZoomed(win).as_bool() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // Zwei Anläufe: Der Rand kann sich mit der Größe ändern, zum Beispiel bei einer umbrechenden Menüzeile.
        for _ in 0..2 {
            let mut r = RECT::default();
            let _ = GetWindowRect(win, &mut r);
            let a = view(win).area;
            let (fw, fh) = (r.right - r.left - a.w + w, r.bottom - r.top - a.h + h);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi);
            // So schieben, dass alles auf dem Bildschirm bleibt.
            let put = |p: i32, len: i32, from: i32, to: i32| p.min(to - len).max(from);
            let (x, y) = (put(r.left, fw, mi.rcWork.left, mi.rcWork.right), put(r.top, fh, mi.rcWork.top, mi.rcWork.bottom));
            let _ = SetWindowPos(win, None, x, y, fw, fh, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            std::thread::sleep(Duration::from_millis(150));
            let a = view(win).area;
            if (a.w, a.h) == (w, h) {
                return true;
            }
        }
        false
    }
}

/// Liegt an diesem Punkt ein anderes Programm über dem Fenster (z. B. eine Benachrichtigung)?
pub fn covered(w: &Win, x: i32, y: i32) -> bool {
    unsafe {
        let own = hwnd(w.hwnd);
        if !IsWindow(own).as_bool() {
            return false;
        }
        let h = WindowFromPoint(POINT { x, y });
        !h.is_invalid() && root(h) != own && pid(h) != pid(own)
    }
}

fn target(h: HWND) -> Option<Target> {
    let p = pid(h);
    if p == std::process::id() || matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
        return None;
    }
    let title = title(h);
    (!title.is_empty()).then_some(Target { exe: exe(p)?, title })
}

/// Sichtbare Programmfenster ohne LazyLoop selbst.
pub fn list() -> Vec<Target> {
    let mut v: Vec<Target> = vec![];
    for t in windows().into_iter().filter_map(target) {
        if !v.contains(&t) {
            v.push(t);
        }
    }
    v
}

/// Programmfenster an einem Bildschirmpunkt.
pub fn at(x: i32, y: i32) -> Option<Target> {
    let h = unsafe { WindowFromPoint(POINT { x, y }) };
    if h.is_invalid() { None } else { target(root(h)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_window_is_none_and_lists_are_harmless() {
        let t = Target { exe: "gibt-es-nicht.exe".into(), title: String::new() };
        assert_eq!(find(&t), None);
        assert!(!focus(&t));
        assert!(at(i32::MIN, i32::MAX).is_none());
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_string_lossy().to_lowercase();
        for t in list() {
            assert!(!t.title.is_empty() && !t.exe.contains('\\') && t.exe.to_lowercase() != own);
        }
    }

    #[test]
    fn found_window_is_remembered() {
        // Nur lesen: irgendein offenes Fenster zweimal suchen.
        let Some(t) = list().into_iter().next() else { return };
        let (a, b) = (find(&t), find(&t));
        assert_eq!(a.map(|w| w.hwnd), b.map(|w| w.hwnd));
    }
}