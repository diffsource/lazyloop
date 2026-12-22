//! Feste Helfer-Threads für die Bildsuche. Für jede Suche neue Threads zu starten kostet mehr
//! Zeit als eine kleine Suche selbst, und mit geladenem Grafiktreiber bleibt je Thread etwas
//! Speicher liegen. Bei 50 Suchen pro Sekunde summiert sich das über Stunden zu Gigabytes.

use std::collections::VecDeque;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

struct Shift {
    /// Zeigt auf den Stack des Auftraggebers. Der wartet in `share`, bis niemand mehr daran arbeitet.
    work: *const (dyn Fn() + Sync),
    /// So viele Helfer arbeiten gerade daran. Wächst nur unter der Sperre von `QUEUE`.
    active: Mutex<usize>,
    idle: Condvar,
}
unsafe impl Send for Shift {}
unsafe impl Sync for Shift {}

static QUEUE: Mutex<VecDeque<Arc<Shift>>> = Mutex::new(VecDeque::new());
static BELL: Condvar = Condvar::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Höchstens so viele Threads rechnen an einer Suche: die halbe CPU, der Rest gehört dem Spiel.
pub fn limit() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(4, |n| n.get()).div_ceil(2).clamp(1, 8))
}

fn helper() {
    loop {
        let shift = {
            let mut q = lock(&QUEUE);
            loop {
                if let Some(s) = q.pop_front() {
                    *lock(&s.active) += 1;
                    break s;
                }
                q = BELL.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe { (*shift.work)() }));
        *lock(&shift.active) -= 1;
        shift.idle.notify_all();
    }
}

/// Führt `work` hier und auf bis zu `helpers` weiteren Threads zugleich aus. Kehrt zurück, wenn
/// alle fertig sind. `work` muss seine Arbeit selbst aufteilen und auch allein fertig werden:
/// Sind die Helfer beschäftigt, kommt keiner dazu.
pub fn share(helpers: usize, work: &(dyn Fn() + Sync)) {
    static START: OnceLock<usize> = OnceLock::new();
    let ready = if helpers == 0 {
        0
    } else {
        *START.get_or_init(|| (1..limit()).filter(|i| std::thread::Builder::new().name(format!("suche-{i}")).spawn(helper).is_ok()).count())
    };
    let n = helpers.min(ready);
    if n == 0 {
        return work();
    }
    // Die Lebensdauer wird nur für die Übergabe gelöscht, siehe `Shift::work`.
    let far: &'static (dyn Fn() + Sync) = unsafe { std::mem::transmute(work) };
    let shift = Arc::new(Shift { work: far, active: Mutex::new(0), idle: Condvar::new() });
    {
        let mut q = lock(&QUEUE);
        q.extend((0..n).map(|_| shift.clone()));
    }
    for _ in 0..n {
        BELL.notify_one();
    }
    let r = catch_unwind(AssertUnwindSafe(work));
    // Wer bis jetzt nicht angefangen hat, wird nicht mehr gebraucht.
    lock(&QUEUE).retain(|s| !Arc::ptr_eq(s, &shift));
    let mut a = lock(&shift.active);
    while *a > 0 {
        a = shift.idle.wait(a).unwrap_or_else(|e| e.into_inner());
    }
    drop(a);
    if let Err(p) = r {
        resume_unwind(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn every_piece_is_done_once_and_threads_are_reused() {
        let ids = Mutex::new(HashSet::new());
        std::thread::scope(|sc| {
            for _ in 0..4 {
                sc.spawn(|| {
                    for _ in 0..500 {
                        let (next, sum) = (AtomicUsize::new(0), AtomicUsize::new(0));
                        share(7, &|| loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= 100 {
                                break;
                            }
                            sum.fetch_add(i, Ordering::Relaxed);
                            lock(&ids).insert(std::thread::current().id());
                        });
                        assert_eq!(sum.load(Ordering::Relaxed), 4950);
                    }
                });
            }
        });
        assert!(lock(&ids).len() < 4 + limit(), "{} Threads", lock(&ids).len());
    }

    #[test]
    fn a_panic_reaches_only_its_caller() {
        let hook = catch_unwind(|| share(3, &|| panic!("Absicht")));
        assert!(hook.is_err());
        let n = AtomicUsize::new(0);
        share(3, &|| {
            n.fetch_add(1, Ordering::Relaxed);
        });
        assert!(n.load(Ordering::Relaxed) >= 1);
    }
}