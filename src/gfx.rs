//! Zeichnen mit Direct2D und DirectWrite auf einer Composition-Swapchain, darunter das Glas von Windows.
//! Alle Maße in DIP. Flächen rasten auf ganze Pixel ein, damit Kanten bei jeder Skalierung scharf bleiben.

use crate::lang::{self, Lang};
use crate::vision::Frame;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Foundation::Numerics::{Matrix3x2, Vector2, Vector3};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{BOOL, D2DERR_RECREATE_TARGET, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::*;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn inset(self, d: f32) -> R {
        R::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn offset(self, dx: f32, dy: f32) -> R {
        R::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    /// Streifen oben abschneiden und liefern.
    pub fn cut_top(&mut self, d: f32) -> R {
        let d = d.min(self.h);
        let out = R::new(self.x, self.y, self.w, d);
        self.y += d;
        self.h -= d;
        out
    }
    pub fn cut_bottom(&mut self, d: f32) -> R {
        let d = d.min(self.h);
        self.h -= d;
        R::new(self.x, self.y + self.h, self.w, d)
    }
    pub fn cut_left(&mut self, d: f32) -> R {
        let d = d.min(self.w);
        let out = R::new(self.x, self.y, d, self.h);
        self.x += d;
        self.w -= d;
        out
    }
    pub fn cut_right(&mut self, d: f32) -> R {
        let d = d.min(self.w);
        self.w -= d;
        R::new(self.x + self.w, self.y, d, self.h)
    }
    /// Rechteck dieser Größe, mittig in self.
    pub fn center(&self, w: f32, h: f32) -> R {
        R::new(self.x + (self.w - w) / 2.0, self.y + (self.h - h) / 2.0, w, h)
    }
    /// Schnittmenge, notfalls mit Breite oder Höhe 0.
    pub fn intersect(&self, o: R) -> R {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        R::new(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

/// Farbe rgba, nicht vormultipliziert.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct C(pub f32, pub f32, pub f32, pub f32);

impl C {
    pub const WHITE: C = C(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: C = C(0.0, 0.0, 0.0, 1.0);
    pub const CLEAR: C = C(0.0, 0.0, 0.0, 0.0);

    /// 0xRRGGBB, deckend.
    pub const fn hex(v: u32) -> C {
        C(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0)
    }
    /// Gleiche Farbe mit anderer Deckkraft.
    pub const fn a(self, a: f32) -> C {
        C(self.0, self.1, self.2, a)
    }
    /// Deckkraft malnehmen.
    pub fn fade(self, f: f32) -> C {
        C(self.0, self.1, self.2, self.3 * f)
    }
    pub fn mix(self, o: C, t: f32) -> C {
        let m = |a: f32, b: f32| a + (b - a) * t;
        C(m(self.0, o.0), m(self.1, o.1), m(self.2, o.2), m(self.3, o.3))
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

/// Geprüfte Zeichen aus Segoe Fluent Icons.
pub mod sym {
    pub const ADD: char = '\u{E710}';
    pub const CLOSE: char = '\u{E711}';
    pub const MORE: char = '\u{E712}';
    pub const MINIMIZE: char = '\u{E738}';
    pub const CHECK: char = '\u{E73E}';
    pub const SETTINGS: char = '\u{E713}';
    pub const SLIDERS: char = '\u{E9E9}';
    pub const EDIT: char = '\u{E70F}';
    pub const COPY: char = '\u{E8C8}';
    pub const DELETE: char = '\u{E74D}';
    pub const SAVE: char = '\u{E74E}';
    pub const IMPORT: char = '\u{E896}';
    pub const EXPORT: char = '\u{E898}';
    pub const OPEN: char = '\u{E8A7}';
    pub const UNDO: char = '\u{E7A7}';
    pub const REDO: char = '\u{E7A6}';
    pub const UP: char = '\u{E74A}';
    pub const DOWN: char = '\u{E74B}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
    pub const CHEVRON_UP: char = '\u{E70E}';
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const CHEVRON_LEFT: char = '\u{E76B}';
    /// Gefülltes Dreieck.
    pub const PLAY: char = '\u{F5B0}';
    pub const PAUSE: char = '\u{F8AE}';
    /// Leerer Rahmen. Ein gefülltes Stopp-Quadrat besser mit `fill` zeichnen.
    pub const STOP: char = '\u{E71A}';
    pub const RECORD: char = '\u{E7C8}';
    pub const REPEAT: char = '\u{E8EE}';
    pub const REFRESH: char = '\u{E72C}';
    pub const MOUSE: char = '\u{E962}';
    pub const POINTER: char = '\u{E8B0}';
    pub const TOUCH: char = '\u{E815}';
    pub const DRAG: char = '\u{E7C2}';
    pub const SCROLL: char = '\u{E8CB}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const GAMEPAD: char = '\u{E7FC}';
    pub const TEXT: char = '\u{E8D2}';
    pub const WAIT: char = '\u{E823}';
    pub const STOPWATCH: char = '\u{E916}';
    pub const IMAGE: char = '\u{E91B}';
    pub const IMAGES: char = '\u{E8B9}';
    pub const SEARCH: char = '\u{E721}';
    pub const CROP: char = '\u{E7A8}';
    pub const CAMERA: char = '\u{E722}';
    pub const EYE: char = '\u{E890}';
    pub const EYE_OFF: char = '\u{ED1A}';
    pub const PALETTE: char = '\u{E790}';
    pub const PIPETTE: char = '\u{EF3C}';
    /// Zwei Pfeile, für Wenn-dann.
    pub const SWITCH: char = '\u{E8AB}';
    pub const BRANCH: char = '\u{F003}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const FOLDER_OPEN: char = '\u{E838}';
    pub const WINDOW: char = '\u{E737}';
    pub const SCREEN: char = '\u{E7F4}';
    pub const PIN: char = '\u{E718}';
    pub const LOCK: char = '\u{E72E}';
    pub const POWER: char = '\u{E7E8}';
    pub const BOLT: char = '\u{E945}';
    pub const INFO: char = '\u{E946}';
    pub const HELP: char = '\u{E9CE}';
    pub const WARNING: char = '\u{E7BA}';
    pub const ERROR: char = '\u{E783}';
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Al {
    L,
    C,
    R,
}

/// Fertig hochgeladenes Bild, Maße in Bildpunkten.
#[derive(Clone)]
pub struct Pic {
    bmp: ID2D1Bitmap1,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Fam {
    Text,
    Icon,
}

struct Fmt {
    f: IDWriteTextFormat,
    dots: IDWriteInlineObject,
}

#[derive(Clone)]
struct Lay {
    l: IDWriteTextLayout,
    base: f32,
    w: f32,
    h: f32,
    used: u64,
}

/// Composition-Baum eines Fensters. Überlebt ein verlorenes Zeichengerät, denn ein Fenster
/// darf nur ein DesktopWindowTarget haben.
struct Comp {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    back: SpriteVisual,
    shape: CompositionRoundedRectangleGeometry,
    front: SpriteVisual,
    surface: CompositionSurfaceBrush,
    hwnd: HWND,
    glass_on: Cell<bool>,
}

thread_local! {
    static QUEUE: OnceCell<Option<DispatcherQueueController>> = const { OnceCell::new() };
    static COMPS: RefCell<HashMap<isize, Weak<Comp>>> = RefCell::new(HashMap::new());
}

impl Comp {
    fn of(hwnd: HWND) -> Result<Rc<Comp>> {
        let key = hwnd.0 as isize;
        if let Some(c) = COMPS.with(|m| m.borrow().get(&key).and_then(|w| w.upgrade())) {
            return Ok(c);
        }
        QUEUE.with(|q| {
            // Schlägt fehl, wenn der Thread schon eine Warteschlange hat. Dann nehmen wir die.
            q.get_or_init(|| unsafe {
                CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                })
                .ok()
            });
        });
        let compositor = Compositor::new()?;
        let desktop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe { desktop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = compositor.CreateContainerVisual()?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        let back = compositor.CreateSpriteVisual()?;
        back.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        back.SetBorderMode(CompositionBorderMode::Soft)?;
        let surface = compositor.CreateSurfaceBrush()?;
        surface.SetStretch(CompositionStretch::None)?;
        surface.SetHorizontalAlignmentRatio(0.0)?;
        surface.SetVerticalAlignmentRatio(0.0)?;
        let front = compositor.CreateSpriteVisual()?;
        front.SetBrush(&surface)?;
        root.Children()?.InsertAtTop(&back)?;
        root.Children()?.InsertAtTop(&front)?;
        target.SetRoot(&root)?;
        let c = Rc::new(Comp { compositor, _target: target, back, shape, front, surface, hwnd, glass_on: Cell::new(false) });
        COMPS.with(|m| {
            let mut m = m.borrow_mut();
            m.retain(|_, w| w.strong_count() > 0);
            m.insert(key, Rc::downgrade(&c));
        });
        Ok(c)
    }
}

enum Out {
    /// Ohne Composition-Baum hängt die Swapchain direkt am Fenster.
    Window { swap: IDXGISwapChain1, comp: Option<Rc<Comp>> },
    Offscreen,
}

/// Abgeschnittene Texte, damit Übersetzungen auffallen, die nicht passen.
#[cfg(test)]
pub static CUT: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

pub struct Gfx {
    out: Out,
    w: u32,
    h: u32,
    scale: f32,
    factory: ID2D1Factory1,
    dev: ID2D1Device,
    dxgi: IDXGIDevice3,
    dc: ID2D1DeviceContext,
    /// Zweiter Kontext für Vorberechnetes, während auf dem ersten gezeichnet wird.
    aux: ID2D1DeviceContext,
    target: Option<ID2D1Bitmap1>,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    blur: ID2D1Effect,
    sat: ID2D1Effect,
    mix: ID2D1Effect,
    dw: IDWriteFactory,
    text_family: PCWSTR,
    display_family: PCWSTR,
    icon_family: PCWSTR,
    /// Sprache, für die die Schriften gewählt sind. Chinesisch braucht andere Zeichenformen.
    lang: Lang,
    formats: HashMap<(Fam, u32, u16), Rc<Fmt>>,
    layouts: HashMap<u64, Lay>,
    gradients: HashMap<([u32; 8], bool), ID2D1LinearGradientBrush>,
    glows: HashMap<[u32; 4], ID2D1RadialGradientBrush>,
    grain: Option<ID2D1BitmapBrush1>,
    shadows: HashMap<[u32; 5], (ID2D1Bitmap1, u64)>,
    copies: HashMap<(u32, u32), (ID2D1Bitmap1, u64)>,
    images: HashMap<PathBuf, (Option<Pic>, u64)>,
    clips: Vec<R>,
    opacity: Vec<bool>,
    shape: Option<(R, f32)>,
    /// Glas hinter dem Fenster erlaubt.
    backdrop: bool,
    transparent: bool,
    frame: u64,
}

fn device() -> Result<ID3D11Device> {
    let mut last = None;
    for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut dev = None;
        let r = unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
        };
        match (r, dev) {
            (Ok(()), Some(d)) => return Ok(d),
            (Err(e), _) => last = Some(e),
            _ => {}
        }
    }
    Err(last.unwrap_or_else(|| D2DERR_RECREATE_TARGET.into()))
}

/// Mit `hwnd` deckend und direkt am Fenster, sonst mit Transparenz für die Composition.
fn swapchain(dev: &ID3D11Device, hwnd: Option<HWND>, w: u32, h: u32) -> Result<IDXGISwapChain1> {
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: w,
        Height: h,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: if hwnd.is_some() { DXGI_ALPHA_MODE_IGNORE } else { DXGI_ALPHA_MODE_PREMULTIPLIED },
        ..Default::default()
    };
    unsafe {
        let dxgi: IDXGIDevice1 = dev.cast()?;
        let _ = dxgi.SetMaximumFrameLatency(1);
        let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        match hwnd {
            Some(hwnd) => {
                let s = factory.CreateSwapChainForHwnd(dev, hwnd, &desc, None, None)?;
                let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
                Ok(s)
            }
            None => factory.CreateSwapChainForComposition(dev, &desc, None),
        }
    }
}

fn bitmap_props(dpi: f32, alpha: D2D1_ALPHA_MODE, options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha },
        dpiX: dpi,
        dpiY: dpi,
        bitmapOptions: options,
        colorContext: ManuallyDrop::new(None),
    }
}

fn set_float(e: &ID2D1Effect, prop: i32, v: f32) {
    unsafe {
        let _ = e.SetValue(prop as u32, D2D1_PROPERTY_TYPE_FLOAT, &v.to_ne_bytes());
    }
}

fn move_by(x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y }
}

const PREMUL: D2D1_ALPHA_MODE = D2D1_ALPHA_MODE_PREMULTIPLIED;

impl Gfx {
    /// Fenster mit Hintergrund-Glas. Maße in Pixeln.
    /// Nötig sind WS_POPUP und WS_EX_NOREDIRECTIONBITMAP, sonst malt Windows eine deckende Fläche darunter.
    pub fn new(hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        let (w, h) = (w.max(1), h.max(1));
        let dev = device()?;
        let swap = swapchain(&dev, None, w, h)?;
        let comp = Comp::of(hwnd)?;
        unsafe {
            let interop: ICompositorInterop = comp.compositor.cast()?;
            comp.surface.SetSurface(&interop.CreateCompositionSurfaceForSwapChain(&swap)?)?;
        }
        comp.front.SetSize(Vector2 { X: w as f32, Y: h as f32 })?;
        Self::build(&dev, Out::Window { swap, comp: Some(comp) }, w, h, scale)
    }

    /// Deckendes Fenster ohne Composition. Braucht als einziges keine Nachrichten außer denen von `hwnd`
    /// und passt damit für die eigene Nachrichtenschleife der Bildschirmauswahl.
    pub fn flat(hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        let (w, h) = (w.max(1), h.max(1));
        let dev = device()?;
        let swap = swapchain(&dev, Some(hwnd), w, h)?;
        let mut g = Self::build(&dev, Out::Window { swap, comp: None }, w, h, scale)?;
        (g.backdrop, g.transparent) = (false, false);
        Ok(g)
    }

    /// Fenster ohne Glas dahinter, etwa für ein Overlay. `glass` hat hier keine Wirkung, `transparent` ist false.
    /// Klickdurchlässig wird es mit WS_POPUP und WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT
    /// | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW (dazu WS_EX_TOPMOST, zeigen mit SW_SHOWNOACTIVATE).
    /// SetLayeredWindowAttributes ist dabei nicht nötig, das Bild kommt über die Composition.
    pub fn plain(hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        let mut g = Self::new(hwnd, w, h, scale)?;
        (g.backdrop, g.transparent) = (false, false);
        Ok(g)
    }

    /// Ohne Fenster, für PNG-Aufnahmen und Tests.
    pub fn offscreen(w: u32, h: u32, scale: f32) -> Result<Gfx> {
        Self::build(&device()?, Out::Offscreen, w.max(1), h.max(1), scale)
    }

    fn build(dev: &ID3D11Device, out: Out, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi: IDXGIDevice3 = dev.cast()?;
            let d2d = factory.CreateDevice(&dxgi)?;
            // Voreinstellung wäre viermal so viel, für eine so kleine Oberfläche unnötig.
            d2d.SetMaximumTextureMemory(64 << 20);
            let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let aux = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            // Über ID2D1Factory, die Version aus Factory1 liefert einen anderen Typ.
            let round = factory.cast::<ID2D1Factory>()?.CreateStrokeStyle(&round, None)?;
            let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &(D2D1_BORDER_MODE_HARD.0 as u32).to_ne_bytes(),
            )?;
            let sat = dc.CreateEffect(&CLSID_D2D1Saturation)?;
            sat.SetInput(0, &blur.GetOutput()?, true);
            set_float(&sat, D2D1_SATURATION_PROP_SATURATION.0, 1.35);
            let mix = dc.CreateEffect(&CLSID_D2D1ArithmeticComposite)?;
            mix.SetInput(0, &sat.GetOutput()?, true);
            let brush = dc.CreateSolidColorBrush(&C::WHITE.d2d(), None)?;

            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            dw.GetSystemFontCollection(&mut fonts, false)?;
            let has = |name: PCWSTR| {
                let (mut i, mut found) = (0, BOOL(0));
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(name, &mut i, &mut found).is_ok()) && found.as_bool()
            };
            let pick = |a: PCWSTR, b: PCWSTR| if has(a) { a } else { b };
            let mut g = Gfx {
                out,
                w,
                h,
                scale: scale.max(0.25),
                factory,
                dev: d2d,
                dxgi,
                dc,
                aux,
                target: None,
                brush,
                round,
                blur,
                sat,
                mix,
                text_family: pick(w!("Segoe UI Variable Text"), w!("Segoe UI")),
                display_family: pick(w!("Segoe UI Variable Display"), w!("Segoe UI")),
                icon_family: pick(w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")),
                dw,
                lang: lang::now(),
                formats: HashMap::new(),
                layouts: HashMap::new(),
                gradients: HashMap::new(),
                glows: HashMap::new(),
                grain: None,
                shadows: HashMap::new(),
                copies: HashMap::new(),
                images: HashMap::new(),
                clips: vec![],
                opacity: vec![],
                shape: None,
                backdrop: true,
                transparent: transparency_on(),
                frame: 0,
            };
            g.make_target()?;
            Ok(g)
        }
    }

    fn make_target(&mut self) -> Result<()> {
        let dpi = 96.0 * self.scale;
        unsafe {
            let t = match &self.out {
                Out::Window { swap, .. } => {
                    let s: IDXGISurface = swap.GetBuffer(0)?;
                    let p = bitmap_props(dpi, PREMUL, D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW);
                    self.dc.CreateBitmapFromDxgiSurface(&s, Some(&p))?
                }
                Out::Offscreen => self.dc.CreateBitmap(
                    D2D_SIZE_U { width: self.w, height: self.h },
                    None,
                    0,
                    &bitmap_props(dpi, PREMUL, D2D1_BITMAP_OPTIONS_TARGET),
                )?,
            };
            self.dc.SetTarget(&t);
            self.dc.SetDpi(dpi, dpi);
            self.aux.SetDpi(dpi, dpi);
            self.target = Some(t);
        }
        Ok(())
    }

    /// Neue Größe in Pixeln und neue Skalierung.
    pub fn resize(&mut self, w: u32, h: u32, scale: f32) -> Result<()> {
        let (w, h, scale) = (w.max(1), h.max(1), scale.max(0.25));
        if (w, h, scale) == (self.w, self.h, self.scale) {
            return Ok(());
        }
        unsafe { self.dc.SetTarget(None) };
        self.target = None;
        if scale != self.scale {
            self.shadows.clear();
            self.grain = None;
        }
        self.copies.clear();
        (self.w, self.h, self.scale) = (w, h, scale);
        if let Out::Window { swap, comp } = &self.out {
            unsafe { swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))? };
            if let Some(comp) = comp {
                comp.front.SetSize(Vector2 { X: w as f32, Y: h as f32 })?;
            }
        }
        self.make_target()?;
        if let Some((r, radius)) = self.shape.take() {
            self.glass(r, radius);
        }
        Ok(())
    }

    /// Zwischenspeicher leeren und Grafikspeicher freigeben, etwa wenn das Fenster in die Taskleiste verschwindet.
    /// Das nächste Bild baut alles Nötige neu auf.
    pub fn trim(&mut self) {
        self.layouts.clear();
        self.formats.clear();
        self.gradients.clear();
        self.glows.clear();
        self.grain = None;
        self.shadows.clear();
        self.copies.clear();
        self.images.clear();
        unsafe {
            self.blur.SetInput(0, None, true);
            self.mix.SetInput(1, None, true);
            self.dev.ClearResources(0);
            self.dxgi.Trim();
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }
    /// Zeichenfläche in DIP.
    pub fn size(&self) -> (f32, f32) {
        (self.w as f32 / self.scale, self.h as f32 / self.scale)
    }
    /// false: Windows zeigt gerade keine Transparenz, Flächen müssen von selbst lesbar sein.
    pub fn transparent(&self) -> bool {
        self.transparent
    }
    /// Transparenz-Einstellung neu lesen (bei WM_SETTINGCHANGE), true bei Änderung.
    pub fn refresh_transparency(&mut self) -> bool {
        std::mem::replace(&mut self.transparent, self.backdrop && transparency_on()) != self.transparent
    }

    /// Form des Hintergrund-Glases samt weichen Ecken.
    pub fn glass(&mut self, r: R, radius: f32) {
        let r = self.snap(r);
        if self.shape == Some((r, radius)) {
            return;
        }
        self.shape = Some((r, radius));
        let Out::Window { comp: Some(comp), .. } = &self.out else { return };
        if !self.backdrop {
            return;
        }
        let s = self.scale;
        let apply = || -> Result<()> {
            if !comp.glass_on.replace(true) {
                let on = BOOL(1);
                unsafe {
                    DwmSetWindowAttribute(comp.hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4)?;
                }
                comp.back.SetBrush(&comp.compositor.CreateHostBackdropBrush()?)?;
            }
            let size = Vector2 { X: r.w * s, Y: r.h * s };
            comp.back.SetOffset(Vector3 { X: r.x * s, Y: r.y * s, Z: 0.0 })?;
            comp.back.SetSize(size)?;
            comp.shape.SetSize(size)?;
            comp.shape.SetCornerRadius(Vector2 { X: radius * s, Y: radius * s })
        };
        if apply().is_err() {
            self.transparent = false;
        }
    }

    pub fn begin(&mut self) {
        self.frame += 1;
        self.clips.clear();
        self.opacity.clear();
        unsafe {
            self.dc.BeginDraw();
            self.dc.Clear(Some(&C::CLEAR.d2d()));
        }
    }

    /// Err bedeutet: Gerät verloren, Gfx neu anlegen.
    pub fn end(&mut self) -> Result<()> {
        while !self.opacity.is_empty() {
            self.pop_opacity();
        }
        while !self.clips.is_empty() {
            self.pop_clip();
        }
        unsafe {
            self.dc.EndDraw(None, None)?;
            if let Out::Window { swap, .. } = &self.out {
                swap.Present(1, DXGI_PRESENT(0)).ok()?;
            }
        }
        // Was lange nicht gebraucht wurde, darf gehen.
        if self.frame % 64 == 0 {
            let old = self.frame.saturating_sub(120);
            self.layouts.retain(|_, l| l.used > old);
            self.shadows.retain(|_, s| s.1 > old);
            self.copies.retain(|_, s| s.1 > old);
            self.images.retain(|_, i| i.1 > old);
            // Pinsel und Formate sind klein und schnell neu gebaut, hier genügt eine Obergrenze.
            if self.gradients.len() > 64 {
                self.gradients.clear();
            }
            if self.glows.len() > 32 {
                self.glows.clear();
            }
            if self.formats.len() > 32 {
                self.formats.clear();
            }
        }
        Ok(())
    }

    // ---- Formen ----

    /// Auf ganze Pixel einrasten.
    pub fn px(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }
    fn snap(&self, r: R) -> R {
        let (x, y) = (self.px(r.x), self.px(r.y));
        let one = 1.0 / self.scale;
        let side = |a: f32, b: f32, len: f32| if len > 0.0 { (self.px(b) - a).max(one) } else { 0.0 };
        R::new(x, y, side(x, r.right(), r.w), side(y, r.bottom(), r.h))
    }
    /// Haarlinie: ein Pixel, ab doppelter Skalierung zwei.
    pub fn hair(&self) -> f32 {
        self.scale.floor().max(1.0) / self.scale
    }
    fn ink(&self, c: C) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2d()) };
        &self.brush
    }
    fn rounded(r: R, radius: f32) -> D2D1_ROUNDED_RECT {
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }
    }

    pub fn fill(&mut self, r: R, radius: f32, c: C) {
        let r = self.snap(r);
        if r.is_empty() || c.3 <= 0.0 {
            return;
        }
        unsafe {
            if radius <= 0.0 {
                self.dc.FillRectangle(&r.d2d(), self.ink(c));
            } else {
                self.dc.FillRoundedRectangle(&Self::rounded(r, radius), self.ink(c));
            }
        }
    }

    /// Kontur, liegt vollständig innerhalb von r.
    pub fn stroke(&mut self, r: R, radius: f32, width: f32, c: C) {
        let r = self.snap(r);
        if r.is_empty() || c.3 <= 0.0 {
            return;
        }
        let i = r.inset(width / 2.0);
        unsafe {
            self.dc.DrawRoundedRectangle(&Self::rounded(i, radius - width / 2.0), self.ink(c), width, None);
        }
    }

    /// Glaskante: Haarlinie mit Verlauf, oben hell, unten schwach.
    pub fn edge(&mut self, r: R, radius: f32, top: C, bottom: C) {
        let r = self.snap(r);
        if r.is_empty() {
            return;
        }
        let width = self.hair();
        let i = r.inset(width / 2.0);
        // Der größte Teil des Abfalls sitzt oben, wie bei Licht, das auf eine Glaskante trifft.
        let Some(b) = self.gradient(r, top, bottom, true) else { return };
        unsafe { self.dc.DrawRoundedRectangle(&Self::rounded(i, radius - width / 2.0), &b, width, None) };
    }

    /// Fläche mit senkrechtem Verlauf.
    pub fn fill_gradient(&mut self, r: R, radius: f32, top: C, bottom: C) {
        let r = self.snap(r);
        if r.is_empty() {
            return;
        }
        let Some(b) = self.gradient(r, top, bottom, false) else { return };
        unsafe { self.dc.FillRoundedRectangle(&Self::rounded(r, radius), &b) };
    }

    /// Fläche mit schrägem Verlauf von links oben nach rechts unten.
    pub fn fill_slant(&mut self, r: R, radius: f32, from: C, to: C) {
        let r = self.snap(r);
        if r.is_empty() {
            return;
        }
        let Some(b) = self.gradient(r, from, to, false) else { return };
        unsafe {
            b.SetStartPoint(D2D_POINT_2F { x: r.x, y: r.y });
            b.SetEndPoint(D2D_POINT_2F { x: r.right(), y: r.bottom() });
            self.dc.FillRoundedRectangle(&Self::rounded(r, radius), &b);
        }
    }

    /// Weicher Lichtschein um (cx, cy), nur innerhalb von r zu sehen.
    pub fn glow(&mut self, r: R, radius: f32, cx: f32, cy: f32, reach: f32, c: C) {
        let r = self.snap(r);
        if r.is_empty() || c.3 <= 0.0 {
            return;
        }
        let key = [c.0, c.1, c.2, c.3].map(f32::to_bits);
        if !self.glows.contains_key(&key) {
            // Läuft außen ohne sichtbare Kante aus.
            let stops = [(0.0, 1.0), (0.25, 0.82), (0.5, 0.45), (0.75, 0.13), (1.0, 0.0)]
                .map(|(position, f)| D2D1_GRADIENT_STOP { position, color: c.fade(f).d2d() });
            let make = || -> Result<ID2D1RadialGradientBrush> {
                unsafe {
                    let rt = self.dc.cast::<ID2D1RenderTarget>()?;
                    let s = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                    rt.CreateRadialGradientBrush(&Default::default(), None, &s)
                }
            };
            let Ok(b) = make() else { return };
            self.glows.insert(key, b);
        }
        let b = &self.glows[&key];
        unsafe {
            b.SetCenter(D2D_POINT_2F { x: cx, y: cy });
            b.SetRadiusX(reach);
            b.SetRadiusY(reach);
            self.dc.FillRoundedRectangle(&Self::rounded(r, radius), b);
        }
    }

    /// Kaum sichtbares Korn, das die Stufen weicher Verläufe verwischt.
    pub fn grain(&mut self, r: R, radius: f32) {
        const N: u32 = 128;
        let r = self.snap(r);
        if r.is_empty() {
            return;
        }
        if self.grain.is_none() {
            // Je Pixel ein Hauch Weiß oder Schwarz: auf dunklem Grund wirkt das eine, auf hellem das andere.
            let mut n = 0x2545_F491u32;
            let px: Vec<u8> = (0..N * N)
                .flat_map(|_| {
                    n ^= n << 13;
                    n ^= n >> 17;
                    n ^= n << 5;
                    let a = (n >> 8 & 3) as u8;
                    let v = if n >> 16 & 1 == 0 { a } else { 0 };
                    [v, v, v, a]
                })
                .collect();
            let p = bitmap_props(96.0 * self.scale, PREMUL, D2D1_BITMAP_OPTIONS_NONE);
            let wrap = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_WRAP,
                extendModeY: D2D1_EXTEND_MODE_WRAP,
                interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            };
            self.grain = unsafe {
                let b = self.dc.CreateBitmap(D2D_SIZE_U { width: N, height: N }, Some(px.as_ptr() as _), N * 4, &p);
                b.and_then(|b| self.dc.CreateBitmapBrush(&b, Some(&wrap), None)).ok()
            };
        }
        if let Some(b) = &self.grain {
            unsafe { self.dc.FillRoundedRectangle(&Self::rounded(r, radius), b) };
        }
    }

    fn gradient(&mut self, r: R, top: C, bottom: C, early: bool) -> Option<ID2D1LinearGradientBrush> {
        let key = ([top.0, top.1, top.2, top.3, bottom.0, bottom.1, bottom.2, bottom.3].map(f32::to_bits), early);
        if !self.gradients.contains_key(&key) {
            let mid = top.mix(bottom, if early { 0.62 } else { 0.35 });
            let stops = [(0.0, top), (0.35, mid), (1.0, bottom)]
                .map(|(position, c)| D2D1_GRADIENT_STOP { position, color: c.d2d() });
            let b = unsafe {
                let rt = self.dc.cast::<ID2D1RenderTarget>().ok()?;
                let s = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
                rt.CreateLinearGradientBrush(&Default::default(), None, &s).ok()?
            };
            self.gradients.insert(key, b);
        }
        let b = self.gradients[&key].clone();
        unsafe {
            b.SetStartPoint(D2D_POINT_2F { x: 0.0, y: r.y });
            b.SetEndPoint(D2D_POINT_2F { x: 0.0, y: r.bottom() });
        }
        Some(b)
    }

    /// Gefülltes Vieleck mit leicht runden Ecken.
    pub fn poly(&mut self, pts: &[(f32, f32)], round: f32, c: C) {
        let Some(&(x, y)) = pts.first() else { return };
        let path = || -> Result<ID2D1PathGeometry1> {
            unsafe {
                let p = self.factory.CreatePathGeometry()?;
                let s = p.Open()?;
                s.BeginFigure(D2D_POINT_2F { x, y }, D2D1_FIGURE_BEGIN_FILLED);
                for &(x, y) in &pts[1..] {
                    s.AddLine(D2D_POINT_2F { x, y });
                }
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.Close()?;
                Ok(p)
            }
        };
        if let Ok(p) = path() {
            unsafe {
                self.dc.FillGeometry(&p, self.ink(c), None);
                if round > 0.0 {
                    self.dc.DrawGeometry(&p, self.ink(c), round * 2.0, &self.round);
                }
            }
        }
    }

    /// Quadrat mit stetig gekrümmten Ecken und senkrechtem Verlauf, wie bei App-Symbolen.
    pub fn squircle(&mut self, r: R, top: C, bottom: C) {
        const N: usize = 256;
        let half = r.w / 2.0;
        let at = |i: usize| {
            let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
            let f = |v: f32| v.signum() * v.abs().powf(2.0 / 5.0) * half;
            D2D_POINT_2F { x: r.cx() + f(c), y: r.cy() + f(s) }
        };
        let path = || -> Result<ID2D1PathGeometry1> {
            unsafe {
                let p = self.factory.CreatePathGeometry()?;
                let s = p.Open()?;
                s.BeginFigure(at(0), D2D1_FIGURE_BEGIN_FILLED);
                (1..N).for_each(|i| s.AddLine(at(i)));
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.Close()?;
                Ok(p)
            }
        };
        if let (Ok(p), Some(b)) = (path(), self.gradient(r, top, bottom, false)) {
            unsafe { self.dc.FillGeometry(&p, &b, None) };
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: C) {
        let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
        unsafe { self.dc.FillEllipse(&e, self.ink(c)) };
    }

    pub fn ring(&mut self, cx: f32, cy: f32, rad: f32, width: f32, c: C) {
        let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
        unsafe { self.dc.DrawEllipse(&e, self.ink(c), width, None) };
    }

    /// Kreisbogen von `from` bis `to` (0..1), Start oben, im Uhrzeigersinn, runde Enden.
    pub fn arc(&mut self, cx: f32, cy: f32, rad: f32, width: f32, from: f32, to: f32, c: C) {
        let sweep = to - from;
        if sweep <= 0.0005 {
            return;
        }
        if sweep >= 0.9995 {
            return self.ring(cx, cy, rad, width, c);
        }
        let at = |t: f32| {
            let a = t * std::f32::consts::TAU;
            D2D_POINT_2F { x: cx + rad * a.sin(), y: cy - rad * a.cos() }
        };
        let path = || -> Result<ID2D1PathGeometry1> {
            unsafe {
                let p = self.factory.CreatePathGeometry()?;
                let s = p.Open()?;
                s.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(to),
                    size: D2D_SIZE_F { width: rad, height: rad },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if sweep > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.Close()?;
                Ok(p)
            }
        };
        if let Ok(p) = path() {
            unsafe { self.dc.DrawGeometry(&p, self.ink(c), width, &self.round) };
        }
    }

    /// Halbe Scheibe rechts unten, getrennt durch die Schräge von links unten nach rechts oben.
    pub fn half_disc(&mut self, cx: f32, cy: f32, rad: f32, c: C) {
        let d = rad * std::f32::consts::FRAC_1_SQRT_2;
        let path = || -> Result<ID2D1PathGeometry1> {
            unsafe {
                let p = self.factory.CreatePathGeometry()?;
                let s = p.Open()?;
                s.BeginFigure(D2D_POINT_2F { x: cx + d, y: cy - d }, D2D1_FIGURE_BEGIN_FILLED);
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: D2D_POINT_2F { x: cx - d, y: cy + d },
                    size: D2D_SIZE_F { width: rad, height: rad },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.Close()?;
                Ok(p)
            }
        };
        if let Ok(p) = path() {
            unsafe { self.dc.FillGeometry(&p, self.ink(c), None) };
        }
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: C) {
        let (a, b) = (D2D_POINT_2F { x: x1, y: y1 }, D2D_POINT_2F { x: x2, y: y2 });
        unsafe { self.dc.DrawLine(a, b, self.ink(c), width, &self.round) };
    }

    // ---- Text ----

    fn format(&mut self, fam: Fam, size: f32, weight: u16) -> Option<Rc<Fmt>> {
        let key = (fam, size.to_bits(), weight);
        if let Some(f) = self.formats.get(&key) {
            return Some(f.clone());
        }
        let name = match fam {
            Fam::Icon => self.icon_family,
            Fam::Text if size > 17.0 => self.display_family,
            Fam::Text => self.text_family,
        };
        let make = || -> Result<Fmt> {
            unsafe {
                let f = self.dw.CreateTextFormat(
                    name,
                    None,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size.max(1.0),
                    match self.lang {
                        Lang::De => w!("de-de"),
                        Lang::En => w!("en-us"),
                        Lang::Fr => w!("fr-fr"),
                        Lang::Es => w!("es-es"),
                        Lang::Ru => w!("ru-ru"),
                        Lang::Zh => w!("zh-cn"),
                    },
                )?;
                let dots = self.dw.CreateEllipsisTrimmingSign(&f)?;
                Ok(Fmt { f, dots })
            }
        };
        let f = Rc::new(make().ok()?);
        self.formats.insert(key, f.clone());
        Some(f)
    }

    /// Fertiger Umbruch aus dem Zwischenspeicher. `wrap` None: eine Zeile mit Auslassungspunkten.
    fn layout(&mut self, s: &str, fam: Fam, size: f32, weight: u16, width: f32, wrap: Option<Al>) -> Option<Lay> {
        if self.lang != lang::now() {
            self.lang = lang::now();
            self.layouts.clear();
            self.formats.clear();
        }
        let mut h = DefaultHasher::new();
        (s, fam, size.to_bits(), weight, width.to_bits(), wrap.map(|a| a as u8)).hash(&mut h);
        let key = h.finish();
        let frame = self.frame;
        if let Some(l) = self.layouts.get_mut(&key) {
            l.used = frame;
            return Some(l.clone());
        }
        let fmt = self.format(fam, size, weight)?;
        let one_line = wrap.is_none();
        let u: Vec<u16> = s
            .encode_utf16()
            .map(|c| if one_line && matches!(c, 9 | 10 | 13 | 0x85 | 0x2028 | 0x2029) { 32 } else { c })
            .collect();
        let make = || -> Result<Lay> {
            unsafe {
                let l = self.dw.CreateTextLayout(&u, &fmt.f, width.max(0.0), 1e6)?;
                if let Some(al) = wrap {
                    l.SetTextAlignment(match al {
                        Al::L => DWRITE_TEXT_ALIGNMENT_LEADING,
                        Al::C => DWRITE_TEXT_ALIGNMENT_CENTER,
                        Al::R => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    })?;
                } else {
                    l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                    l.SetTrimming(&t, &fmt.dots)?;
                }
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m)?;
                let mut lines = [DWRITE_LINE_METRICS::default(); 1];
                let mut n = 0;
                // Bei mehreren Zeilen meldet der Aufruf "Puffer zu klein", die Grundlinie holen wir dann nicht.
                let _ = l.GetLineMetrics(Some(&mut lines), &mut n);
                Ok(Lay { l, base: lines[0].baseline, w: m.widthIncludingTrailingWhitespace, h: m.height, used: frame })
            }
        };
        let l = make().ok()?;
        // Notbremse, falls in kurzer Zeit sehr viele verschiedene Texte kommen.
        if self.layouts.len() > 1500 {
            self.layouts.retain(|_, l| l.used + 1 >= frame);
        }
        self.layouts.insert(key, l.clone());
        Some(l)
    }

    fn put(&mut self, l: &Lay, x: f32, y: f32, c: C) {
        let at = D2D_POINT_2F { x, y };
        unsafe { self.dc.DrawTextLayout(at, &l.l, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
    }

    /// Eine Zeile, optisch mittig (nach Höhe der Großbuchstaben), zu lange Texte enden mit Auslassungspunkten.
    pub fn text(&mut self, s: &str, r: R, size: f32, weight: u16, c: C, al: Al) {
        if s.is_empty() || r.w <= 0.0 || c.3 <= 0.0 {
            return;
        }
        #[cfg(test)]
        if self.measure(s, size, weight) > r.w + 0.5 {
            CUT.lock().unwrap().insert(s.to_string());
        }
        let Some(l) = self.layout(s, Fam::Text, size, weight, r.w, None) else { return };
        let x = match al {
            Al::L => r.x,
            Al::C => r.x + ((r.w - l.w) / 2.0).max(0.0),
            Al::R => r.x + (r.w - l.w).max(0.0),
        };
        let y = self.px(r.cy() + size * 0.35) - l.base;
        self.put(&l, x, y, c);
    }

    /// Umbrochener Text ab der Oberkante von r, liefert die Höhe.
    pub fn para(&mut self, s: &str, r: R, size: f32, weight: u16, c: C, al: Al) -> f32 {
        let Some(l) = self.layout(s, Fam::Text, size, weight, r.w, Some(al)) else { return 0.0 };
        self.put(&l, r.x, self.px(r.y), c);
        l.h
    }

    /// Höhe von `para`, ohne zu zeichnen.
    pub fn para_height(&mut self, s: &str, width: f32, size: f32, weight: u16) -> f32 {
        self.layout(s, Fam::Text, size, weight, width, Some(Al::L)).map_or(0.0, |l| l.h)
    }

    /// Symbol aus Segoe Fluent Icons, mittig.
    pub fn icon(&mut self, glyph: char, r: R, size: f32, c: C) {
        let mut buf = [0u8; 4];
        let Some(l) = self.layout(glyph.encode_utf8(&mut buf), Fam::Icon, size, 400, 1e5, None) else { return };
        let (x, y) = (self.px(r.cx() - l.w / 2.0), self.px(r.cy() - l.h / 2.0));
        self.put(&l, x, y, c);
    }

    pub fn measure(&mut self, s: &str, size: f32, weight: u16) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.layout(s, Fam::Text, size, weight, 1e5, None).map_or(0.0, |l| l.w)
    }

    /// Stellen, an denen eine Einfügemarke stehen darf: (Byte-Position, x). Zusammengesetzte Emoji bleiben ganz.
    pub fn stops(&mut self, s: &str, size: f32, weight: u16) -> Vec<(usize, f32)> {
        let mut out = vec![(0, 0.0)];
        if s.is_empty() {
            return out;
        }
        let Some(l) = self.layout(s, Fam::Text, size, weight, 1e5, None) else { return out };
        let mut n = 0;
        let mut m = vec![DWRITE_CLUSTER_METRICS::default(); s.encode_utf16().count()];
        if unsafe { l.l.GetClusterMetrics(Some(&mut m), &mut n) }.is_err() {
            return out;
        }
        let mut chars = s.char_indices().map(|(i, c)| (i + c.len_utf8(), c.len_utf16()));
        let (mut x, mut have, mut want, mut byte) = (0.0, 0usize, 0usize, 0usize);
        for c in &m[..n as usize] {
            x += c.width;
            want += c.length as usize;
            while have < want {
                let Some((end, len)) = chars.next() else { break };
                have += len;
                byte = end;
            }
            if out.last().is_some_and(|l| l.0 < byte) {
                out.push((byte, x));
            }
        }
        out
    }

    // ---- Glas, Schatten, Bilder ----

    /// Bereits Gezeichnetes unter r weichzeichnen und tönen. Nicht innerhalb von push_opacity benutzen.
    pub fn frost(&mut self, r: R, radius: f32, sigma: f32, tint: C) {
        self.frost_in(r, radius, sigma, tint, 1.0);
    }

    /// Wie `frost`, mit `t` von 0 (unverändert) bis 1 (volles Glas) zum Einblenden.
    pub fn frost_in(&mut self, r: R, radius: f32, sigma: f32, tint: C, t: f32) {
        let r = self.snap(r);
        let (vw, vh) = self.size();
        // Etwas mehr mitnehmen, damit die Unschärfe an den Rändern die Umgebung kennt.
        let m = sigma * 3.0;
        let src = self.snap(R::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m).intersect(R::new(0.0, 0.0, vw, vh)));
        if r.is_empty() || src.is_empty() || t <= 0.0 {
            return;
        }
        let s = self.scale;
        let to = |v: f32| (v * s).round() as u32;
        let px = D2D_RECT_U {
            left: to(src.x),
            top: to(src.y),
            right: to(src.right()).min(self.w),
            bottom: to(src.bottom()).min(self.h),
        };
        let _ = self.frost_try(r, radius, sigma, src, px, t);
        self.fill(r, radius, tint.fade(t));
    }

    fn frost_try(&mut self, r: R, radius: f32, sigma: f32, src: R, px: D2D_RECT_U, t: f32) -> Result<()> {
        let size = D2D_SIZE_U { width: px.right - px.left, height: px.bottom - px.top };
        let dpi = 96.0 * self.scale;
        let Some(target) = self.target.clone() else { return Ok(()) };
        unsafe {
            let key = (size.width, size.height);
            if !self.copies.contains_key(&key) {
                let b = self.dc.CreateBitmap(size, None, 0, &bitmap_props(dpi, PREMUL, D2D1_BITMAP_OPTIONS_NONE))?;
                self.copies.insert(key, (b, self.frame));
            }
            let slot = self.copies.get_mut(&key).unwrap();
            slot.1 = self.frame;
            let copy = &slot.0;
            self.dc.Flush(None, None)?;
            copy.CopyFromBitmap(None, &target, Some(&px))?;
            self.blur.SetInput(0, copy, true);
            set_float(&self.blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0, sigma);
            let image = if t < 1.0 {
                self.mix.SetInput(1, copy, true);
                let k: Vec<u8> = [0.0f32, t, 1.0 - t, 0.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
                self.mix.SetValue(
                    D2D1_ARITHMETICCOMPOSITE_PROP_COEFFICIENTS.0 as u32,
                    D2D1_PROPERTY_TYPE_VECTOR4,
                    &k,
                )?;
                self.mix.GetOutput()?
            } else {
                self.sat.GetOutput()?
            };
            let brush = self.dc.CreateImageBrush(
                &image,
                &D2D1_IMAGE_BRUSH_PROPERTIES {
                    sourceRectangle: D2D_RECT_F { left: 0.0, top: 0.0, right: src.w, bottom: src.h },
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                },
                Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: move_by(src.x, src.y) }),
            )?;
            // Kopieren statt überlagern: das Scharfe darunter verschwindet, die Ecken bleiben geglättet.
            self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            self.dc.FillRoundedRectangle(&Self::rounded(r, radius), &brush);
            self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
        Ok(())
    }

    /// Weicher Schatten um r, das Innere bleibt frei. `dy` verschiebt ihn nach unten.
    pub fn shadow(&mut self, r: R, radius: f32, sigma: f32, dy: f32, c: C) {
        let r = self.snap(r);
        if r.is_empty() || c.3 <= 0.0 {
            return;
        }
        let key = [r.w, r.h, radius, sigma, dy].map(f32::to_bits);
        let m = self.px(sigma * 3.0 + dy.abs()).ceil();
        if !self.shadows.contains_key(&key) {
            let Ok(b) = self.shadow_make(r.w, r.h, radius, sigma, dy, m) else { return };
            self.shadows.insert(key, (b, 0));
        }
        let slot = self.shadows.get_mut(&key).unwrap();
        slot.1 = self.frame;
        let dst = R::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m).d2d();
        unsafe {
            self.dc.DrawBitmap(&slot.0, Some(&dst), c.3, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }

    fn shadow_make(&self, w: f32, h: f32, radius: f32, sigma: f32, dy: f32, m: f32) -> Result<ID2D1Bitmap1> {
        let size = D2D_SIZE_U {
            width: ((w + 2.0 * m) * self.scale).round() as u32,
            height: ((h + 2.0 * m) * self.scale).round() as u32,
        };
        let p = bitmap_props(96.0 * self.scale, PREMUL, D2D1_BITMAP_OPTIONS_TARGET);
        let d = &self.aux;
        unsafe {
            let shape = d.CreateBitmap(size, None, 0, &p)?;
            let out = d.CreateBitmap(size, None, 0, &p)?;
            let black = d.CreateSolidColorBrush(&C::BLACK.d2d(), None)?;
            let none = d.CreateSolidColorBrush(&C::CLEAR.d2d(), None)?;
            let body = R::new(m, m, w, h);
            d.SetTarget(&shape);
            d.BeginDraw();
            d.Clear(Some(&C::CLEAR.d2d()));
            d.FillRoundedRectangle(&Self::rounded(body.offset(0.0, dy), radius), &black);
            d.EndDraw(None, None)?;
            let blur = d.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, &shape, true);
            set_float(&blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0, sigma);
            d.SetTarget(&out);
            d.BeginDraw();
            d.Clear(Some(&C::CLEAR.d2d()));
            d.DrawImage(
                &blur.GetOutput()?,
                None,
                None,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            d.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            d.FillRoundedRectangle(&Self::rounded(body, radius), &none);
            d.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            let r = d.EndDraw(None, None);
            d.SetTarget(None);
            r.map(|_| out)
        }
    }

    /// Bild hochladen, um es mit `pic` zu zeichnen.
    pub fn upload(&mut self, f: &Frame) -> Option<Pic> {
        if f.w == 0 || f.h == 0 || f.px.len() < f.w * f.h * 4 {
            return None;
        }
        let size = D2D_SIZE_U { width: f.w as u32, height: f.h as u32 };
        let p = bitmap_props(96.0, D2D1_ALPHA_MODE_IGNORE, D2D1_BITMAP_OPTIONS_NONE);
        let bmp = unsafe { self.dc.CreateBitmap(size, Some(f.px.as_ptr() as _), f.w as u32 * 4, &p).ok()? };
        Some(Pic { bmp, w: f.w as f32, h: f.h as f32 })
    }

    /// Ausschnitt `src` (Bildpunkte) nach `dst` zeichnen. `sharp` lässt beim Vergrößern die Pixel stehen.
    pub fn pic(&mut self, p: &Pic, src: R, dst: R, radius: f32, sharp: bool) {
        let dst = self.snap(dst);
        if src.is_empty() || dst.is_empty() {
            return;
        }
        let (sx, sy) = (dst.w / src.w, dst.h / src.h);
        let mode = if sharp { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
        unsafe {
            if radius <= 0.0 {
                return self.dc.DrawBitmap(&p.bmp, Some(&dst.d2d()), 1.0, mode, Some(&src.d2d()), None);
            }
            let b = self.dc.CreateBitmapBrush(
                &p.bmp,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: mode,
                }),
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: 1.0,
                    transform: Matrix3x2 {
                        M11: sx,
                        M12: 0.0,
                        M21: 0.0,
                        M22: sy,
                        M31: dst.x - src.x * sx,
                        M32: dst.y - src.y * sy,
                    },
                }),
            );
            if let Ok(b) = b {
                self.dc.FillRoundedRectangle(&Self::rounded(dst, radius), &b);
            }
        }
    }

    /// PNG in r einpassen (höchstens doppelte Größe), liefert das tatsächliche Rechteck.
    pub fn image(&mut self, path: &Path, r: R, radius: f32) -> Option<R> {
        if !self.images.contains_key(path) {
            let p = Frame::load_png(path).ok().and_then(|f| self.upload(&f));
            self.images.insert(path.to_path_buf(), (p, 0));
        }
        let slot = self.images.get_mut(path)?;
        slot.1 = self.frame;
        let p = slot.0.clone()?;
        let k = (r.w / p.w).min(r.h / p.h).min(2.0);
        let dst = self.snap(r.center(p.w * k, p.h * k));
        self.pic(&p, R::new(0.0, 0.0, p.w, p.h), dst, radius, false);
        Some(dst)
    }

    /// Nach dem Ändern oder Löschen der Datei aufrufen.
    pub fn forget_image(&mut self, path: &Path) {
        self.images.remove(path);
    }

    // ---- Ausschnitt und Deckkraft ----

    pub fn push_clip(&mut self, r: R) {
        let r = self.snap(r);
        unsafe { self.dc.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
        let r = self.clip().map_or(r, |c| c.intersect(r));
        self.clips.push(r);
    }
    pub fn pop_clip(&mut self) {
        if self.clips.pop().is_some() {
            unsafe { self.dc.PopAxisAlignedClip() };
        }
    }
    /// Aktueller Ausschnitt.
    pub fn clip(&self) -> Option<R> {
        self.clips.last().copied()
    }

    pub fn push_opacity(&mut self, r: R, a: f32) {
        let on = a < 0.999;
        self.opacity.push(on);
        if on {
            let p = D2D1_LAYER_PARAMETERS1 {
                contentBounds: r.d2d(),
                geometricMask: ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: move_by(0.0, 0.0),
                opacity: a.clamp(0.0, 1.0),
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            unsafe { self.dc.PushLayer(&p, None) };
        }
    }
    pub fn pop_opacity(&mut self) {
        if self.opacity.pop() == Some(true) {
            unsafe { self.dc.PopLayer() };
        }
    }

    // ---- Aufnahmen (nur offscreen) ----

    fn read(&self, b: &ID2D1Bitmap1) -> Result<Vec<u8>> {
        let size = D2D_SIZE_U { width: self.w, height: self.h };
        let p = bitmap_props(96.0, PREMUL, D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW);
        unsafe {
            let c = self.dc.CreateBitmap(size, None, 0, &p)?;
            c.CopyFromBitmap(None, b, None)?;
            let m = c.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = self.w as usize * 4;
            let mut out = Vec::with_capacity(row * self.h as usize);
            for y in 0..self.h as usize {
                out.extend_from_slice(std::slice::from_raw_parts(m.bits.add(y * m.pitch as usize), row));
            }
            c.Unmap()?;
            Ok(out)
        }
    }

    /// Letztes Bild als vormultipliziertes BGRA. Nur offscreen und außerhalb von begin/end.
    pub fn pixels(&mut self) -> Result<Vec<u8>> {
        match &self.target {
            Some(t) => self.read(t),
            None => Err(D2DERR_RECREATE_TARGET.into()),
        }
    }

    /// Letztes Bild als PNG, darunter ein Beispielhintergrund, der unter der Glasform verschwimmt.
    /// Mit `margin` liegt es samt Schatten in der Mitte eines ruhigeren Hintergrunds.
    #[cfg(test)]
    pub fn shot(&mut self, path: &Path, margin: f32) -> Result<()> {
        let Some(content) = self.target.clone() else { return Err(D2DERR_RECREATE_TARGET.into()) };
        let dpi = 96.0 * self.scale;
        let m = (margin * self.scale) as u32;
        let size = D2D_SIZE_U { width: self.w + 2 * m, height: self.h + 2 * m };
        let p = bitmap_props(dpi, PREMUL, D2D1_BITMAP_OPTIONS_TARGET);
        let ((cw, ch), m) = (self.size(), m as f32 / self.scale);
        let (vw, vh) = (cw + 2.0 * m, ch + 2.0 * m);
        let all = R::new(0.0, 0.0, vw, vh);
        let shape = self.shape.map(|(r, radius)| (R::new(r.x + m, r.y + m, r.w, r.h), radius));
        unsafe {
            let wall = self.dc.CreateBitmap(size, None, 0, &p)?;
            let out = self.dc.CreateBitmap(size, None, 0, &p)?;
            self.dc.SetTarget(&wall);
            self.dc.BeginDraw();
            self.wallpaper(vw, vh, margin > 0.0);
            self.dc.EndDraw(None, None)?;
            self.dc.SetTarget(&out);
            self.dc.BeginDraw();
            self.dc.DrawBitmap(&wall, Some(&all.d2d()), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            if let (Some((r, radius)), true) = (shape, margin > 0.0) {
                // Viele hauchdünne Schichten ergeben einen Schatten, der nach außen weich ausläuft.
                for i in 0..40 {
                    let d = (1.0 - (i as f32 / 40.0).sqrt()) * margin * 0.8;
                    self.fill(R::new(r.x - d, r.y - d + margin * 0.2, r.w + 2.0 * d, r.h + 2.0 * d), radius + d, C::BLACK.a(0.014));
                }
            }
            if let Some((r, radius)) = shape {
                self.blur.SetInput(0, &wall, true);
                set_float(&self.blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0, 30.0);
                let b = self.dc.CreateImageBrush(
                    &self.blur.GetOutput()?,
                    &D2D1_IMAGE_BRUSH_PROPERTIES {
                        sourceRectangle: all.d2d(),
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                    },
                    None,
                )?;
                self.dc.FillRoundedRectangle(&Self::rounded(r, radius), &b);
            }
            let at = R::new(m, m, cw, ch);
            self.dc.DrawBitmap(&content, Some(&at.d2d()), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            let done = self.dc.EndDraw(None, None);
            self.dc.SetTarget(&content);
            done?;
            let (w, h) = (self.w, self.h);
            (self.w, self.h) = (size.width, size.height);
            let px = self.read(&out);
            (self.w, self.h) = (w, h);
            Frame { x: 0, y: 0, w: size.width as usize, h: size.height as usize, px: px? }
                .save_png(path)
                .map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))
        }
    }

    /// Bunter Beispiel-Schreibtisch mit ein paar scharfen Formen, damit man das Glas beurteilen kann.
    /// `calm` lässt die scharfen Formen weg und legt weiche Farbflächen aus.
    #[cfg(test)]
    fn wallpaper(&mut self, w: f32, h: f32, calm: bool) {
        unsafe { self.dc.Clear(Some(&C::hex(if calm { 0x2B3F8F } else { 0x23407A }).d2d())) };
        let u = w.max(h);
        if calm {
            for (x, y, r, c) in
                [(0.0, 0.0, 0.75, 0x4A7DFF), (1.0, 0.05, 0.7, 0xF08A5D), (0.85, 1.0, 0.7, 0xC2409A), (0.1, 1.0, 0.65, 0x22A79A), (0.5, 0.45, 0.45, 0x6A4BE0)]
            {
                for i in 0..90 {
                    self.circle(w * x, h * y, u * r * (1.0 - i as f32 / 90.0), C::hex(c).a(0.022));
                }
            }
            return;
        }
        for (x, y, r, c) in [
            (0.05, 0.1, 0.42, 0x3D7BFF),
            (0.95, 0.0, 0.38, 0xF2A65A),
            (0.72, 0.62, 0.34, 0xE0517A),
            (0.2, 0.95, 0.36, 0x37B8A6),
            (0.5, 0.35, 0.16, 0x7E5BEF),
        ] {
            self.circle(w * x, h * y, u * r, C::hex(c).a(0.85));
        }
        self.fill(R::new(w * 0.36, h * 0.5, w * 0.3, h * 0.36), 10.0, C::hex(0xF4F4F6));
        self.fill(R::new(w * 0.36, h * 0.5, w * 0.3, h * 0.05), 0.0, C::hex(0x2B2B30));
        for i in 0..6 {
            let y = h * (0.58 + i as f32 * 0.04);
            self.fill(R::new(w * 0.38, y, w * (0.12 + 0.03 * (i % 3) as f32), 6.0), 3.0, C::hex(0x55555C));
        }
    }
}

/// Windows-Einstellung "Transparenzeffekte".
fn transparency_on() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut n),
        );
    }
    v != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn at(g: &mut Gfx, x: usize, y: usize) -> [u8; 4] {
        let w = g.w as usize;
        g.pixels().unwrap()[(y * w + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn cuts_and_centers() {
        let mut r = R::new(10.0, 20.0, 100.0, 80.0);
        assert_eq!(r.cut_top(30.0), R::new(10.0, 20.0, 100.0, 30.0));
        assert_eq!(r.cut_right(40.0), R::new(70.0, 50.0, 40.0, 50.0));
        assert_eq!(r.cut_bottom(10.0), R::new(10.0, 90.0, 60.0, 10.0));
        assert_eq!(r.cut_left(500.0), R::new(10.0, 50.0, 60.0, 40.0));
        assert_eq!(r.w, 0.0);
        assert_eq!(R::new(0.0, 0.0, 10.0, 10.0).center(4.0, 2.0), R::new(3.0, 4.0, 4.0, 2.0));
        assert_eq!(R::new(0.0, 0.0, 9.0, 9.0).intersect(R::new(20.0, 0.0, 5.0, 5.0)).w, 0.0);
    }

    #[test]
    fn frost_replaces_what_was_there() {
        let mut g = Gfx::offscreen(200, 200, 1.0).unwrap();
        g.begin();
        // Links rot, rechts leer. Unter dem Glas muss die harte Kante verschwinden.
        g.fill(R::new(0.0, 0.0, 100.0, 200.0), 0.0, C(1.0, 0.0, 0.0, 1.0));
        g.frost(R::new(20.0, 20.0, 160.0, 160.0), 20.0, 12.0, C::CLEAR);
        g.end().unwrap();
        let (l, m, r) = (at(&mut g, 60, 100)[3], at(&mut g, 100, 100)[3], at(&mut g, 150, 100)[3]);
        assert!(l > 240 && (100..160).contains(&m) && r < 10, "{l} {m} {r}");
        // Außerhalb und in der abgerundeten Ecke bleibt alles, wie es war.
        assert_eq!((at(&mut g, 10, 100)[3], at(&mut g, 21, 21)[3], at(&mut g, 101, 10)[3]), (255, 255, 0));
    }

    #[test]
    fn frost_fades_in() {
        let mut g = Gfx::offscreen(100, 100, 1.0).unwrap();
        for (t, want) in [(0.0, 0..=0), (0.5, 40..=90), (1.0, 100..=160)] {
            g.begin();
            g.fill(R::new(0.0, 0.0, 50.0, 100.0), 0.0, C::WHITE);
            g.frost_in(R::new(0.0, 0.0, 100.0, 100.0), 0.0, 10.0, C::CLEAR, t);
            g.end().unwrap();
            let a = at(&mut g, 50, 50)[3];
            assert!(want.contains(&a), "t={t}: {a}");
        }
    }

    #[test]
    fn stops_cover_whole_text() {
        let mut g = Gfx::offscreen(10, 10, 1.0).unwrap();
        for s in ["", "abc", "Grüße", "a👩‍👩‍👧‍👦b", "e\u{301}x", "\u{200D}", "🇩🇪", "שלום abc", "a\nb"] {
            let v = g.stops(s, 13.0, 400);
            assert_eq!((v[0].0, v.last().unwrap().0), (0, s.len()), "{s:?}");
            assert!(v.windows(2).all(|p| p[0].0 < p[1].0 && p[0].1 <= p[1].1), "{s:?}");
            assert!(v.iter().all(|p| s.is_char_boundary(p.0)), "{s:?}");
        }
        assert_eq!(g.stops("a👩‍👩‍👧‍👦b", 13.0, 400).len(), 4);
    }

    #[test]
    fn missing_target_is_an_error_not_a_crash() {
        let mut g = Gfx::offscreen(50, 50, 1.0).unwrap();
        unsafe { g.dc.SetTarget(None) };
        g.target = None;
        g.begin();
        g.fill(R::new(0.0, 0.0, 9.0, 9.0), 4.0, C::WHITE);
        g.frost(R::new(0.0, 0.0, 9.0, 9.0), 4.0, 5.0, C::WHITE);
        g.text("x", R::new(0.0, 0.0, 9.0, 9.0), 12.0, 400, C::WHITE, Al::L);
        assert!(g.end().is_err() && g.pixels().is_err());
    }

    /// Fenster, das nie gezeigt wird.
    fn hidden(ex: WINDOW_EX_STYLE) -> HWND {
        unsafe {
            CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | ex, w!("STATIC"), None, WS_POPUP, 0, 0, 300, 200, None, None, None, None)
                .unwrap()
        }
    }

    fn sample(g: &mut Gfx) -> Result<()> {
        let (w, h) = g.size();
        let r = R::new(0.0, 0.0, w, h);
        g.begin();
        g.glass(r, 20.0);
        g.fill(r, 20.0, C::BLACK.a(0.4));
        g.frost(r.inset(20.0), 10.0, 8.0, C::WHITE.a(0.1));
        g.text("LazyLoop", r, 13.0, 600, C::WHITE, Al::C);
        g.end()
    }

    #[test]
    fn hidden_windows_survive_resize_and_rebuild() {
        let overlay = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let kinds: [(WINDOW_EX_STYLE, fn(HWND, u32, u32, f32) -> Result<Gfx>); 3] =
            [(WINDOW_EX_STYLE(0), Gfx::new), (overlay, Gfx::plain), (WINDOW_EX_STYLE(0), Gfx::flat)];
        for (i, (ex, make)) in kinds.into_iter().enumerate() {
            let hwnd = hidden(ex);
            let mut g = make(hwnd, 300, 200, 1.0).unwrap();
            sample(&mut g).unwrap();
            for (w, h, s) in [(310, 200, 1.0), (1, 1, 1.0), (500, 400, 1.5), (0, 0, 2.0), (300, 200, 1.0)] {
                g.resize(w, h, s).unwrap();
                sample(&mut g).unwrap();
            }
            if i > 0 {
                assert!(!g.transparent());
            }
            // Gerät verloren: Die App ersetzt den alten Gfx, solange er noch lebt, oder legt ihn danach neu an.
            // Eine direkt angehängte Swapchain lässt nur den zweiten Weg zu.
            if i < 2 {
                g = make(hwnd, 300, 200, 1.0).unwrap();
                sample(&mut g).unwrap();
            }
            drop(g);
            if i < 2 {
                sample(&mut make(hwnd, 300, 200, 1.0).unwrap()).unwrap();
            }
            unsafe { DestroyWindow(hwnd).unwrap() };
        }
    }

    #[test]
    fn trim_keeps_drawing_intact() {
        let mut g = Gfx::offscreen(120, 60, 1.0).unwrap();
        let draw = |g: &mut Gfx| {
            g.begin();
            let r = R::new(10.0, 10.0, 100.0, 40.0);
            g.shadow(r, 10.0, 6.0, 2.0, C::BLACK);
            g.frost(r, 10.0, 8.0, C::hex(0x336699).a(0.5));
            g.edge(r, 10.0, C::WHITE, C::BLACK);
            g.text("LazyLoop", r, 13.0, 600, C::WHITE, Al::C);
            g.end().unwrap();
            g.pixels().unwrap()
        };
        let a = draw(&mut g);
        g.trim();
        assert!(a == draw(&mut g));
    }
}