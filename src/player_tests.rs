//! Tests der Wiedergabe mit einem künstlichen PC: eigener Bildschirm, eigenes Fenster,
//! alle Eingaben werden nur mitgeschrieben.

use super::*;

struct Ev {
    at: Instant,
    /// Name des Threads: "wiedergabe" ist der bestimmende Ablauf, "ablauf-1" der erste daneben.
    by: String,
    e: Out,
}

#[derive(Default)]
struct World {
    log: Vec<Ev>,
    lines: Vec<String>,
    /// Sichtbare Bilder: (Datei, x, y) relativ zum Fenster.
    items: Vec<(&'static str, i32, i32)>,
    cursor: (i32, i32),
    win: Option<Win>,
    user: Option<Instant>,
    looks: u32,
    focus_calls: u32,
    focus_works: bool,
    covered: bool,
    /// Was als Zahl zu lesen ist.
    number: Option<f64>,
    /// Nachrichten aufs Handy: Text und ob ein Foto dabei war.
    notes: Vec<(String, bool)>,
    sizes: Vec<(i32, i32)>,
}

type Hook = Box<dyn Fn(&Pc, &Call) + Send + Sync>;

/// Was der Host gerade gefragt wird, damit Tests darauf reagieren oder stören können.
enum Call {
    Send(Out),
    Look,
    Room,
    Changed,
}

struct Pc {
    w: Mutex<World>,
    pics: HashMap<&'static str, Frame>,
    hook: Hook,
}

#[derive(Clone)]
struct Fake(Arc<Pc>);

impl Pc {
    fn w(&self) -> MutexGuard<'_, World> {
        lock(&self.w)
    }
}

impl Host for Fake {
    fn changed(&self) {
        (self.0.hook)(&self.0, &Call::Changed);
    }
    fn make_room(&self, _: i32, _: i32) {
        (self.0.hook)(&self.0, &Call::Room);
    }
    fn send(&self, e: Out) {
        {
            let mut w = self.0.w();
            let by = std::thread::current().name().unwrap_or("").to_string();
            w.log.push(Ev { at: Instant::now(), by, e });
            if let Out::Move(x, y) = e {
                w.cursor = (x, y);
            }
        }
        (self.0.hook)(&self.0, &Call::Send(e));
    }
    fn look(&self, a: Area) -> Option<Frame> {
        let f = {
            let mut w = self.0.w();
            w.looks += 1;
            let o = w.win.map_or((0, 0), |w| (w.area.x, w.area.y));
            let mut f = Frame { x: o.0, y: o.1, w: W, h: H, px: vec![] };
            for y in 0..H {
                f.px.extend((0..W).flat_map(|x| [(x / 8) as u8 + 90, (y / 8) as u8 + 90, 100, 255]));
            }
            for (name, x, y) in &w.items {
                let p = &self.0.pics[name];
                for r in 0..p.h {
                    let at = ((*y as usize + r) * W + *x as usize) * 4;
                    f.px[at..][..p.w * 4].copy_from_slice(&p.px[r * p.w * 4..][..p.w * 4]);
                }
            }
            f
        };
        (self.0.hook)(&self.0, &Call::Look);
        f.crop(a)
    }
    fn cursor(&self) -> (i32, i32) {
        self.0.w().cursor
    }
    fn log(&self, line: &str) {
        self.0.w().lines.push(line.into());
    }
    fn window(&self, _: &Target) -> Option<Win> {
        self.0.w().win
    }
    fn focus(&self, _: &Target) -> bool {
        let mut w = self.0.w();
        w.focus_calls += 1;
        let ok = w.focus_works;
        if let (true, Some(win)) = (ok, w.win.as_mut()) {
            win.active = true;
        }
        ok
    }
    fn covered(&self, _: &Win, _: i32, _: i32) -> bool {
        self.0.w().covered
    }
    fn user_idle_ms(&self) -> u64 {
        self.0.w().user.map_or(u64::MAX, |t| t.elapsed().as_millis() as u64)
    }
    fn number(&self, _: &Frame) -> Option<f64> {
        self.0.w().number
    }
    fn message(&self, text: String, photo: Option<Vec<u8>>) {
        self.0.w().notes.push((text, photo.is_some()));
    }
    fn resize(&self, _: &Target, w: i32, h: i32) -> bool {
        self.0.w().sizes.push((w, h));
        true
    }
}

const W: usize = 400;
const H: usize = 300;
/// Kantenlänge der Testbilder.
const N: i32 = 24;

fn pic(seed: u64) -> Frame {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s as u8
    };
    let n = N as usize;
    // Kacheln von 3×3 Punkten, damit auch andere Größen noch ähnlich aussehen.
    let tiles: Vec<[u8; 3]> = (0..64).map(|_| [next(), next(), next()]).collect();
    let px = (0..n * n).flat_map(|i| { let t = tiles[i / n / 3 * 8 + i % n / 3]; [t[0], t[1], t[2], 255] }).collect();
    Frame { x: 0, y: 0, w: n, h: n, px }
}

/// Ein Testaufbau: künstlicher PC und Ablage für die Bilder.
struct Lab {
    pc: Fake,
    store: Store,
    set: Settings,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store.root);
    }
}

fn lab_with(hook: impl Fn(&Pc, &Call) + Send + Sync + 'static) -> Lab {
    let store = Store::at(&std::env::temp_dir().join(format!("lazyloop-spiel-{}-{}", std::process::id(), new_id())));
    let mut pics = HashMap::new();
    for (i, n) in ["a.png", "b.png", "c.png"].into_iter().enumerate() {
        let f = pic(i as u64 + 1);
        f.save_png(&store.image(n)).unwrap();
        pics.insert(n, f);
    }
    pics.insert("a groß", pics["a.png"].resized(30, 30));
    let pc = Fake(Arc::new(Pc { w: Mutex::default(), pics, hook: Box::new(hook) }));
    let set = Settings { pause_on_user: false, click_ms: 33, image_interval_ms: 20, resume_after_s: 1, ..Settings::default() };
    Lab { pc, store, set }
}

fn lab() -> Lab {
    lab_with(|_, _| {})
}

