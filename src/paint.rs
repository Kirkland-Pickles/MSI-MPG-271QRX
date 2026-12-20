use crate::{composition::Composition, state::State, usb::wide, view::Ui};
use anyhow::Result;
use std::cell::Cell;
use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
    },
    core::PCWSTR,
};
use windows_numerics::Vector2;
use windows_sys::Win32::UI::Accessibility::HIGHCONTRASTW;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct R(pub f32, pub f32, pub f32, pub f32);
impl R {
    pub fn right(self) -> f32 {
        self.0 + self.2
    }
    pub fn bottom(self) -> f32 {
        self.1 + self.3
    }
    pub fn inside(self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.right() && y >= self.1 && y < self.bottom()
    }
    pub fn inset(self, x: f32, y: f32) -> R {
        R(
            self.0 + x,
            self.1 + y,
            (self.2 - 2. * x).max(0.),
            (self.3 - 2. * y).max(0.),
        )
    }
    pub fn rect(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
}
pub type Color = u32;
pub fn blend(a: Color, b: Color, v: f32) -> Color {
    let c = |i: u32| {
        ((((a >> i) & 255) as f32 * (1. - v) + ((b >> i) & 255) as f32 * v).round() as u32) << i
    };
    c(0) | c(8) | c(16)
}
fn rgba(n: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((n >> 16) & 255) as f32 / 255.,
        g: ((n >> 8) & 255) as f32 / 255.,
        b: (n & 255) as f32 / 255.,
        a: if n <= 0xFFFFFF {
            1.
        } else {
            (n >> 24) as f32 / 255.
        },
    }
}
fn rgb(v: u32) -> u32 {
    (v & 255) << 16 | (v & 65280) | ((v >> 16) & 255)
}
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    pub card: Color,
    pub edge: Color,
    pub line: Color,
    pub fill: Color,
    pub fg: Color,
    pub muted: Color,
    pub accent: Color,
    pub on: Color,
    pub hover: Color,
    pub popup: Color,
    pub rail: Color,
    pub input: Color,
    pub err: Color,
}
impl Theme {
    pub fn contrast(self) -> bool {
        self.bg == self.card
    }
    pub fn layer(self, dark: Color, light: Color, high_contrast: Color) -> Color {
        if self.contrast() {
            high_contrast
        } else if self.dark {
            dark
        } else {
            light
        }
    }
    pub fn system() -> Self {
        unsafe {
            let mut hc = HIGHCONTRASTW::default();
            hc.cbSize = size_of_val(&hc) as _;
            if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast(), 0) != 0
                && hc.dwFlags & 1 != 0
            {
                let bg = rgb(GetSysColor(COLOR_WINDOW));
                let fg = rgb(GetSysColor(COLOR_WINDOWTEXT));
                let accent = rgb(GetSysColor(COLOR_HIGHLIGHT));
                return Self {
                    dark: bg < 0x808080,
                    bg,
                    card: bg,
                    edge: fg,
                    line: fg,
                    fill: bg,
                    fg,
                    muted: fg,
                    accent,
                    on: rgb(GetSysColor(COLOR_HIGHLIGHTTEXT)),
                    hover: rgb(GetSysColor(COLOR_BTNFACE)),
                    popup: bg,
                    rail: fg,
                    input: bg,
                    err: fg,
                };
            }
            let dark = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
                .unwrap_or(0)
                == 0;
            let mut t = if dark {
                Self {
                    dark,
                    bg: 0x1b1d29,
                    card: 0x282b36,
                    edge: 0x333645,
                    line: 0x434654,
                    fill: 0x353744,
                    fg: 0xf5f6fa,
                    muted: 0xc3c6d1,
                    accent: 0x4cc2ff,
                    on: 0x07222d,
                    hover: 0x0fffffff,
                    popup: 0x2c2f40,
                    rail: 0x7f8496,
                    input: 0x202331,
                    err: 0xffb5a8,
                }
            } else {
                Self {
                    dark,
                    bg: 0xf3f5f9,
                    card: 0xfcfdff,
                    edge: 0xe4e6ed,
                    line: 0xdadde5,
                    fill: 0xffffff,
                    fg: 0x171a22,
                    muted: 0x535868,
                    accent: 0x0067c0,
                    on: 0xffffff,
                    hover: 0x0a172038,
                    popup: 0xfcfdff,
                    rail: 0x818797,
                    input: 0xffffff,
                    err: 0xa21a16,
                }
            };
            if let Ok(p) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent")
                .and_then(|k| k.get_raw_value("AccentPalette"))
            {
                let i = if dark { 4 } else { 16 };
                if p.bytes.len() > i + 2 {
                    t.accent = u32::from_be_bytes([0, p.bytes[i], p.bytes[i + 1], p.bytes[i + 2]])
                }
            }
            t
        }
    }
}
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct TextStyle {
    width: u32,
    height: u32,
    size: i32,
    style: u8,
    align: u8,
}
#[derive(Default)]
struct TextCache {
    layouts: HashMap<TextStyle, HashMap<String, IDWriteTextLayout>>,
    len: usize,
}
pub struct Canvas {
    pub bounds: Cell<R>,
    layers: Option<Composition>,
    gradient: Option<(bool, ID2D1RadialGradientBrush)>,
    layouts: RefCell<TextCache>,
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    formats: RefCell<HashMap<(i32, u8, u8), IDWriteTextFormat>>,
    photo: std::cell::OnceCell<Option<ID2D1Bitmap>>,
    github: ID2D1PathGeometry,
    logo: RefCell<Option<(bool, i32, ID2D1Bitmap)>>,
    size: (u32, u32),
    pub theme: Theme,
}
impl Canvas {
    pub fn main(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<Self> {
        let theme = Theme::system();
        if !theme.contrast() {
            let factory: ID2D1Factory =
                unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
            if let Ok((layers, target)) = Composition::create(HWND(hwnd), &factory) {
                let mut c = Self::build(factory, target)?;
                c.layers = Some(layers);
                return Ok(c);
            }
        }
        Self::new(hwnd, false)
    }
    #[cfg(test)]
    pub fn composed(&self) -> bool {
        self.layers.is_some()
    }
    pub fn hide(&mut self) {
        self.photo.take();
        *self.layouts.get_mut() = TextCache::default();
        if let Some(layers) = &mut self.layers {
            layers.hide();
        }
    }
    pub fn scroll(&self, u: &Ui) -> bool {
        self.layers
            .as_ref()
            .is_some_and(|l| l.scroll(u).unwrap_or(false))
    }
    pub fn render(
        &mut self,
        s: &State,
        u: &mut Ui,
        quick: bool,
        w: u32,
        h: u32,
        dpi: f32,
    ) -> Result<()> {
        u.composited = false;
        if let Some(mut layers) = self.layers.take() {
            let outcome = layers.render(s, u, self, dpi);
            self.layers = Some(layers);
            u.composited = outcome?;
            return Ok(());
        }
        self.start(w, h, dpi)?;
        crate::view::draw(s, u, self, quick);
        self.end()
    }
    pub fn new(hwnd: windows_sys::Win32::Foundation::HWND, software: bool) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: if software {
                        D2D1_RENDER_TARGET_TYPE_SOFTWARE
                    } else {
                        D2D1_RENDER_TARGET_TYPE_DEFAULT
                    },
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: HWND(hwnd),
                    pixelSize: D2D_SIZE_U {
                        width: 1,
                        height: 1,
                    },
                    ..Default::default()
                },
            )?;
            Self::build(factory, target.into())
        }
    }
    fn build(factory: ID2D1Factory, target: ID2D1RenderTarget) -> Result<Self> {
        unsafe {
            let brush = target.CreateSolidColorBrush(&rgba(0xffffff), None)?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let github = factory.CreatePathGeometry()?;
            let sink = github.Open()?;
            let path = include_str!("../github.path")
                .replace('M', " M ")
                .replace('C', " C ")
                .replace('L', " L ");
            let mut it = path.split_whitespace();
            while let Some(cmd) = it.next() {
                let mut v = || {
                    let mut n = || it.next().unwrap().parse::<f32>().unwrap() * 16. / 98.;
                    Vector2 {
                        X: 231. + n(),
                        Y: 16. + n(),
                    }
                };
                match cmd {
                    "M" => sink.BeginFigure(v(), D2D1_FIGURE_BEGIN_FILLED),
                    "L" => sink.AddLine(v()),
                    "C" => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: v(),
                        point2: v(),
                        point3: v(),
                    }),
                    _ => anyhow::bail!("Bad icon"),
                }
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(Self {
                github,
                bounds: Cell::default(),
                layers: None,
                photo: Default::default(),
                logo: Default::default(),
                gradient: None,
                layouts: Default::default(),
                target,
                brush,
                write,
                formats: Default::default(),
                size: (1, 1),
                theme: Theme::system(),
            })
        }
    }
    pub fn start(&mut self, w: u32, h: u32, scale: f32) -> Result<()> {
        unsafe {
            self.bounds
                .set(R(0., 0., w as f32 / scale, h as f32 / scale));
            if self.size != (w, h) {
                use windows::core::Interface;
                self.target
                    .cast::<ID2D1HwndRenderTarget>()?
                    .Resize(&D2D_SIZE_U {
                        width: w,
                        height: h,
                    })?;
                self.size = (w, h)
            }
            self.target.SetDpi(scale * 96., scale * 96.);
            self.target.BeginDraw();
            self.target.Clear(Some(&rgba(self.theme.bg)));
            if !self.theme.contrast() && w as f32 / scale >= 500. {
                if self
                    .gradient
                    .as_ref()
                    .is_none_or(|g| g.0 != self.theme.dark)
                {
                    self.gradient = self.backdrop().ok().map(|g| (self.theme.dark, g));
                }
                if let Some((_, g)) = &self.gradient {
                    let (x, y) = (w as f32 / scale, h as f32 / scale);
                    g.SetCenter(Vector2 {
                        X: x * 0.53,
                        Y: y * 0.52,
                    });
                    g.SetGradientOriginOffset(Vector2 {
                        X: -x * 0.02,
                        Y: y * 0.10,
                    });
                    g.SetRadiusX(x * 0.74);
                    g.SetRadiusY(y * 1.05);
                    self.target.FillRectangle(&R(0., 0., x, y).rect(), g);
                }
            }
        }
        Ok(())
    }
    fn backdrop(&self) -> Result<ID2D1RadialGradientBrush> {
        let colors = if self.theme.dark {
            [0x1a1d32, 0x1b1e29, 0x1e1f22]
        } else {
            [0xeff2fa, 0xf3f5f9, 0xf5f6f8]
        };
        let stops = [0, 1, 2].map(|i| D2D1_GRADIENT_STOP {
            position: [0., 0.68, 1.][i],
            color: rgba(colors[i]),
        });
        unsafe {
            let palette = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            Ok(self.target.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    radiusX: 1.,
                    radiusY: 1.,
                    ..Default::default()
                },
                None,
                &palette,
            )?)
        }
    }
    pub fn end(&self) -> Result<()> {
        unsafe {
            self.target.EndDraw(None, None)?;
        }
        Ok(())
    }
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&rgba(c)) }
        &self.brush
    }
    pub fn github(&self) {
        unsafe {
            self.target
                .FillGeometry(&self.github, self.brush(self.theme.fg), None)
        }
    }
    pub fn clip(&self, r: R) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&r.rect(), D2D1_ANTIALIAS_MODE_ALIASED)
        }
    }
    pub fn pop(&self) {
        unsafe { self.target.PopAxisAlignedClip() }
    }
    pub fn block(&self, r: R, radius: f32, c: Color) {
        if r.2 <= 0.
            || r.3 <= 0.
            || r.bottom() < self.bounds.get().1
            || r.1 > self.bounds.get().bottom()
        {
            return;
        }
        unsafe {
            self.target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r.rect(),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.brush(c),
            )
        }
    }
    pub fn outline(&self, r: R, radius: f32, color: Color) {
        if r.bottom() < self.bounds.get().1 || r.1 > self.bounds.get().bottom() {
            return;
        }
        let corner = (radius - 0.5).max(0.);
        unsafe {
            self.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r.inset(0.5, 0.5).rect(),
                    radiusX: corner,
                    radiusY: corner,
                },
                self.brush(color),
                1.,
                None,
            )
        }
    }
    pub fn panel(&self, r: R) {
        let t = self.theme;
        self.frame(
            r,
            7.,
            t.layer(0x0fffffff, 0xb5ffffff, t.card),
            t.layer(0x14ffffff, 0x16000000, t.edge),
        );
    }
    pub fn frame(&self, r: R, radius: f32, c: Color, b: Color) {
        if c > 0xffffff || b > 0xffffff {
            self.block(r.inset(1., 1.), (radius - 1.).max(0.), c);
            self.outline(r, radius, b);
            return;
        }
        self.block(r, radius, b);
        self.block(r.inset(1., 1.), (radius - 1.).max(0.), c)
    }
    fn format(&self, size: i32, style: u8, align: u8) -> Option<IDWriteTextFormat> {
        let key = (size, style, align);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        unsafe {
            let font = wide(match style {
                2 => "Segoe MDL2 Assets",
                3 => "Consolas",
                _ if size >= 24 => "Segoe UI Variable Display",
                _ => "Segoe UI",
            });
            let f = self
                .write
                .CreateTextFormat(
                    PCWSTR(font.as_ptr()),
                    None,
                    if style == 1 {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size as f32,
                    windows::core::w!("en-US"),
                )
                .ok()?;
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetTextAlignment(match align {
                1 => DWRITE_TEXT_ALIGNMENT_CENTER,
                2 => DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            });
            if align != 3 {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(sign) = self.write.CreateEllipsisTrimmingSign(&f) {
                    let _ = f.SetTrimming(
                        &DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            ..Default::default()
                        },
                        &sign,
                    );
                }
            }
            self.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }
    fn layout(
        &self,
        text: &str,
        w: f32,
        h: f32,
        size: i32,
        style: u8,
        align: u8,
    ) -> Option<IDWriteTextLayout> {
        let key = TextStyle {
            width: w.to_bits(),
            height: h.to_bits(),
            size,
            style,
            align,
        };
        let mut cache = self.layouts.borrow_mut();
        if let Some(layout) = cache
            .layouts
            .get(&key)
            .and_then(|entries| entries.get(text))
        {
            return Some(layout.clone());
        }
        let layout = unsafe {
            self.write
                .CreateTextLayout(
                    &text.encode_utf16().collect::<Vec<_>>(),
                    &self.format(size, style, align)?,
                    w,
                    h,
                )
                .ok()?
        };
        if style != 3 && text.len() <= 512 {
            if cache.len >= 1024 {
                cache.layouts.clear();
                cache.len = 0;
            }
            cache
                .layouts
                .entry(key)
                .or_default()
                .insert(text.into(), layout.clone());
            cache.len += 1;
        }
        Some(layout)
    }
    pub fn text(&self, r: R, s: &str, size: i32, style: u8, align: u8, color: Color) {
        if s.is_empty()
            || r.2 <= 0.
            || r.3 <= 0.
            || r.bottom() < self.bounds.get().1
            || r.1 > self.bounds.get().bottom()
        {
            return;
        }
        if let Some(layout) = self.layout(s, r.2, r.3, size, style, align) {
            unsafe {
                self.target.DrawTextLayout(
                    Vector2 { X: r.0, Y: r.1 },
                    &layout,
                    self.brush(color),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }
    fn metrics(&self, s: &str, w: f32, size: i32, style: u8, align: u8) -> DWRITE_TEXT_METRICS {
        let mut m = DWRITE_TEXT_METRICS::default();
        if !s.is_empty()
            && let Some(layout) = self.layout(s, w, 2048., size, style, align)
        {
            unsafe {
                let _ = layout.GetMetrics(&mut m);
            }
        }
        m
    }
    pub fn height(&self, s: &str, w: f32, size: i32) -> f32 {
        self.metrics(s, w.max(1.), size, 0, 3).height.ceil()
    }
    pub fn tint(&self, r: R, color: Color, opacity: f32) {
        unsafe {
            self.brush.SetOpacity(opacity);
            self.block(r, 0., color);
            self.brush.SetOpacity(1.)
        }
    }
    pub fn info_anchor(&self, title: R, name: &str) -> R {
        let mut x = title.2;
        let mut y = 0.;
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        let mut center = title.1 + title.3 * 0.5;
        let last = name.encode_utf16().count().saturating_sub(1) as u32;
        if let Some(label) = self.layout(name, title.2, title.3, 14, 0, 3)
            && unsafe { label.HitTestTextPosition(last, true, &mut x, &mut y, &mut hit) }.is_ok()
        {
            let line = if y > 1. {
                let mut first = DWRITE_HIT_TEST_METRICS::default();
                unsafe {
                    let _ = label.HitTestPoint(
                        0.,
                        y + hit.height * 0.5,
                        &mut Default::default(),
                        &mut Default::default(),
                        &mut first,
                    );
                }
                let suffix: Vec<u16> = name
                    .encode_utf16()
                    .skip(first.textPosition as usize)
                    .collect();
                let suffix = String::from_utf16_lossy(&suffix);
                self.layout(&suffix, title.2, hit.height, 14, 0, 3)
                    .unwrap_or(label)
            } else {
                label
            };
            center = title.1 + y + hit.height * 0.5;
            if let Ok(ink) = unsafe { line.GetOverhangMetrics() } {
                center += (ink.bottom - ink.top) * 0.5;
            }
        }
        R(title.0 + x.min(title.2) + 3., center - 12.5, 25., 25.)
    }
    pub fn info_icon(&self, b: R, color: Color) {
        let ring = b.inset(6., 6.);
        let x = ring.0 + 6.5;
        self.outline(ring, 6.5, color);
        self.block(R(x - 0.75, ring.1 + 5.75, 1.5, 4.25), 0.75, color);
        self.block(R(x - 0.9, ring.1 + 3., 1.8, 1.8), 0.9, color);
    }
    pub fn hit_text(&self, text: &str, x: f32) -> usize {
        if x <= 0. || text.is_empty() {
            return 0;
        }
        unsafe {
            let Some(layout) = self.layout(text, 5000., 32., 14, 0, 0) else {
                return text.len();
            };
            let mut metrics = DWRITE_HIT_TEST_METRICS::default();
            let mut trailing = Default::default();
            let mut inside = Default::default();
            if layout
                .HitTestPoint(x, 16., &mut trailing, &mut inside, &mut metrics)
                .is_err()
            {
                return text.len();
            }
            let mut offset = metrics.textPosition
                + if trailing.as_bool() {
                    metrics.length
                } else {
                    0
                };
            for (i, c) in text.char_indices() {
                if offset < c.len_utf16() as u32 {
                    return i;
                }
                offset -= c.len_utf16() as u32;
            }
            text.len()
        }
    }
    pub fn width(&self, s: &str, size: i32, style: u8) -> f32 {
        self.metrics(s, 5000., size, style, 0)
            .widthIncludingTrailingWhitespace
            .ceil()
    }
    pub fn icon(&self, r: R, s: &str, n: i32, c: Color) {
        self.text(r, s, n, 2, 1, c)
    }
    fn imaging() -> Result<windows::Win32::Graphics::Imaging::IWICImagingFactory> {
        use windows::Win32::{Graphics::Imaging::CLSID_WICImagingFactory, System::Com::*};
        Ok(unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? })
    }
    fn load_logo(&self, dark: bool, size: i32) -> Result<ID2D1Bitmap> {
        use windows::Win32::UI::WindowsAndMessaging::HICON;
        unsafe {
            let bmp = Self::imaging()?.CreateBitmapFromHICON(HICON(crate::app_icon(dark, size)))?;
            use windows::Win32::Graphics::Imaging::*;
            let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &bmp)?;
            Ok(self.target.CreateBitmapFromWicBitmap(&pixels, None)?)
        }
    }
    pub fn logo(&self, r: R) {
        let dark = self.theme.dark;
        let mut logo = self.logo.borrow_mut();
        unsafe {
            let (mut x, mut y) = (96., 96.);
            self.target.GetDpi(&mut x, &mut y);
            let size = (r.2 * x / 96.).round() as i32;
            if logo
                .as_ref()
                .is_none_or(|(d, n, _)| (*d, *n) != (dark, size))
            {
                *logo = self.load_logo(dark, size).ok().map(|b| (dark, size, b));
            }
            if let Some((_, _, b)) = logo.as_ref() {
                self.target.DrawBitmap(
                    b,
                    Some(&r.rect()),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }
    fn load_photo(&self) -> Result<ID2D1Bitmap> {
        use windows::Win32::Graphics::Imaging::*;
        unsafe {
            let factory = Self::imaging()?;
            let stream = factory.CreateStream()?;
            stream.InitializeFromMemory(include_bytes!("../assets/monitor.webp"))?;
            let decoder = factory.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let clip = factory.CreateBitmapClipper()?;
            clip.Initialize(
                &frame,
                &WICRect {
                    X: 134,
                    Y: 118,
                    Width: 1532,
                    Height: 1204,
                },
            )?;
            let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &clip)?;
            Ok(self.target.CreateBitmapFromWicBitmap(&pixels, None)?)
        }
    }
    pub fn monitor(&self, x: f32, y: f32, w: f32) -> R {
        let s = w / 1532.;
        let bounds = R(x + 21. * s, y + 18. * s, s * 1487., s * 840.);
        if y + 1204. * s < self.bounds.get().1 || y > self.bounds.get().bottom() {
            return bounds;
        }
        if let Some(b) = self.photo.get_or_init(|| self.load_photo().ok()) {
            unsafe {
                self.target.DrawBitmap(
                    b,
                    Some(&R(x, y, w, 1204. * s).rect()),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                )
            }
        } else {
            let t = self.theme;
            self.frame(bounds, 5., t.input, t.rail);
            self.block(
                R(x + w * 0.47, bounds.bottom(), w * 0.06, 0.10 * w),
                2.,
                t.rail,
            );
            self.block(
                R(x + w * 0.31, bounds.bottom() + w * 0.1, w * 0.38, w * 0.02),
                3.,
                t.rail,
            );
        }
        bounds
    }
}

pub fn print_client(
    dc: HDC,
    w: i32,
    h: i32,
    scale: f32,
    quick: bool,
    s: &crate::state::State,
    ui: &mut crate::view::Ui,
) -> Result<()> {
    if w <= 0 || h <= 0 || dc.is_null() {
        return Ok(());
    }
    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dc_target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            ..Default::default()
        })?;
        dc_target.BindDC(
            windows::Win32::Graphics::Gdi::HDC(dc),
            &windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
        )?;
        let mut canvas = Canvas::build(factory, dc_target.into())?;
        canvas.size = (w as _, h as _);
        canvas.start(w as _, h as _, scale)?;
        crate::view::draw(s, ui, &canvas, quick);
        canvas.end()
    }
}
