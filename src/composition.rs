use crate::{
    paint::{Canvas, R},
    state::State,
    view::{self, Motion, Region, Ui, View},
};
use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, POINT},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};
use windows_numerics::Matrix3x2;
use windows_sys::Win32::{Graphics::Dwm::*, UI::Controls::MARGINS};

fn front_visual(
    device: &IDCompositionDevice,
    parent: &IDCompositionVisual,
) -> Result<IDCompositionVisual> {
    unsafe {
        let v = device.CreateVisual()?;
        parent.AddVisual(&v, false, None)?;
        Ok(v)
    }
}
struct Layer {
    visual: IDCompositionVisual,
    surface: Option<(u32, u32, IDCompositionSurface)>,
}
impl Layer {
    fn new(device: &IDCompositionDevice, parent: &IDCompositionVisual) -> Result<Self> {
        Ok(Self {
            visual: front_visual(device, parent)?,
            surface: None,
        })
    }
    fn render(
        &mut self,
        device: &IDCompositionDevice,
        ctx: &ID2D1DeviceContext,
        dpi: f32,
        rect: R,
        draw: impl FnOnce(),
    ) -> Result<()> {
        let (w, h) = (
            (rect.2 * dpi).ceil().max(1.) as u32,
            (rect.3 * dpi).ceil().max(1.) as u32,
        );
        unsafe {
            if !matches!(self.surface,Some((x,y,_)) if x==w && y==h) {
                let surface = device.CreateSurface(
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?;
                self.visual.SetContent(&surface)?;
                self.surface = Some((w, h, surface));
            }
            let surface = &self.surface.as_ref().unwrap().2;
            let mut offset = POINT::default();
            let tex: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            let result = (|| -> Result<()> {
                let bitmap = ctx.CreateBitmapFromDxgiSurface(
                    &tex,
                    Some(&D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                        dpiX: 96. * dpi,
                        dpiY: 96. * dpi,
                        ..Default::default()
                    }),
                )?;
                ctx.SetTarget(&bitmap);
                ctx.SetDpi(96. * dpi, 96. * dpi);
                ctx.BeginDraw();
                ctx.SetTransform(&Matrix3x2::translation(
                    offset.x as f32 / dpi - rect.0,
                    offset.y as f32 / dpi - rect.1,
                ));
                ctx.PushAxisAlignedClip(&rect.rect(), D2D1_ANTIALIAS_MODE_ALIASED);
                ctx.Clear(None);
                draw();
                ctx.PopAxisAlignedClip();
                let status = ctx.EndDraw(None, None);
                ctx.SetTarget(None);
                status?;
                Ok(())
            })();
            drop(tex);
            let end = surface.EndDraw();
            result?;
            end?;
            self.visual.SetOffsetX2(rect.0 * dpi)?;
            self.visual.SetOffsetY2(rect.1 * dpi)?;
            Ok(())
        }
    }
    fn release(&mut self) {
        if self.surface.take().is_some() {
            unsafe {
                let _ = self.visual.SetContent(None);
            }
        }
    }
    fn translate(
        &self,
        device: &IDCompositionDevice,
        m: Motion,
        base: f32,
        factor: f32,
        start: i64,
    ) -> Result<()> {
        let [a, b, c, d] = m.coefficients();
        unsafe {
            let anim = device.CreateAnimation()?;
            anim.SetAbsoluteBeginTime(start)?;
            anim.AddCubic(0., base + a * factor, b * factor, c * factor, d * factor)?;
            anim.End(Motion::SECONDS as f64, base + m.to * factor)?;
            self.visual.SetOffsetY(&anim)?;
        }
        Ok(())
    }
}