impl Lab {
    fn show(&self, items: &[(&'static str, i32, i32)]) -> &Self {
        self.w().items = items.to_vec();
        self
    }
    fn w(&self) -> MutexGuard<'_, World> {
        self.pc.0.w()
    }
    fn start(&self, m: Macro) -> Player {
        Player::start(m, self.store.clone(), self.set.clone(), self.pc.clone())
    }
    /// Wartet auf das Ende und prüft, dass wirklich nichts gedrückt bleibt.
    fn end(&self, mut p: Player) -> Progress {
        p.join();
        let down = self.pressed();
        assert!(down.is_empty(), "noch gedrückt: {down:?}");
        let g = p.progress();
        assert!(g.done.is_some() && g.side == 0 && g.paused.is_none());
        g
    }
    fn run(&self, m: Macro) -> Progress {
        self.end(self.start(m))
    }
    fn pressed(&self) -> Vec<String> {
        let mut down: Vec<String> = vec![];
        for e in &self.w().log {
            let (name, d) = match e.e {
                Out::Key(k, d) => (format!("Taste {}", k.vk), d),
                Out::Button(b, d) => (format!("{b:?}"), d),
                _ => continue,
            };
            down.retain(|x| *x != name);
            if d {
                down.push(name);
            }
        }
        down
    }
    /// Alle Ereignisse, die `f` in etwas übersetzt.
    fn pick<T>(&self, f: impl Fn(&Ev) -> Option<T>) -> Vec<T> {
        self.w().log.iter().filter_map(f).collect()
    }
    fn downs(&self, vk: u8) -> Vec<Instant> {
        self.pick(|e| matches!(e.e, Out::Key(k, true) if k.vk == vk as u16).then_some(e.at))
    }
    fn typed(&self) -> String {
        self.pick(|e| match e.e {
            Out::Key(k, true) => Some(k.vk as u8 as char),
            _ => None,
        })
        .into_iter()
        .collect()
    }
    /// Wo linke Klicks gelandet sind: (Thread, Position beim Drücken).
    fn clicks(&self) -> Vec<(String, (i32, i32))> {
        let mut at = (0, 0);
        let mut out = vec![];
        for e in &self.w().log {
            match e.e {
                Out::Move(x, y) => at = (x, y),
                Out::Button(Button::Left, true) => out.push((e.by.clone(), at)),
                _ => {}
            }
        }
        out
    }
    fn has_line(&self, s: &str) -> bool {
        self.w().lines.iter().any(|l| l.contains(s))
    }
}

/// Mitte eines Testbilds.
fn mid(x: i32, y: i32) -> (i32, i32) {
    (x + N / 2, y + N / 2)
}

fn makro(tracks: Vec<Vec<Step>>) -> Macro {
    let mut m = Macro::new("Test");
    m.tracks = tracks.into_iter().enumerate().map(|(i, s)| named(&format!("Ablauf {i}"), TrackMode::Side, s)).collect();
    m
}
fn named(name: &str, mode: TrackMode, steps: Vec<Step>) -> Track {
    Track { steps, ..Track::new(name, mode) }
}
fn count(mut m: Macro, n: u32) -> Macro {
    m.repeat.count = n;
    m
}
fn seconds(mut m: Macro, s: u64) -> Macro {
    m.repeat = Repeat { mode: RepeatMode::Duration, duration_s: s, ..m.repeat };
    m
}
fn bound(mut m: Macro) -> Macro {
    m.target = Some(Target { exe: "spiel.exe".into(), title: "Spiel".into() });
    m
}
fn win(x: i32, y: i32) -> Option<Win> {
    Some(Win { hwnd: 0, area: Area { x, y, w: W as i32, h: H as i32 }, active: true, minimized: false })
}

fn step(a: Action) -> Step {
    Step::new(a, 0)
}
fn wait(ms: u64) -> Step {
    step(Action::Wait { ms, random_ms: 0 })
}
fn k(c: u8) -> Key {
    Key { vk: c as u16, scan: 1, ext: false }
}
fn key(c: u8, press: Press, hold_ms: u64) -> Step {
    step(Action::Key { key: k(c), mods: Mods::default(), press, hold_ms })
}
fn tap(c: u8) -> Step {
    key(c, Press::Tap, 20)
}
fn mouse(press: Press, x: i32, y: i32) -> Step {
    step(Action::Click { button: Button::Left, press, double: false, x, y, at_cursor: false })
}
fn click(x: i32, y: i32) -> Step {
    mouse(Press::Tap, x, y)
}
fn image(file: &str) -> ImageStep {
    ImageStep {
        file: file.into(), accuracy: 0.9, area: None, wait_for: WaitFor::Appear, found: Found::Click, offset: (0, 0),
        all: false, any_size: false, timeout_ms: None, missing: Missing::Continue,
    }
}
fn see(s: ImageStep) -> Step {
    step(Action::Image(s))
}
fn case(file: &str, found: Found, run: Option<&Track>) -> Case {
    Case { sight: Sight::Image { file: file.into(), accuracy: 0.9, area: None }, found, run: run.map(|t| t.id.clone()) }
}
fn branch(cases: Vec<Case>, timeout_ms: Option<u64>, missing: Missing) -> Step {
    step(Action::Branch(BranchStep { cases, timeout_ms, missing }))
}
fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(5), "nie eingetreten: {what}");
        nap(2);
    }
}

/// Stoppuhr für Zeitgrenzen. Ein unbeteiligter Thread misst mit, wie viel Zeit Windows ihm vorenthält,
/// wenn der PC gerade überlastet ist. Nur diese Zeit wird zugestanden, sonst gilt die Grenze streng.
struct Timer {
    from: Instant,
    lost_us: Arc<AtomicU32>,
    over: Arc<AtomicBool>,
}

impl Timer {
    fn start() -> Timer {
        let t = Timer { from: Instant::now(), lost_us: Arc::default(), over: Arc::default() };
        let (lost, over) = (t.lost_us.clone(), t.over.clone());
        std::thread::spawn(move || {
            while !over.load(Ordering::Relaxed) {
                let a = Instant::now();
                nap(1);
                // Bis 3 ms dauert so ein Schlaf auch auf einem ruhigen PC.
                lost.fetch_add(a.elapsed().saturating_sub(Duration::from_millis(3)).as_micros() as u32, Ordering::Relaxed);
            }
        });
        t
    }
    fn within(&self, from_ms: u64, to_ms: u64) {
        self.check(self.from.elapsed(), from_ms, to_ms);
    }
    fn check(&self, took: Duration, from_ms: u64, to_ms: u64) {
        let lost = Duration::from_micros(self.lost_us.load(Ordering::Relaxed) as u64);
        println!("{took:?} von höchstens {to_ms} ms, davon {lost:?} Stau");
        assert!(took >= Duration::from_millis(from_ms), "zu früh: {took:?}, mindestens {from_ms} ms");
        assert!(took < Duration::from_millis(to_ms) + lost, "zu langsam: {took:?}, höchstens {to_ms} ms und {lost:?} Stau");
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
    }
}

/// Bewegen, Drücken und Loslassen eines Ablaufs dürfen nie von einem anderen unterbrochen sein.
fn assert_gestures_whole(l: &Lab) {
    let mut open: Option<String> = None;
    for e in &l.w().log {
        let mouse = matches!(e.e, Out::Move(..) | Out::Button(..) | Out::Wheel(..) | Out::Look(..));
        if let (true, Some(o)) = (mouse, &open) {
            assert_eq!(*o, e.by, "fremde Mausbewegung mitten in einer Geste");
        }
        match e.e {
            Out::Move(..) | Out::Button(_, true) => open = Some(e.by.clone()),
            Out::Button(_, false) => open = None,
            _ => {}
        }
    }
}

// ---- Bestehende Grundlagen

#[test]
fn clock_wraps_over_midnight() {
    assert_eq!(until_clock(10 * 3600, 11 * 60), 3600);
    assert_eq!(until_clock(23 * 3600, 60), 2 * 3600);
    assert_eq!(until_clock(3600, 60), 86_400);
}

#[test]
fn count_and_speed() {
    let l = lab();
    let mut m = count(makro(vec![vec![wait(100)]]), 3);
    m.repeat.speed = 2.0;
    let t = Timer::start();
    let g = l.run(m);
    assert_eq!((g.done, g.round), (Some(Done::Finished), 3));
    t.within(150, 300);
}

#[test]
fn time_limit_cuts_running_step() {
    let l = lab();
    let t = Timer::start();
    let g = l.run(seconds(makro(vec![vec![wait(400)]]), 1));
    assert_eq!((g.done, g.round), (Some(Done::TimeUp), 3));
    t.within(990, 1150);
}

#[test]
fn missing_image_file_is_reported() {
    let l = lab();
    let g = l.run(makro(vec![vec![see(image("gibt-es-nicht.png"))]]));
    assert!(matches!(g.done, Some(Done::Failed(s)) if s.contains("gibt-es-nicht.png")));
}

#[test]
fn strange_settings_do_not_panic() {
    let l = lab();
    let mut m = count(makro(vec![vec![step(Action::Wait { ms: 0, random_ms: u64::MAX }), wait(u64::MAX)]]), 0);
    m.repeat.speed = f32::NAN;
    m.repeat.duration_s = u64::MAX;
    m.repeat.mode = RepeatMode::Duration;
    let p = l.start(m);
    nap(30);
    p.stop();
    assert_eq!(l.end(p).done, Some(Done::Stopped));
    assert_eq!(l.run(makro(vec![vec![]])).done, Some(Done::Finished));
}

// ---- Nebenläufigkeit

#[test]
fn side_track_types_while_main_waits_for_image() {
    let l = lab();
    let p = l.start(makro(vec![vec![see(image("a.png"))], vec![tap(b'E'), wait(5)]]));
    assert_eq!(p.progress().done, None);
    nap(300);
    assert_eq!(p.progress().side, 1);
    assert!(l.clicks().is_empty());
    let shown = Timer::start();
    l.show(&[("a.png", 200, 100)]);
    let g = l.end(p);
    assert_eq!((g.done, g.hits), (Some(Done::Finished), 1));
    assert_eq!(l.clicks(), [("wiedergabe".to_string(), mid(200, 100))]);
    assert!(l.downs(b'E').iter().filter(|t| **t < shown.from).count() >= 5, "{}", l.typed());
    shown.within(0, 500);
}

#[test]
fn two_images_at_once_never_mix() {
    let l = lab();
    l.show(&[("a.png", 30, 40), ("b.png", 300, 200)]);
    let g = l.run(count(makro(vec![vec![see(image("a.png"))], vec![see(image("b.png"))]]), 6));
    assert_eq!(g.done, Some(Done::Finished));
    assert_gestures_whole(&l);
    let c = l.clicks();
    assert_eq!(c.iter().filter(|c| c.0 == "wiedergabe").count(), 6);
    assert!(c.iter().filter(|c| c.0 == "ablauf-1").count() >= 3, "{c:?}");
    for (by, at) in c {
        assert_eq!(at, if by == "wiedergabe" { mid(30, 40) } else { mid(300, 200) });
    }
}

#[test]
fn first_click_can_take_away_the_second_image() {
    for main_first in [true, false] {
        // Der erste Klick wartet, bis beide ihr Bild gesehen haben, und lässt dann beide verschwinden.
        let l = lab_with(|pc, c| match c {
            Call::Send(Out::Move(..)) => until("beide haben gesucht", || pc.w().looks >= 2),
            Call::Send(Out::Button(_, true)) => pc.w().items.clear(),
            _ => {}
        });
        l.show(&[("a.png", 30, 40), ("b.png", 300, 200)]);
        let delay = |first: bool| if first { 0 } else { 40 };
        let a = Step { delay_ms: delay(main_first), ..see(ImageStep { timeout_ms: Some(300), ..image("a.png") }) };
        let b = Step { delay_ms: delay(!main_first), ..see(image("b.png")) };
        assert_eq!(l.run(makro(vec![vec![a, wait(150)], vec![b]])).done, Some(Done::Finished));
        let by = if main_first { "wiedergabe" } else { "ablauf-1" };
        assert_eq!(l.clicks().iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), [by]);
    }
}

#[test]
fn all_clicks_every_match_in_order() {
    let l = lab();
    l.show(&[("a.png", 200, 50), ("a.png", 100, 200), ("a.png", 20, 50)]);
    let g = l.run(makro(vec![vec![see(ImageStep { all: true, offset: (3, -2), ..image("a.png") })]]));
    assert_eq!(g.hits, 3);
    let want = [mid(20, 50), mid(200, 50), mid(100, 200)].map(|p| (p.0 + 3, p.1 - 2));
    assert_eq!(l.clicks().iter().map(|c| c.1).collect::<Vec<_>>(), want);
    assert!(l.has_line("Treffer: a.png, Güte 1,00, bei 32, 62 und 2 weitere"), "{:?}", l.w().lines);
}

/// Abläufe in allen Lagen: warten, suchen, halten, ziehen, tippen, auf die Maus warten.
fn busy() -> Macro {
    let drag = Action::Drag { button: Button::Left, x1: 5, y1: 5, x2: 90, y2: 90, ms: 60_000 };
    let text = Action::Text { text: "abc".repeat(5000), per_char_ms: 5 };
    let combo = Action::Key { key: k(b'C'), mods: Mods { ctrl: true, ..Default::default() }, press: Press::Tap, hold_ms: 60_000 };
    makro(vec![
        vec![wait(600_000)], vec![see(image("a.png"))], vec![key(b'W', Press::Tap, 600_000)], vec![key(b'D', Press::Down, 0)],
        vec![step(drag)], vec![step(text)], vec![click(50, 50)], vec![step(combo)],
        vec![mouse(Press::Down, 9, 9), wait(60_000)],
    ])
}

#[test]
fn stop_and_limit_end_everything_quickly() {
    let l = lab();
    let p = l.start(busy());
    nap(150);
    // Welcher Ablauf die Tastatur zuerst bekommt, ist offen: der Text sperrt sie, bis er fertig ist.
    until("etwas ist gedrückt", || !l.pressed().is_empty());
    let t = Timer::start();
    p.stop();
    assert_eq!(l.end(p).done, Some(Done::Stopped));
    t.within(0, 150);

    let l = lab();
    let t = Timer::start();
    assert_eq!(l.run(seconds(busy(), 1)).done, Some(Done::TimeUp));
    t.within(990, 1200);
}

#[test]
fn dropping_the_player_stops_it() {
    let l = lab();
    let p = l.start(busy());
    nap(60);
    drop(p);
    let n = l.w().log.len();
    assert!(l.pressed().is_empty());
    nap(60);
    assert_eq!(l.w().log.len(), n);
}