struct ScrollLayer {
    region: Region,
    clip: IDCompositionVisual,
    page: Layer,
    thumb: Layer,
    start: f32,
    end: f32,
}
struct Renderer {
    device: IDCompositionDevice,
    ctx: ID2D1DeviceContext,
    dpi: f32,
}
impl ScrollLayer {
    fn new(
        region: Region,
        device: &IDCompositionDevice,
        parent: &IDCompositionVisual,
    ) -> Result<Self> {
        let clip = front_visual(device, parent)?;
        let page = Layer::new(device, &clip)?;
        let thumb = Layer::new(device, &clip)?;
        Ok(Self {
            region,
            clip,
            page,
            thumb,
            start: 0.,
            end: 0.,
        })
    }
    fn contains(&self, u: &Ui) -> bool {
        let (offset, _, motion) = u.position(self.region);
        let range = self.start..=self.end;
        range.contains(&offset) && motion.is_none_or(|m| range.contains(&m.to))
    }
    fn scroll(&self, r: &Renderer, u: &Ui) -> Result<()> {
        let (offset, max, motion) = u.position(self.region);
        let rect = u.viewport(self.region);
        let (_, ratio) = view::thumb(rect.3, max);
        let dpi = r.dpi;
        unsafe {
            if let Some(m) = motion {
                let stats = r.device.GetFrameStatistics()?;
                let epoch = stats.currentTime
                    - (m.start.elapsed().as_secs_f64() * stats.timeFrequency as f64).round() as i64;
                self.page
                    .translate(&r.device, m, (rect.1 + self.start) * dpi, -dpi, epoch)?;
                self.thumb
                    .translate(&r.device, m, rect.1 * dpi, dpi * ratio, epoch)?;
            } else {
                self.page
                    .visual
                    .SetOffsetY2((rect.1 + self.start - offset) * dpi)?;
                self.thumb
                    .visual
                    .SetOffsetY2((rect.1 + offset * ratio) * dpi)?;
            }
        }
        Ok(())
    }
    fn render(&mut self, r: &Renderer, v: &mut View<'_>, cache: bool) -> Result<()> {
        let viewport = v.u.viewport(self.region);
        let (offset, max, motion) = v.u.position(self.region);
        let dpi = r.dpi;
        let to = motion.map_or(offset, |m| m.to);
        let extra = if cache {
            (viewport.3 * 0.5)
                .max((to - offset).abs())
                .min(viewport.3)
                .min(max)
        } else {
            0.
        };
        self.start = ((offset - extra).max(0.) * dpi).floor() / dpi;
        self.end = (offset + extra).min(max).max(offset);
        let rect = R(
            viewport.0,
            viewport.1 + self.start - offset,
            viewport.2,
            viewport.3 + self.end - self.start,
        );
        unsafe {
            self.clip.SetClip2(
                &R(
                    viewport.0 * dpi,
                    viewport.1 * dpi,
                    viewport.2 * dpi,
                    viewport.3 * dpi,
                )
                .rect(),
            )?;
        }
        v.c.bounds.set(rect);
        self.page
            .render(&r.device, &r.ctx, dpi, rect, || v.region(self.region, rect))?;
        v.c.bounds.set(viewport);
        let (_, max, _) = v.u.position(self.region);
        let (size, ratio) = view::thumb(viewport.3, max);
        let bar = R(viewport.right() - 12., viewport.1, 12., size);
        self.thumb.render(&r.device, &r.ctx, dpi, bar, || {
            if max > 0. {
                v.bar(self.region, bar.1 + offset * ratio, size, true);
            }
        })?;
        unsafe {
            self.thumb
                .visual
                .SetOffsetY2((viewport.1 + offset * ratio) * dpi)?;
        }
        Ok(())
    }
}
pub struct Composition {
    hwnd: HWND,
    renderer: Renderer,
    target: IDCompositionTarget,
    panels: [ScrollLayer; 2],
    shell: Layer,
    menu: ScrollLayer,
}
impl Composition {
    pub fn create(hwnd: HWND, factory: &ID2D1Factory) -> Result<(Self, ID2D1RenderTarget)> {
        unsafe {
            let mut dev = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )?;
            let gfx: IDXGIDevice = dev.context("Direct3D unavailable")?.cast()?;
            let ctx = factory
                .cast::<ID2D1Factory1>()?
                .CreateDevice(&gfx)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let device: IDCompositionDevice = DCompositionCreateDevice(&gfx)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let root = device.CreateVisual()?;
            let panels = [
                ScrollLayer::new(Region::Page, &device, &root)?,
                ScrollLayer::new(Region::Sidebar, &device, &root)?,
            ];
            let shell = Layer::new(&device, &root)?;
            let menu = ScrollLayer::new(Region::Menu, &device, &root)?;
            target.SetRoot(&root)?;
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let rt = ctx.cast()?;
            let mode = DWMSBT_MAINWINDOW;
            let mica = DwmSetWindowAttribute(
                hwnd.0,
                DWMWA_SYSTEMBACKDROP_TYPE as _,
                (&raw const mode).cast(),
                4,
            ) >= 0
                && DwmExtendFrameIntoClientArea(hwnd.0, &margins) >= 0;
            if !mica {
                let mode = DWMSBT_NONE;
                DwmSetWindowAttribute(
                    hwnd.0,
                    DWMWA_SYSTEMBACKDROP_TYPE as _,
                    (&raw const mode).cast(),
                    4,
                );
                anyhow::bail!("System backdrop unavailable");
            }
            Ok((
                Self {
                    hwnd,
                    renderer: Renderer {
                        device,
                        ctx,
                        dpi: 1.,
                    },
                    target,
                    panels,
                    shell,
                    menu,
                },
                rt,
            ))
        }
    }
    pub fn hide(&mut self) {
        self.shell.release();
        for panel in self.panels.iter_mut().chain([&mut self.menu]) {
            panel.page.release();
            panel.thumb.release();
        }
        unsafe {
            let _ = self.renderer.device.Commit();
            if let Ok(device) = self.renderer.ctx.GetDevice() {
                device.ClearResources(0);
            }
        }
    }
    pub fn scroll(&self, u: &Ui) -> Result<bool> {
        if !u.scrolling() || u.entered.is_some() || u.animation.is_some() {
            return Ok(false);
        }
        let layers = if u.popup.is_some() {
            std::slice::from_ref(&self.menu)
        } else {
            &self.panels[..]
        };
        if !layers.iter().all(|l| l.contains(u)) {
            return Ok(false);
        }
        for layer in layers {
            layer.scroll(&self.renderer, u)?;
        }
        unsafe {
            self.renderer.device.Commit()?;
        }
        Ok(true)
    }
    pub fn render(&mut self, s: &State, u: &mut Ui, c: &Canvas, dpi: f32) -> Result<bool> {
        let screen = R(0., 0., u.w, u.h);
        let quiet = u.scrolling();
        self.renderer.dpi = dpi;
        let r = &self.renderer;
        let mut v = view::prepare(s, u, c, false);
        let pointer = v.u.pointer;
        if quiet {
            v.u.pointer = (-1., -1.);
        }
        let result = (|| -> Result<()> {
            let moving = quiet && v.u.popup.is_none();
            for layer in &mut self.panels {
                layer.render(r, &mut v, moving)?;
            }
            c.bounds.set(screen);
            self.shell.render(&r.device, &r.ctx, dpi, screen, || {
                v.clip = screen;
                v.shell();
                v.notices();
                v.finish();
            })?;
            if v.u.popup.is_some() {
                self.menu.render(r, &mut v, quiet)?;
            } else {
                unsafe {
                    self.menu.clip.SetClip2(&R::default().rect())?;
                }
            }
            Ok(())
        })();
        c.bounds.set(screen);
        v.u.pointer = pointer;
        result?;
        if quiet && self.scroll(v.u)? {
            return Ok(true);
        }
        unsafe {
            r.device.Commit()?;
        }
        Ok(false)
    }
}
impl Drop for Composition {
    fn drop(&mut self) {
        unsafe {
            let _ = self.target.SetRoot(None);
            let _ = self.renderer.device.Commit();
            let mode = DWMSBT_NONE;
            DwmSetWindowAttribute(
                self.hwnd.0,
                DWMWA_SYSTEMBACKDROP_TYPE as _,
                (&raw const mode).cast(),
                4,
            );
            DwmExtendFrameIntoClientArea(self.hwnd.0, &MARGINS::default());
        }
    }
}