#[test]
fn panic_in_host_becomes_failed() {
    type Bad = fn(&Call) -> bool;
    let bad: [Bad; 7] = [
        |c| matches!(c, Call::Send(Out::Button(_, true))),
        |c| matches!(c, Call::Send(Out::Button(_, false))),
        |c| matches!(c, Call::Send(Out::Key(_, true))),
        |c| matches!(c, Call::Send(Out::Move(..))),
        |c| matches!(c, Call::Look),
        |c| matches!(c, Call::Room),
        |c| matches!(c, Call::Changed),
    ];
    for (n, bad) in bad.into_iter().enumerate() {
        let hit = AtomicU32::new(0);
        let l = lab_with(move |_, c| {
            if bad(c) && hit.fetch_add(1, Ordering::Relaxed) == 0 {
                panic!("Absicht {n}");
            }
        });
        l.show(&[("a.png", 30, 40)]);
        let t = Timer::start();
        let m = makro(vec![vec![wait(5000)], vec![see(image("a.png"))], vec![key(b'W', Press::Down, 0), wait(100)], vec![tap(b'E')]]);
        let g = l.run(m);
        assert!(matches!(&g.done, Some(Done::Failed(s)) if s.contains(&format!("Absicht {n}"))), "{n}: {:?}", g.done);
        t.within(0, 1000);
    }
}

#[test]
fn combination_is_not_interrupted() {
    let l = lab();
    let combo = Action::Key { key: k(b'C'), mods: Mods { ctrl: true, ..Default::default() }, press: Press::Tap, hold_ms: 40 };
    let hold = key(b'W', Press::Tap, 700);
    let g = l.run(count(makro(vec![vec![step(combo)], vec![tap(b'X')], vec![click(9, 9)], vec![hold]]), 12));
    assert_eq!(g.done, Some(Done::Finished));
    let mut inside = false;
    let mut combos = 0;
    for e in &l.w().log {
        let ctrl = matches!(e.e, Out::Key(k, _) if k.vk == input::VK_CTRL_L);
        if inside && e.by != "wiedergabe" {
            // Nur das Loslassen einer längst gehaltenen Taste darf nicht warten.
            assert!(matches!(e.e, Out::Key(k, false) if k.vk == b'W' as u16), "{} sendet {:?} in die Kombination", e.by, e.e);
        }
        if ctrl {
            inside = !inside;
            combos += inside as u32;
        }
    }
    assert_eq!(combos, 12);
    assert!(l.downs(b'X').len() >= 5 && l.clicks().len() >= 5);
}

#[test]
fn long_hold_lets_others_type() {
    let l = lab();
    let t = Timer::start();
    l.run(makro(vec![vec![key(b'W', Press::Tap, 400)], vec![tap(b'E')]]));
    let up = l.pick(|e| matches!(e.e, Out::Key(k, false) if k.vk == b'W' as u16).then_some(e.at));
    assert_eq!(up.len(), 1);
    let down = l.downs(b'W')[0];
    t.check(up[0].duration_since(down), 390, 500);
    assert!(l.downs(b'E').iter().filter(|t| **t > down && **t < up[0]).count() >= 6);
}

#[test]
fn held_mouse_button_keeps_the_mouse() {
    let l = lab();
    let path = Action::Path { points: (0..15).map(|i| (i * 10, 20 + i as i32, 30)).collect() };
    let main = vec![wait(50), mouse(Press::Down, 20, 30), step(path), wait(30), mouse(Press::Up, 40, 30), wait(120)];
    l.run(makro(vec![main, vec![click(200, 200)]]));
    assert_gestures_whole(&l);
    let log = l.pick(|e| (!matches!(e.e, Out::Key(..))).then(|| (e.by.clone(), e.e)));
    let from = log.iter().position(|x| *x == ("wiedergabe".into(), Out::Button(Button::Left, true))).unwrap();
    let to = log.iter().position(|x| *x == ("wiedergabe".into(), Out::Button(Button::Left, false))).unwrap();
    assert!(to - from > 15 && log[from..=to].iter().all(|x| x.0 == "wiedergabe"));
    assert!(log[..from].iter().any(|x| x.0 == "ablauf-1") && log[to..].iter().any(|x| x.0 == "ablauf-1"));
}

#[test]
fn side_track_holds_for_the_whole_time() {
    let l = lab();
    l.run(makro(vec![vec![wait(60), click(9, 9), wait(60), click(9, 9)], vec![key(b'W', Press::Down, 0)], vec![mouse(Press::Down, 5, 5)]]));
    assert_eq!(l.downs(b'W').len(), 1);
    let main = l.clicks().iter().filter(|c| c.0 == "wiedergabe").count();
    assert_eq!(main, 2, "gehaltene Maustaste darf den Hauptablauf nicht aussperren");
    assert!(l.clicks().len() <= 6, "{:?}", l.clicks());
}

#[test]
fn shared_key_stays_down_until_last_release() {
    let l = lab();
    l.run(makro(vec![vec![key(b'W', Press::Down, 0), wait(150), key(b'W', Press::Up, 0)], vec![wait(30), tap(b'W'), wait(500)]]));
    let ups = l.pick(|e| matches!(e.e, Out::Key(k, false) if k.vk == b'W' as u16).then(|| e.by.clone()));
    assert_eq!(ups, ["wiedergabe"]);
}

#[test]
fn mouse_moves_onto_the_button_before_pressing() {
    let l = lab();
    l.run(count(makro(vec![vec![click(50, 60)]]), 2));
    let log = l.pick(|e| Some((e.at, e.e)));
    let kinds: Vec<Out> = log.iter().map(|x| x.1).collect();
    let (down, up) = (Out::Button(Button::Left, true), Out::Button(Button::Left, false));
    // Steht die Maus schon richtig, braucht der zweite Klick keine Bewegung mehr.
    let way: Vec<Out> = APPROACH.iter().map(|d| Out::Move(50 - d, 60 - d / 2)).chain([Out::Move(50, 60)]).collect();
    assert_eq!(kinds, [way, vec![down, up, down, up]].concat());
    // Der Weg muss sich über mehr als ein Bild bei 60 pro Sekunde ziehen.
    assert!(log[5].0.duration_since(log[0].0) >= Duration::from_millis(20));
    assert!(log[6].0.duration_since(log[5].0) >= Duration::from_millis(HOVER_MS.0));
    assert!(log[7].0.duration_since(log[6].0) >= MIN_HOLD);
}

#[test]
fn click_time_is_adjustable_and_a_resting_mouse_moves_again() {
    let mut l = lab();
    l.set.click_ms = 90;
    l.run(makro(vec![vec![click(50, 60), wait(STALE.as_millis() as u64 + 100), click(50, 60)]]));
    let log = l.pick(|e| Some((e.at, e.e)));
    let kinds: Vec<Out> = log.iter().map(|x| x.1).collect();
    let (down, up) = (Out::Button(Button::Left, true), Out::Button(Button::Left, false));
    let way: Vec<Out> = APPROACH.iter().map(|d| Out::Move(50 - d, 60 - d / 2)).chain([Out::Move(50, 60), down, up]).collect();
    assert_eq!(kinds, way.repeat(2));
    for i in [0, 8] {
        assert!(log[i + 6].0.duration_since(log[i + 5].0) >= Duration::from_millis(90));
        assert!(log[i + 7].0.duration_since(log[i + 6].0) >= Duration::from_millis(90));
    }
}

#[test]
fn nobody_starves() {
    let l = lab();
    let spam = || vec![click(1, 1), click(2, 2), click(3, 3)];
    let t = Timer::start();
    l.run(count(makro(vec![vec![click(9, 9)], spam(), spam()]), 5));
    t.within(0, 2000);
    assert_gestures_whole(&l);
}

#[test]
fn side_track_leads_when_main_is_empty() {
    let l = lab();
    let mut m = count(makro(vec![vec![], vec![tap(b'A')], vec![tap(b'B')]]), 3);
    m.tracks.push(named("Abruf", TrackMode::OnCall, vec![tap(b'Z')]));
    m.tracks[0].steps.push(Step { enabled: false, ..tap(b'Y') });
    assert_eq!(lead(&m), Some(1));
    let p = l.start(m);
    until("beide laufen", || l.typed().contains('B'));
    assert_eq!(p.progress().side, 2);
    let g = l.end(p);
    assert_eq!((g.done, g.round), (Some(Done::Finished), 3));
    assert_eq!(l.downs(b'A').len(), 3);
    assert!(!l.typed().contains(['Z', 'Y']));

    // Nur Abläufe auf Abruf: nichts startet von allein.
    let mut m = makro(vec![vec![], vec![tap(b'Q')]]);
    m.tracks[1].mode = TrackMode::OnCall;
    assert_eq!(l.run(m).done, Some(Done::Finished));
    assert!(!l.typed().contains('Q'));
}

#[test]
fn missing_only_affects_the_right_track() {
    let l = lab();
    let look = |missing| see(ImageStep { timeout_ms: Some(0), missing, ..image("a.png") });
    let p = l.start(makro(vec![vec![see(image("b.png"))], vec![tap(b'A'), look(Missing::NextRound), tap(b'B')]]));
    until("dreimal von vorn", || l.downs(b'A').len() >= 3);
    l.show(&[("b.png", 30, 40)]);
    let g = l.end(p);
    assert_eq!((g.done, g.round), (Some(Done::Finished), 1));
    assert!(l.downs(b'B').is_empty(), "{}", l.typed());
    assert_eq!(l.w().lines.iter().filter(|s| s.contains("Nicht gefunden: a.png")).count(), 1);

    let l = lab();
    let g = l.run(makro(vec![vec![wait(5000)], vec![look(Missing::Stop)]]));
    assert_eq!(g.done, Some(Done::Failed("Ablauf 1: Bild nicht gefunden, Makro gestoppt.".into())));

    // Some(0) schaut genau einmal, Skip überspringt.
    let l = lab();
    l.run(makro(vec![vec![look(Missing::Skip(1)), tap(b'A'), tap(b'B')]]));
    let looks = l.w().looks;
    assert_eq!((looks, l.typed().as_str()), (1, "B"));
}

#[test]
fn vanish_and_other_sizes() {
    let l = lab();
    l.show(&[("a.png", 30, 40)]);
    let p = l.start(makro(vec![vec![see(ImageStep { wait_for: WaitFor::Vanish, ..image("a.png") }), tap(b'A')]]));
    nap(120);
    assert!(l.typed().is_empty());
    l.show(&[]);
    l.end(p);
    assert_eq!(l.typed(), "A");

    // Um ein Viertel größer dargestellt, der Versatz wächst mit.
    l.show(&[("a groß", 100, 100)]);
    let s = ImageStep { any_size: true, accuracy: 0.8, offset: (8, 0), timeout_ms: Some(300), ..image("a.png") };
    l.run(count(makro(vec![vec![see(s)]]), 2));
    let c = l.clicks();
    assert_eq!(c.len(), 2, "{:?}", l.w().lines);
    assert!(c.iter().all(|c| (c.1 .0 - 125).abs() <= 1 && (c.1 .1 - 115).abs() <= 1), "{c:?}");
}

// ---- Kamera, Farbe, Wenn-dann

#[test]
fn camera_sum_is_exact_at_any_speed() {
    let l = lab();
    let moves: Vec<(u32, i32, i32)> = (0..200).map(|i| (i * 3 / 2, i as i32 % 7 - 2, -(i as i32 % 5))).collect();
    let want = moves.iter().fold((0, 0), |s, m| (s.0 + m.1, s.1 + m.2));
    let mut m = makro(vec![vec![step(Action::Look { moves })], vec![click(9, 9)]]);
    m.repeat.speed = 3.0;
    let t = Timer::start();
    l.run(m);
    t.within(95, 250);
    let looks = l.pick(|e| if let Out::Look(x, y) = e.e { Some((x, y)) } else { None });
    assert_eq!(looks.iter().fold((0, 0), |s, m| (s.0 + m.0, s.1 + m.1)), want);
    assert_eq!(looks.len(), 200);
    let by: Vec<bool> = l.pick(|e| matches!(e.e, Out::Look(..) | Out::Move(..)).then(|| matches!(e.e, Out::Look(..))));
    let from = by.iter().position(|b| *b).unwrap();
    assert!(by[from..from + 200].iter().all(|b| *b), "Klick mitten in der Kamerabewegung");
}

#[test]
fn color_appears_and_vanishes() {
    let l = lab();
    let ground = [100, 90 + 50 / 8, 90 + 40 / 8];
    let color = |x, y, wait_for, timeout_ms, missing| {
        step(Action::Color(ColorStep { x, y, rgb: ground, tolerance: 4, wait_for, timeout_ms, missing }))
    };
    l.show(&[("a.png", 30, 40)]);
    let m = makro(vec![vec![
        color(40, 50, WaitFor::Appear, None, Missing::Stop), tap(b'A'),
        color(40, 50, WaitFor::Vanish, None, Missing::Stop), tap(b'B'),
    ]]);
    let p = l.start(m);
    nap(100);
    assert_eq!(l.typed(), "");
    l.show(&[]);
    until("Farbe da", || l.typed() == "A");
    nap(80);
    assert_eq!(l.typed(), "A");
    l.show(&[("a.png", 30, 40)]);
    assert_eq!(l.end(p).hits, 1);
    assert_eq!(l.typed(), "AB");

    // Außerhalb des Bildschirms ist die Farbe einfach nicht da.
    let l = lab();
    for (x, y) in [(-5, 5), (5, 9999), (i32::MIN, i32::MAX), (i32::MAX, i32::MIN)] {
        let g = l.run(makro(vec![vec![
            color(x, y, WaitFor::Appear, Some(0), Missing::Skip(1)), tap(b'X'),
            color(x, y, WaitFor::Vanish, Some(0), Missing::Stop), tap(b'Y'),
        ]]));
        assert_eq!(g.done, Some(Done::Finished));
    }
    assert_eq!(l.typed(), "YYYY");
}

#[test]
fn branch_takes_the_topmost_and_returns() {
    let l = lab();
    l.show(&[("a.png", 30, 40), ("b.png", 300, 200)]);
    let (ta, tb) = (named("A", TrackMode::OnCall, vec![tap(b'A')]), named("B", TrackMode::OnCall, vec![tap(b'B'), tap(b'C')]));
    let cases = vec![case("c.png", Found::Click, Some(&ta)), case("b.png", Found::Click, Some(&tb)), case("a.png", Found::Click, Some(&ta))];
    let mut m = makro(vec![vec![tap(b'1'), branch(cases, None, Missing::Stop), tap(b'2')]]);
    m.tracks.extend([ta, tb]);
    let g = l.run(m);
    assert_eq!((g.done, g.hits), (Some(Done::Finished), 1));
    assert_eq!(l.typed(), "1BC2");
    assert_eq!(l.clicks(), [("wiedergabe".to_string(), mid(300, 200))]);
    assert_eq!(l.w().looks, 1, "alle Fälle auf demselben Bildschirmfoto");
}

#[test]
fn branch_with_colors_areas_and_no_match() {
    let l = lab();
    l.show(&[("a.png", 30, 40)]);
    let t = named("T", TrackMode::OnCall, vec![tap(b'T')]);
    let part = |x| Case { sight: Sight::Image { file: "a.png".into(), accuracy: 0.9, area: Some(Area { x, y: 0, w: 100, h: 100 }) }, found: Found::Nothing, run: None };
    let color = Case { sight: Sight::Color { x: 390, y: 290, rgb: [100, 126, 138], tolerance: 5 }, found: Found::Nothing, run: Some(t.id.clone()) };
    // Der erste Fall sucht am falschen Ort, danach zählt die Farbe.
    let mut m = makro(vec![vec![branch(vec![part(200), color, part(0)], None, Missing::Stop)]]);
    m.tracks.push(t);
    assert_eq!(l.run(m).done, Some(Done::Finished));
    assert_eq!(l.typed(), "T");

    // Nichts trifft zu, und eine leere Liste ist dasselbe.
    let l = lab();
    let none = vec![case("a.png", Found::Click, None)];
    l.run(makro(vec![vec![branch(none, Some(60), Missing::Skip(1)), tap(b'X'), branch(vec![], None, Missing::Skip(1)), tap(b'Y'), tap(b'Z')]]));
    assert_eq!(l.typed(), "Z");
}

#[test]
fn branch_loops_and_lost_tracks_fail_cleanly() {
    let l = lab();
    l.show(&[("a.png", 30, 40)]);
    // Zwei Abläufe rufen sich gegenseitig auf.
    let (mut x, mut y) = (named("X", TrackMode::OnCall, vec![]), named("Y", TrackMode::OnCall, vec![]));
    x.steps.push(branch(vec![case("a.png", Found::Nothing, Some(&y))], None, Missing::Stop));
    y.steps.push(branch(vec![case("a.png", Found::Nothing, Some(&x))], None, Missing::Stop));
    let mut m = makro(vec![vec![branch(vec![case("a.png", Found::Nothing, Some(&x))], None, Missing::Stop)]]);
    m.tracks.extend([x, y]);
    let g = l.run(m);
    assert!(matches!(&g.done, Some(Done::Failed(s)) if s.contains("im Kreis")), "{:?}", g.done);

    let gone = Track::new("weg", TrackMode::OnCall);
    let g = l.run(makro(vec![vec![branch(vec![case("a.png", Found::Nothing, Some(&gone))], None, Missing::Stop)]]));
    assert!(matches!(&g.done, Some(Done::Failed(s)) if s.contains("nicht mehr gibt")), "{:?}", g.done);
}

#[test]
fn next_round_in_called_track_restarts_the_caller() {
    let l = lab();
    l.show(&[("a.png", 30, 40)]);
    let t = named("T", TrackMode::OnCall, vec![tap(b'T'), see(ImageStep { timeout_ms: Some(0), missing: Missing::NextRound, ..image("b.png") }), tap(b'N')]);
    let mut m = count(makro(vec![vec![tap(b'M'), branch(vec![case("a.png", Found::Nothing, Some(&t))], None, Missing::Stop), tap(b'E')]]), 3);
    m.tracks.push(t);
    let g = l.run(m);
    assert_eq!((g.done, g.round), (Some(Done::Finished), 3));
    assert_eq!(l.typed(), "MTMTMT");
}

// ---- Fensterbindung und Pausen

#[test]
fn window_missing_then_back() {
    let l = lab();
    let p = l.start(bound(makro(vec![vec![tap(b'A'), click(10, 20), tap(b'B')], vec![tap(b'S')]])));
    nap(350);
    assert!(l.w().log.is_empty(), "ohne Fenster darf nichts gesendet werden");
    assert_eq!(p.progress().paused.as_deref(), Some(MISSING));
    l.w().win = win(500, 60);
    let g = l.end(p);
    assert_eq!(g.done, Some(Done::Finished));
    assert_eq!(l.clicks()[0].1, (510, 80));
    assert!(l.has_line("Pause: Fenster fehlt") && l.has_line("Es geht weiter nach"));
}

#[test]
fn inactive_window_gets_nothing_until_focused() {
    let l = lab();
    l.w().win = win(0, 0).map(|w| Win { active: false, ..w });
    let p = l.start(bound(makro(vec![vec![tap(b'A'), see(image("a.png"))], vec![click(5, 5)]])));
    l.show(&[("a.png", 30, 40)]);
    nap(300);
    assert!(l.w().log.is_empty() && l.w().looks == 0);
    assert_eq!(l.w().focus_calls, 1, "höchstens ein Versuch pro Sekunde");
    assert_eq!(p.progress().paused.as_deref(), Some(BEHIND));
    l.w().focus_works = true;
    assert_eq!(l.end(p).done, Some(Done::Finished));
    assert_eq!(l.w().focus_calls, 2);

    // Klappt es sofort, ist das keine Pause.
    let l = lab();
    l.w().focus_works = true;
    l.w().win = win(0, 0).map(|w| Win { active: false, ..w });
    l.run(bound(makro(vec![vec![tap(b'A')]])));
    assert!(!l.has_line("Pause: "), "{:?}", l.w().lines);
}

#[test]
fn losing_the_window_lifts_held_keys() {
    let l = lab();
    l.w().win = win(0, 0);
    let main = vec![key(b'W', Press::Down, 0), mouse(Press::Down, 30, 30), wait(200), mouse(Press::Up, 30, 30), key(b'W', Press::Up, 0)];
    let p = l.start(bound(makro(vec![main])));
    until("beides gedrückt", || l.pressed().len() == 2);
    l.w().win = None;
    until("losgelassen", || l.pressed().is_empty());
    let n = l.w().log.len();
    nap(300);
    assert_eq!(l.w().log.len(), n);
    // Zurück an anderer Stelle: wieder drücken, die Maus an der richtigen Stelle.
    l.w().win = win(100, 100);
    until("wieder gedrückt", || l.pressed().len() == 2);
    assert_eq!(l.w().cursor, (130, 130));
    let g = l.end(p);
    assert_eq!(g.done, Some(Done::Finished));
    assert_eq!(l.downs(b'W').len(), 2);
}

#[test]
fn clicks_follow_a_moving_window() {
    let l = lab();
    l.w().win = win(10, 10);
    l.show(&[("a.png", 30, 40)]);
    let area = Some(Area { x: 20, y: 30, w: 900, h: 60 });
    let p = l.start(bound(count(makro(vec![vec![see(ImageStep { area, ..image("a.png") }), click(7, 8), wait(30)]]), 12)));
    for i in 1..8 {
        nap(60);
        l.w().win = win(10 + i * 40, 10 + i * 5);
    }
    l.end(p);
    // Jeder Klick muss relativ zu einer der Fensterlagen stimmen, und das Fenster ist mitgewandert.
    let c = l.clicks();
    let origin: Vec<(i32, i32)> = c.iter().enumerate().map(|(i, c)| {
        let p = if i % 2 == 0 { mid(30, 40) } else { (7, 8) };
        (c.1 .0 - p.0, c.1 .1 - p.1)
    }).collect();
    assert!(origin.iter().all(|o| (o.0 - 10) % 40 == 0 && (o.0 - 10) / 8 == o.1 - 10), "{origin:?}");
    assert!(origin.last().unwrap().0 > origin[0].0 + 100, "{origin:?}");
}

#[test]
fn never_clicks_outside_or_through_other_windows() {
    let l = lab();
    l.w().win = win(50, 50);
    let drag = Action::Drag { button: Button::Left, x1: 5, y1: 5, x2: 999, y2: 5, ms: 30 };
    let at_cursor = Action::Click { button: Button::Left, press: Press::Tap, double: false, x: 0, y: 0, at_cursor: true };
    let edge = see(ImageStep { offset: (900, 0), ..image("a.png") });
    l.show(&[("a.png", 30, 40)]);
    l.run(bound(makro(vec![vec![step(at_cursor.clone()), click(-1, 5), click(5, H as i32), mouse(Press::Down, W as i32, 0), step(drag), edge, tap(b'A')]])));
    assert_eq!((l.clicks().len(), l.typed().as_str()), (0, "A"));
    assert!(l.has_line("außerhalb des Fensters"));

    // Von zwei Treffern liegt der Klickpunkt des rechten draußen: nur der linke zählt.
    l.show(&[("a.png", 30, 40), ("a.png", 370, 40)]);
    let g = l.run(bound(makro(vec![vec![see(ImageStep { all: true, offset: (30, 0), ..image("a.png") })]])));
    assert_eq!((l.clicks().len(), g.hits), (1, 1));
    assert!(!l.has_line("weitere"), "{:?}", l.w().lines);
    l.w().log.clear();

    // Eine Benachrichtigung liegt kurz über dem Klickpunkt.
    l.w().covered = true;
    l.w().cursor = (60, 60);
    let p = l.start(bound(makro(vec![vec![step(at_cursor)]])));
    nap(200);
    assert!(l.clicks().is_empty());
    l.w().covered = false;
    l.end(p);
    assert_eq!(l.clicks().len(), 1);
}

#[test]
fn real_input_pauses_and_resumes() {
    let mut l = lab();
    l.set.pause_on_user = true;
    let p = l.start(makro(vec![vec![wait(400), tap(b'A')], vec![key(b'W', Press::Down, 0)], vec![tap(b'E')]]));
    nap(100);
    assert!(l.downs(b'E').len() >= 2);
    l.w().user = Some(Instant::now());
    let t = Timer::start();
    until("alles losgelassen", || l.pressed().is_empty());
    t.within(0, 120);
    let n = l.w().log.len();
    // Erst wird losgelassen, dann gemeldet.
    until("Pause gemeldet", || p.progress().paused.as_deref() == Some(USER));
    nap(700);
    // Noch einmal angefasst: die Ruhezeit beginnt neu.
    l.w().user = Some(Instant::now());
    nap(700);
    assert_eq!(l.w().log.len(), n, "während der Pause wird nichts gesendet");
    let g = l.end(p);
    assert_eq!(g.done, Some(Done::Finished));
    assert_eq!((l.downs(b'A').len(), l.downs(b'W').len()), (1, 2));
    assert!(l.has_line("Pause: Du bist dran"));
}

#[test]
fn interrupted_click_starts_over() {
    // Genau zwischen Hinbewegen und Drücken fasst jemand die Maus an und schiebt sie weg.
    let first = AtomicBool::new(true);
    let mut l = lab_with(move |pc, c| {
        if matches!(c, Call::Send(Out::Move(..))) && first.swap(false, Ordering::Relaxed) {
            let mut w = pc.w();
            w.user = Some(Instant::now());
            w.cursor = (333, 222);
            w.log.push(Ev { at: Instant::now(), by: "Mensch".into(), e: Out::Move(333, 222) });
        }
    });
    l.set.pause_on_user = true;
    let p = l.start(makro(vec![vec![click(50, 60)]]));
    l.end(p);
    assert_eq!(l.clicks(), [("wiedergabe".to_string(), (50, 60))]);
}

#[test]
fn time_limit_runs_on_while_paused() {
    let l = lab();
    let t = Timer::start();
    let g = l.run(seconds(bound(makro(vec![vec![tap(b'A')], vec![see(image("a.png"))]])), 1));
    assert_eq!(g.done, Some(Done::TimeUp));
    t.within(990, 1200);
    assert!(l.w().log.is_empty());
}

#[test]
fn screen_corner_stops() {
    let l = lab();
    let p = l.start(busy());
    nap(50);
    p.sh.real.corner.store(true, Ordering::Relaxed);
    assert_eq!(l.end(p).done, Some(Done::Stopped));
    assert!(l.has_line("Bildschirmecke"));
}

#[test]
fn five_thousand_fast_rounds() {
    let l = lab();
    l.w().win = win(0, 0);
    let main = vec![
        key(b'A', Press::Down, 0), key(b'A', Press::Up, 0), step(Action::Look { moves: vec![(0, 1, -1)] }),
        Step { enabled: false, ..tap(b'X') },
    ];
    let side = vec![step(Action::Scroll { notches: 1, horizontal: false, at: None })];
    let mut m = bound(count(makro(vec![main, side, vec![key(b'S', Press::Down, 0)]]), 5000));
    m.repeat.speed = 100.0;
    let t = Instant::now();
    let g = l.run(m);
    println!("5000 Runden in {:?}", t.elapsed());
    assert_eq!((g.done, g.round), (Some(Done::Finished), 5000));
    assert_eq!(l.downs(b'A').len(), 5000);
    let looks = l.pick(|e| matches!(e.e, Out::Look(1, -1)).then_some(()));
    assert_eq!(looks.len(), 5000);
    assert!(l.w().lines.len() < 6, "{:?}", l.w().lines);
}

fn endless(mut m: Macro) -> Macro {
    m.repeat.mode = RepeatMode::Endless;
    m
}

#[test]
fn guard_does_something_else_when_nothing_moves() {
    let mut l = lab();
    l.set.phone.url = "https://ntfy.sh/probe".into();
    l.show(&[("a.png", 100, 100)]);
    let mut m = endless(makro(vec![vec![see(image("a.png")), wait(5)]]));
    let help = named("Hilfe", TrackMode::OnCall, vec![tap(b'R')]);
    m.guard = Guard { on: true, tries: 3, idle_min: 0, run: Some(help.id.clone()) };
    m.tracks.push(help);
    let p = l.start(m.clone());
    until("Hilfe läuft", || !l.downs(b'R').is_empty());
    assert_eq!(l.clicks().len(), 3);
    assert_eq!(p.take_tally().stuck, 1);
    assert!(l.has_line("Hängt fest: „a“ wurde 3-mal"));
    // Ein anderes Bild heißt, dass es vorangeht.
    p.stop();
    l.end(p);
    assert_eq!(l.w().notes, [("Test: Hängt fest: „a“ wurde 3-mal angeklickt, ohne dass sich etwas getan hat".to_string(), false)]);

    let l = lab();
    l.show(&[("a.png", 100, 100), ("b.png", 200, 100)]);
    m.tracks[0].steps = vec![see(image("a.png")), see(image("b.png"))];
    m = count(Macro { repeat: Repeat::default(), ..m }, 6);
    let p = l.start(m);
    let g = l.end(p);
    assert_eq!((g.done, l.clicks().len(), l.downs(b'R').len()), (Some(Done::Finished), 12, 0));
}

#[test]
fn guard_leaves_working_macros_alone() {
    // Der Knopf verschwindet nach jedem Klick und kommt später wieder: Das ist kein Festhängen.
    let l = lab();
    let mut m = endless(makro(vec![vec![see(image("a.png")), wait(5)]]));
    m.guard = Guard { on: true, tries: 2, idle_min: 0, run: None };
    let p = l.start(m.clone());
    for n in 1..=4 {
        l.show(&[("a.png", 100, 100)]);
        until("Klick", || l.clicks().len() >= n);
        l.show(&[]);
        nap(300);
    }
    p.stop();
    assert_eq!(p.take_tally().stuck, 0, "{:?}", l.w().lines);
    l.end(p);

    // Lange gewollte Pausen und Treffer in Nebenabläufen sind auch keins, echte Stille schon.
    let l = lab();
    m.tracks[0].steps = vec![wait(600)];
    m.guard = Guard { on: true, tries: 9, idle_min: 3, run: None };
    let p = l.start(m.clone());
    nap(900);
    assert_eq!(p.take_tally().stuck, 0);
    p.stop();
    l.end(p);

    let l = lab();
    m.tracks[0].steps = vec![see(image("a.png"))];
    let p = l.start(m);
    until("Stille bemerkt", || p.progress().done.is_some() || l.has_line("kein Treffer"));
    p.stop();
    l.end(p);
}

#[test]
fn guard_help_comes_to_an_end() {
    let l = lab();
    l.show(&[("a.png", 100, 100)]);
    let mut m = endless(makro(vec![vec![see(image("a.png")), wait(5)]]));
    let mut forever = image("b.png");
    forever.timeout_ms = None;
    let help = named("Hilfe", TrackMode::OnCall, vec![see(forever)]);
    m.guard = Guard { on: true, tries: 2, idle_min: 0, run: Some(help.id.clone()) };
    m.tracks.push(help);
    let p = l.start(m);
    until("Hilfe abgebrochen", || l.has_line("Die Hilfe kam nicht zum Ende"));
    let n = l.clicks().len();
    until("Es geht weiter", || l.clicks().len() > n);
    p.stop();
    l.end(p);
}

#[test]
fn everything_grows_with_the_window() {
    let l = lab();
    l.w().win = win(50, 20);
    l.show(&[("a groß", 200, 100)]);
    let mut im = image("a.png");
    // Beim Einrichten war das Fenster 320 × 240, jetzt ist es 400 × 300.
    im.area = Some(Area { x: 150, y: 70, w: 60, h: 50 });
    let mut m = bound(makro(vec![vec![see(im), click(80, 40)]]));
    m.fit = Some(Fit { w: 320, h: 240, mode: FitMode::Scale });
    l.run(m.clone());
    let got: Vec<_> = l.clicks().into_iter().map(|c| c.1).collect();
    assert_eq!(got.len(), 2);
    assert!((got[0].0 - 265).abs() <= 1 && (got[0].1 - 135).abs() <= 1, "{got:?}");
    assert_eq!(got[1], (150, 70));

    // Statt mitzuwachsen, kann auch das Fenster seine alte Größe bekommen.
    m.tracks[0].steps = vec![wait(1)];
    m.fit = Some(Fit { w: 320, h: 240, mode: FitMode::Resize });
    l.run(m);
    assert_eq!(l.w().sizes, [(320, 240)]);
}

#[test]
fn numbers_decide() {
    let l = lab();
    let buy = named("Kaufen", TrackMode::OnCall, vec![tap(b'K')]);
    let sight = |above| Sight::Number { area: Area { x: 10, y: 10, w: 80, h: 20 }, above, value: "10K".into() };
    let to = |above, run: &Track| Case { sight: sight(above), found: Found::Nothing, run: Some(run.id.clone()) };
    let mut m = makro(vec![vec![branch(vec![to(true, &buy)], None, Missing::Continue)]]);
    m.tracks.push(buy);
    l.w().number = Some(9_999.0);
    let p = l.start(m.clone());
    nap(700);
    assert!(l.downs(b'K').is_empty());
    // Einmal gar nichts zu lesen, zählt nicht als kleine Zahl.
    l.w().number = None;
    nap(300);
    l.w().number = Some(10_000.0);
    l.end(p);
    assert_eq!(l.downs(b'K').len(), 1);

    // Ohne lesbaren Wert trifft der Fall nie zu, und das steht im Protokoll.
    let Action::Branch(b) = &mut m.tracks[0].steps[0].action else { panic!() };
    b.timeout_ms = Some(300);
    let Sight::Number { value, .. } = &mut b.cases[0].sight else { panic!() };
    *value = "viel".into();
    l.run(m);
    assert!(l.downs(b'K').len() == 1 && l.has_line("„viel“ ist keine Zahl"));
}

#[test]
fn a_missing_window_is_reported_once() {
    let mut l = lab();
    l.set.phone.url = "https://ntfy.sh/probe".into();
    l.w().win = win(0, 0);
    let p = l.start(bound(endless(makro(vec![vec![tap(b'A'), wait(20)]]))));
    until("läuft", || !l.downs(b'A').is_empty());
    l.w().win = None;
    until("Fenster weg", || !l.w().notes.is_empty());
    nap(300);
    l.w().win = win(0, 0);
    until("Fenster wieder da", || l.w().notes.len() == 2);
    p.stop();
    l.end(p);
    assert_eq!(l.w().notes.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), [
        "Test: „Spiel“ ist nicht mehr offen, das Makro wartet.",
        "Test: „Spiel“ ist wieder da, es geht weiter.",
    ]);
}

#[test]
fn messages_go_out_with_a_photo_of_the_window_only() {
    let mut l = lab();
    let note = |shot| step(Action::Notify { text: "Geschafft!".into(), shot });
    let m = bound(makro(vec![vec![note(true)]]));
    l.w().win = win(0, 0);
    l.show(&[("a.png", 10, 10)]);
    l.run(m.clone());
    assert!(l.w().notes.is_empty() && l.has_line("Adresse"), "{:?}", l.w().lines);

    l.set.phone.url = "https://ntfy.sh/probe".into();
    l.set.phone.ended = false;
    l.run(m.clone());
    assert_eq!(l.w().notes, [("Test: Geschafft!".to_string(), true)]);
    // Ohne gebundenes Fenster gibt es kein Foto, und das Ende kommt auf Wunsch dazu.
    l.set.phone.ended = true;
    l.w().notes.clear();
    l.run(Macro { target: None, ..m });
    let notes = l.w().notes.clone();
    assert_eq!((notes.len(), &notes[0]), (2, &("Test: Geschafft!".to_string(), false)));
}
