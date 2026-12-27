use crate::{catalog::*, paint::*, protocol::*, state::*};
use std::time::Instant;
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Command(&'static str),
    Page(usize),
    Group(usize),
    Tab(usize),
    Jump(usize),
    Set(String, i32),
    Mode(String, i32),
    Action(&'static str),
    Input(String),
    Place(Overlay, Placement),
    Select(&'static str, usize),
    Menu(Vec<(String, Act)>, usize),
    Preset(&'static str, String),
    Slider(String, i32, i32, i32),
    Unlink(String),
    Info(String),
    Scroll(Region),
}
use Act::*;
pub const ITEM_RADIUS: f32 = 6.;
pub type Options = Vec<(String, Act)>;
pub fn options(name: &'static str, items: impl IntoIterator<Item = impl Into<String>>) -> Options {
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| (v.into(), Select(name, i)))
        .collect()
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    travel: R,
    limits: [i32; 2],
    pub marker: R,
}
impl Placement {
    pub fn new(screen: R, (w, h): (f32, f32), coordinates: ([i32; 2], [i32; 2])) -> Self {
        let ([x, y], [mx, my]) = coordinates;
        let travel = screen.inset(w / 2., h / 2.);
        let marker = R(
            screen.0 + travel.2 * x as f32 / mx as f32,
            screen.1 + travel.3 * y as f32 / my as f32,
            w,
            h,
        );
        Self {
            travel,
            limits: [mx, my],
            marker,
        }
    }
    pub fn grab(&mut self, (x, y): (f32, f32)) {
        let r = self.marker;
        if r.inside(x, y) {
            self.travel.0 += x - (r.0 + r.2 / 2.);
            self.travel.1 += y - (r.1 + r.3 / 2.);
        }
    }
    pub fn position(&self, (x, y): (f32, f32)) -> [i32; 2] {
        let [mx, my] = self.limits;
        let r = self.travel;
        let axis = |d: f32, span: f32, max: i32| {
            ((d / span.max(1.)).clamp(0., 1.) * max as f32).round() as i32
        };
        [axis(x - r.0, r.2, mx), axis(y - r.1, r.3, my)]
    }
}
#[derive(Clone, Debug)]
pub struct Spot {
    pub rect: R,
    pub action: Act,
}
impl Spot {
    pub fn is_placement(&self) -> bool {
        matches!(self.action, Place(..))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Page,
    Sidebar,
    Menu,
}
#[derive(Clone)]
pub struct Popup {
    pub r: R,
    pub items: Options,
    pub offset: f32,
    pub motion: Option<Motion>,
    pub sel: usize,
}
impl Popup {
    pub const ROW: f32 = 34.;
    pub fn new(anchor: R, w: f32, h: f32, items: Options, sel: usize) -> Self {
        let below = h - 8. - anchor.bottom() - 3.;
        let above = anchor.1 - 3. - 48.;
        let desired = items.len().min(12);
        let down = below >= desired as f32 * Self::ROW + 10. || below >= above;
        let room = if down { below } else { above };
        let n = desired.min(((room - 10.) / Self::ROW).max(1.) as usize);
        let height = n as f32 * Self::ROW + 10.;
        let width = anchor
            .2
            .max(if items.iter().any(|i| i.0.len() > 30) {
                370.
            } else {
                197.
            })
            .min((w - 16.).max(1.));
        let x = (anchor.right() - width).clamp(8., (w - width - 8.).max(8.));
        let y = if down {
            anchor.bottom() + 3.
        } else {
            anchor.1 - height - 3.
        };
        let sel = if sel < items.len() { sel } else { 0 };
        Self {
            r: R(x, y, width, height),
            offset: sel.saturating_sub(n / 2).min(items.len() - n) as f32 * Self::ROW,
            motion: None,
            items,
            sel,
        }
    }
    pub fn count(&self) -> usize {
        ((self.r.3 - 10.) / Self::ROW) as usize
    }
    pub fn max(&self) -> f32 {
        (self.items.len() - self.count()) as f32 * Self::ROW
    }
    pub fn row(&self, index: usize) -> R {
        R(
            self.r.0 + 5.,
            self.r.1 + 5. + index as f32 * Self::ROW - self.offset,
            self.r.2 - 10.,
            Self::ROW,
        )
    }
    pub fn step(&mut self, d: isize) {
        self.motion = None;
        self.sel = self
            .sel
            .saturating_add_signed(d)
            .min(self.items.len().saturating_sub(1));
        let top = self.sel as f32 * Self::ROW;
        self.offset = self.offset.min(top).max(top + Self::ROW - (self.r.3 - 10.));
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub start: Instant,
    pub from: f32,
    pub to: f32,
    velocity: f32,
}
impl Motion {
    pub const SECONDS: f32 = 0.084;
    pub fn coefficients(self) -> [f32; 4] {
        let d = self.to - self.from;
        let t = Self::SECONDS;
        let v = self.velocity;
        [
            self.from,
            v,
            (3. * d - 2. * v * t) / (t * t),
            (v * t - 2. * d) / (t * t * t),
        ]
    }
    fn sample(self, now: Instant) -> (f32, f32) {
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        if t >= Self::SECONDS {
            return (self.to, 0.);
        }
        let [a, b, c, d] = self.coefficients();
        (a + t * (b + t * (c + t * d)), b + t * (2. * c + 3. * d * t))
    }
    pub fn wheel(
        slot: &mut Option<Self>,
        value: &mut f32,
        delta: f32,
        max: f32,
        animate: bool,
        now: Instant,
    ) {
        let prev = slot.map_or(*value, |m| m.to);
        if let Some(m) = *slot {
            *value = m.sample(now).0.clamp(0., max);
        }
        let mut to = (prev + delta).clamp(0., max);
        if (to - *value) * delta < 0. || !animate {
            to = (*value + delta).clamp(0., max);
        }
        if !animate || (to - *value).abs() < 0.01 {
            *value = to;
            *slot = None;
        } else if prev != to {
            let mean = (to - *value) / Self::SECONDS;
            let v = slot.map_or(0., |m| m.sample(now).1);
            let velocity = if v * mean <= 0. {
                mean * 1.85
            } else {
                mean * (v / mean).clamp(0.85, 2.5)
            };
            *slot = Some(Self {
                start: now,
                from: *value,
                to,
                velocity,
            });
        }
    }
    fn advance(slot: &mut Option<Self>, value: &mut f32, max: f32, now: Instant) {
        if let Some(m) = *slot {
            *value = m.sample(now).0.clamp(0., max);
            if now.saturating_duration_since(m.start).as_secs_f32() >= Self::SECONDS || m.to > max {
                *value = m.to.clamp(0., max);
                *slot = None;
            }
        }
    }
}
#[derive(Clone, Default)]
pub struct Ui {
    pub w: f32,
    pub h: f32,
    pub scroll: f32,
    pub composited: bool,
    pub direct_until: Option<Instant>,
    pub wheel_lines: Option<u32>,
    pub scroll_motion: Option<Motion>,
    pub nav_motion: Option<Motion>,
    pub reduced_motion: bool,
    pub hover_due: bool,
    pub copied: bool,
    pub thumb_offset: f32,
    pub max: f32,
    pub nav: f32,
    pub nav_max: f32,
    pub nav_jump: Option<f32>,
    pub nav_page: Option<usize>,
    pub pointer: (f32, f32),
    pub spots: Vec<Spot>,
    pub popup: Option<Popup>,
    pub focus: Option<String>,
    pub fields: Routes,
    pub caret: usize,
    pub mark: usize,
    pub selecting: Option<R>,
    pub surrogate: Option<u16>,
    pub blink: bool,
    pub tip: Option<(R, String)>,
    pub anchor: String,
    pub jump: Option<f32>,
    pub keyboard: Option<Act>,
    pub zoomed: bool,
    pub animation: Option<(String, Instant, bool)>,
    pub hover_time: Option<Instant>,
    pub drag: Option<Spot>,
    pub pressed: Option<Act>,
    pub entered: Option<Instant>,
}
impl Ui {
    pub fn get(&self, k: &str) -> &str {
        self.fields.get(k).map_or("", String::as_str)
    }
    pub fn viewport(&self, region: Region) -> R {
        match region {
            Region::Page => R(273., 48., (self.w - 273.).max(1.), (self.h - 48.).max(1.)),
            Region::Sidebar => R(0., 48., 272., (self.h - 129.).max(1.)),
            Region::Menu => self
                .popup
                .as_ref()
                .map_or(R::default(), |p| p.r.inset(2., 5.)),
        }
    }
    pub fn position(&self, region: Region) -> (f32, f32, Option<Motion>) {
        match region {
            Region::Page => (self.scroll, self.max, self.scroll_motion),
            Region::Sidebar => (self.nav, self.nav_max, self.nav_motion),
            Region::Menu => self
                .popup
                .as_ref()
                .map_or((0., 0., None), |p| (p.offset, p.max(), p.motion)),
        }
    }
    pub fn dismiss_popup(&mut self) {
        if self.popup.take().is_some() {
            self.stop_scrolling();
            self.spots.clear();
            self.pressed = None;
            self.drag = None;
        }
    }
    pub fn stop_scrolling(&mut self) {
        self.scroll_motion = None;
        self.nav_motion = None;
        self.direct_until = None;
        self.composited = false;
        if let Some(p) = &mut self.popup {
            p.motion = None;
        }
    }
    pub fn scrolling(&self) -> bool {
        self.scroll_motion.is_some()
            || self.nav_motion.is_some()
            || self.direct_until.is_some()
            || self.popup.as_ref().is_some_and(|p| p.motion.is_some())
    }
    pub fn settle(&mut self, now: Instant) -> bool {
        if !self.composited {
            return false;
        }
        self.advance(now);
        if self.scrolling() {
            return false;
        }
        self.composited = false;
        true
    }
    pub fn animating(&self) -> bool {
        self.entered.is_some()
            || self.animation.is_some()
            || self.scroll_motion.is_some()
            || self.nav_motion.is_some()
            || self.popup.as_ref().is_some_and(|p| p.motion.is_some())
    }
    pub fn advance(&mut self, now: Instant) {
        if self.direct_until.is_some_and(|deadline| now >= deadline) {
            self.direct_until = None;
        }
        Motion::advance(&mut self.scroll_motion, &mut self.scroll, self.max, now);
        Motion::advance(&mut self.nav_motion, &mut self.nav, self.nav_max, now);
        if let Some(p) = &mut self.popup {
            let max = p.max();
            Motion::advance(&mut p.motion, &mut p.offset, max, now);
        }
        let expired =
            |t: Instant| self.reduced_motion || now.saturating_duration_since(t).as_millis() >= 160;
        if self.entered.is_some_and(expired) {
            self.entered = None;
        }
        if self.animation.as_ref().is_some_and(|(_, t, _)| expired(*t)) {
            self.animation = None;
        }
    }
    pub fn reset(&mut self) {
        self.stop_scrolling();
        self.scroll = 0.;
        self.focus = None;
        self.keyboard = None;
        self.tip = None;
        self.popup = None;
        self.entered = Some(Instant::now())
    }
    pub fn keyboard_index(&self) -> Option<usize> {
        let focused = self.keyboard.as_ref()?;
        self.spots
            .iter()
            .position(|spot| match (&spot.action, focused) {
                (Slider(a, ..), Slider(b, ..)) => a == b,
                (Place(a, _), Place(b, _)) => a == b,
                (a, b) => a == b,
            })
    }
    pub fn hit_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        self.spots.iter().rposition(|s| s.rect.inside(x, y))
    }
    pub fn hit(&self) -> Option<Spot> {
        self.hit_at(self.pointer).map(|i| self.spots[i].clone())
    }
    pub fn edit(&mut self, key: &str, text: String) {
        self.caret = text.len();
        self.mark = self.caret;
        self.selecting = None;
        self.surrogate = None;
        self.blink = true;
        self.fields.insert(key.into(), text);
        self.focus = Some(key.into())
    }
    pub fn invalidate(&mut self) {
        self.stop_scrolling();
        self.hover_due = false;
        self.hover_time = None;
        self.entered = None;
        self.animation = None;
        self.pointer = (-1., -1.);
        self.focus = None;
        self.popup = None;
        self.tip = None;
        self.keyboard = None;
        self.drag = None;
        self.selecting = None;
        self.surrogate = None;
        self.pressed = None
    }
}
pub struct View<'a> {
    pub s: &'a State,
    pub c: &'a Canvas,
    pub t: Theme,
    pub u: &'a mut Ui,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub clip: R,
    pub quick: bool,
    panel: Option<R>,
}
pub fn thumb(height: f32, max: f32) -> (f32, f32) {
    let size = (height * height / (height + max)).max(30.).min(height);
    (size, (height - size) / max.max(f32::EPSILON))
}
pub const REPO_ICON: R = R(223., 8., 32., 32.);
pub fn search_rect(w: f32) -> R {
    let width = (w - 444.).clamp(110., 516.);
    R(((w + 124. - width) / 2.).round(), 8., width, 32.)
}
pub fn draw(s: &State, u: &mut Ui, c: &Canvas, quick: bool) {
    let mut v = prepare(s, u, c, quick);
    if quick {
        v.quick()
    } else {
        v.draw_region(Region::Page);
        v.draw_region(Region::Sidebar);
        v.clip = R(0., 0., v.u.w, v.u.h);
        v.shell();
        v.notices();
    }
    v.finish();
    if v.u.popup.is_some() {
        v.draw_region(Region::Menu);
    }
}
pub fn prepare<'a>(s: &'a State, u: &'a mut Ui, c: &'a Canvas, quick: bool) -> View<'a> {
    u.spots.clear();
    if u.scrolling() {
        u.tip = None;
    }
    let width = (u.w - 340.).clamp(250., 1000.);
    let clip = R(0., 0., u.w, u.h);
    View {
        s,
        t: c.theme,
        c,
        u,
        x: (272. + (clip.2 - 272. - width) * 0.5).round(),
        y: 72.,
        w: width,
        clip,
        quick,
        panel: None,
    }
}
impl View<'_> {
    pub fn finish(&mut self) {
        if let Some(i) = self.u.keyboard_index() {
            let spot = &self.u.spots[i];
            let r = spot.rect;
            if let Place(_, p) = &spot.action {
                self.c.clip(r);
                self.c.outline(p.marker.inset(-2., -2.), 6., self.t.fg);
                self.c.pop();
            } else {
                self.c
                    .block(R(r.0, r.bottom() - 2., r.2, 2.), 1., self.t.accent)
            }
        } else {
            self.u.keyboard = None;
        }
        self.overlay();
    }
    pub fn hit(&mut self, r: R, a: Act) -> bool {
        let clip = self.clip;
        let x = r.0.max(clip.0);
        let y = r.1.max(clip.1);
        let bounds = R(
            x,
            y,
            r.right().min(clip.right()) - x,
            r.bottom().min(clip.bottom()) - y,
        );
        if bounds.2 <= 0. || bounds.3 <= 0. {
            return false;
        }
        let interactive = self.u.popup.is_none() || matches!(a, Scroll(Region::Menu));
        if !interactive {
            return false;
        }
        self.u.spots.push(Spot {
            rect: bounds,
            action: a,
        });
        bounds.inside(self.u.pointer.0, self.u.pointer.1)
    }
    pub fn color(&self, on: bool) -> Color {
        if on {
            self.t.fg
        } else {
            blend(self.t.fg, self.t.card, 0.56)
        }
    }
    pub fn icon(&mut self, r: R, g: &str, a: Act, tip: &str) {
        let hover = self.hit(r, a);
        if hover {
            self.c.block(r, 4., self.t.hover);
            if !tip.is_empty()
                && self
                    .u
                    .hover_time
                    .is_some_and(|t| t.elapsed().as_millis() > 500)
            {
                self.u.tip = Some((r, tip.into()))
            }
        }
        self.c.icon(r, g, 14, self.t.fg)
    }
    pub fn button_width(&self, caption: &str) -> f32 {
        (self.c.width(caption, 14, 0) + 26.).max(52.)
    }
    pub fn button(&mut self, r: R, caption: &str, a: Act, on: bool) -> R {
        let t = self.t;
        let w = self.button_width(caption).min(r.2.max(0.));
        let b = R(r.right() - w, r.1 + (r.3 - 32.) / 2., w, 32.);
        let hover = on && self.hit(b, a);
        self.c.frame(
            b,
            4.,
            if hover {
                blend(t.fill, t.fg, 0.055)
            } else if on {
                t.fill
            } else {
                blend(t.card, t.fill, 0.55)
            },
            if on { t.line } else { t.edge },
        );
        self.c.text(b, caption, 14, 0, 1, self.color(on));
        R(r.0, r.1, r.2 - w - 8., r.3)
    }
    pub fn combo(&mut self, r: R, w: f32, items: Options, index: usize, enabled: bool) {
        let on = enabled && !items.is_empty();
        let b = R(r.right() - w, r.1 + (r.3 - 32.) * 0.5, w, 32.);
        let t = self.t;
        let label = items
            .get(index)
            .map(|p| p.0.clone())
            .unwrap_or_else(|| "Choose…".into());
        let hover = on && self.hit(b, Menu(items, index));
        self.c.frame(
            b,
            4.,
            if hover {
                blend(t.fill, t.fg, 0.05)
            } else {
                t.fill
            },
            t.line,
        );
        self.c.text(
            R(b.0 + 11., b.1, b.2 - 40., 32.),
            &label,
            14,
            0,
            0,
            self.color(on),
        );
        self.c.icon(
            R(b.right() - 31., b.1, 28., 32.),
            "\u{e70d}",
            11,
            self.color(on),
        )
    }
    pub fn toggle(&mut self, r: R, k: &str, yes: bool, a: Act, on: bool) {
        let b = R(r.right() - 40., r.1 + r.3 * 0.5 - 10., 40., 20.);
        let t = self.t;
        let h = on && self.hit(R(b.0 - 43., b.1 - 7., 85., 34.), a);
        let d = if h { 14. } else { 12. };
        let mut f = if yes { 1. } else { 0. };
        if let Some((key, start, to)) = &self.u.animation
            && k == key
            && *to == yes
        {
            let p = (start.elapsed().as_secs_f32() / 0.16).min(1.);
            f = if yes {
                1. - (1. - p).powi(3)
            } else {
                (1. - p).powi(3)
            }
        }
        let accent = if on { t.accent } else { t.rail };
        if h && f < 1. {
            self.c.block(b, 10., t.hover);
        }
        if f > 0. {
            self.c
                .block(b, 10., accent | ((f * 255.).round().max(1.) as u32) << 24);
        }
        self.c.outline(
            b,
            10.,
            blend(t.layer(0x7f8493, 0x6a6f7d, t.muted), accent, f),
        );
        self.c.block(
            R(b.0 + 10. + 20. * f - d / 2., b.1 + 10. - d / 2., d, d),
            d / 2.,
            blend(t.layer(0xd1d4df, 0x525969, t.muted), t.on, f),
        );
        self.c.text(
            R(b.0 - 50., b.1, 40., 20.),
            if yes { "On" } else { "Off" },
            14,
            0,
            2,
            self.color(on),
        )
    }
    pub fn check(&mut self, r: R, label: &str, yes: bool, a: Act, on: bool) {
        let t = self.t;
        let h = on && self.hit(r, a);
        let b = R(r.0, r.1 + (r.3 - 19.) / 2., 19., 19.);
        if yes {
            self.c.block(b, 4., if on { t.accent } else { t.rail });
            self.c.icon(b, "\u{e73e}", 12, t.on)
        } else {
            self.c.frame(
                b,
                4.,
                if h { t.fill } else { t.card },
                if on { t.muted } else { t.rail },
            )
        }
        self.c.text(
            R(r.0 + 27., r.1, r.2 - 30., r.3),
            label,
            13,
            0,
            0,
            self.color(on),
        )
    }
    pub fn slider(&mut self, r: R, k: &str, [min, max]: [i32; 2], raw: i32, on: bool) {
        let t = self.t;
        let n = raw.clamp(min, max);
        let w = if self.quick { 0. } else { 59. };
        let track = R(r.0, r.1 + (r.3 - 32.) * 0.5, r.2 - w, 32.);
        let h = on && self.hit(track, Slider(k.into(), min, max, n));
        if self.quick && track.inside(self.u.pointer.0, self.u.pointer.1) {
            self.u.tip = Some((
                track,
                if on {
                    value(k, n)
                } else {
                    why(&self.s.snap, k)
                },
            ))
        }
        let left = track.0 + 9.;
        let width = (track.2 - 18.).max(1.);
        let x = left + width * ((n - min) as f32 / (max - min).max(1) as f32);
        let y = track.1 + 16.;
        let a = if on { t.accent } else { t.rail };
        self.c.block(R(left, y - 2., width, 4.), 2., t.rail);
        self.c.block(R(left, y - 2., x - left, 4.), 2., a);
        self.c
            .frame(R(x - 10., y - 10., 20., 20.), 10., t.fill, t.line);
        let d = if h { 7. } else { 5. };
        self.c.block(R(x - d, y - d, d * 2., d * 2.), d, a);
        if !self.quick {
            self.c
                .text(R(r.right() - w, r.1, w, r.3), &value(k, raw), 13, 1, 2, a)
        }
    }
    pub fn entry(&mut self, r: R, k: &str, hint: &str, default: &str) {
        let t = self.t;
        let active = self.u.focus.as_deref() == Some(k);
        let hover = self.hit(r, Input(k.into()));
        self.c.frame(
            r,
            4.,
            match (k == "search", active, hover) {
                (true, true, _) => t.layer(0x1d1e21, 0xffffff, t.input),
                (true, _, true) => t.layer(0x15ffffff, 0xffffff, t.fill),
                (true, _, _) => t.layer(0x0fffffff, 0xd9ffffff, t.input),
                (_, true, _) => t.input,
                (_, _, true) => t.layer(0x2e3240, 0xffffff, t.fill),
                _ => t.layer(0x292c3a, 0xffffff, t.input),
            },
            if k == "search" {
                t.layer(0x1fffffff, 0x21000000, t.edge)
            } else {
                t.line
            },
        );
        self.c.block(
            R(
                r.0 + 1.,
                r.bottom() - if active { 2. } else { 1. },
                r.2 - 2.,
                if active { 2. } else { 1. },
            ),
            1.,
            if active {
                t.accent
            } else {
                t.layer(0x8c91a2, 0x777d8d, t.rail)
            },
        );
        let b = R(
            r.0 + 10.,
            r.1,
            r.2 - if k == "search" { 74. } else { 20. },
            r.3,
        );
        let text = self.u.fields.get(k).map_or(default, String::as_str);
        if text.is_empty() {
            self.c.text(b, hint, 14, 0, 0, t.muted)
        }
        let dx = if active {
            self.c
                .width(&text[..text.floor_char_boundary(self.u.caret)], 14, 0)
        } else {
            0.
        };
        let start = b.0 - (dx - b.2 + 2.).max(0.);
        let line = R(start, b.1, 5000., b.3);
        self.c.clip(b);
        self.c.text(line, text, 14, 0, 0, t.fg);
        if active && self.u.mark != self.u.caret {
            let mark = self
                .c
                .width(&text[..text.floor_char_boundary(self.u.mark)], 14, 0);
            let selection = R(start + dx.min(mark), b.1 + 5., (dx - mark).abs(), 22.);
            self.c.block(selection, 0., t.accent);
            self.c.clip(selection);
            self.c.text(line, text, 14, 0, 0, t.on);
            self.c.pop()
        } else if active && self.u.blink {
            self.c.block(R(start + dx, b.1 + 6., 1., 20.), 0., t.fg)
        }
        self.c.pop()
    }
    pub fn anchor(&mut self, key: &str) {
        if !key.is_empty() && self.u.anchor == key && self.u.jump.is_none() {
            self.u.jump = Some((self.y + self.u.scroll - self.clip.1 - 5.).max(0.))
        }
    }
    pub fn card(&mut self, title: &str) {
        self.anchor(title);
        let t = self.t;
        let r = R(self.x, self.y, self.w, 44.);
        self.panel_row(r);
        self.c.icon(
            R(self.x + 14., self.y, 20., 44.),
            DATA.icons.get(title).map_or("\u{e713}", String::as_str),
            15,
            t.fg,
        );
        self.c.text(
            R(self.x + 44., self.y, self.w - 80., 44.),
            title,
            14,
            1,
            0,
            t.fg,
        );
        let open = match title {
            "Timer" => Some(self.s.timer),
            "Reported values" => Some(self.s.reported),
            "Settings in this profile" => Some(self.s.review),
            _ => None,
        };
        if let Some(open) = open {
            let a = match title {
                "Timer" => "timer",
                "Reported values" => "reported",
                _ => "review",
            };
            let h = self.hit(r, Command(a));
            self.c.icon(
                R(r.right() - 40., r.1, 30., 44.),
                if open { "\u{e70e}" } else { "\u{e70d}" },
                11,
                if h { t.accent } else { t.fg },
            )
        }
        self.y += 44.
    }
    fn finish_panel(&mut self) {
        if let Some(r) = self.panel.take() {
            self.c.clip(R(r.0, r.bottom() - 7., r.2, 7.));
            self.c.panel(r);
            self.c.pop();
        }
    }
    pub fn panel_row(&mut self, r: R) {
        let continues = self.panel.is_some_and(|p| (p.bottom() - r.1).abs() < 0.01);
        if !self.quick {
            let mut piece = r;
            if continues {
                piece.1 -= 14.;
                piece.3 += 14.;
            } else {
                self.finish_panel();
            }
            let top = if continues { r.1 - 7. } else { r.1 };
            self.c.clip(R(r.0, top, r.2, r.bottom() - 7. - top));
            self.c.panel(piece);
            self.c.pop();
            self.panel = Some(piece);
        }
        if continues || (self.quick && r.1 > 44.) {
            self.c
                .block(R(r.0 + 1., r.1, r.2 - 2., 1.), 0., self.t.edge);
        }
    }
    pub fn space(&mut self, height: f32) -> R {
        let r = R(self.x, self.y, self.w, height);
        self.panel_row(r);
        self.y += height;
        r.inset(17., 0.)
    }
    pub fn row(&mut self, name: &str, sub: &str, reserve: f32) -> R {
        self.anchor(name);
        let r = self.space(self.row_height(name, sub, self.w - 34., reserve));
        self.labels(r, name, sub, reserve);
        r
    }
    pub fn row_height(&self, name: &str, sub: &str, width: f32, reserve: f32) -> f32 {
        let w = (width - reserve - 12.).max(36.);
        let h = if sub.is_empty() {
            0.
        } else {
            self.c.height(sub, w, 12) + 4.
        };
        (self.c.height(name, w, 14) + h + 22.).max(if sub.is_empty() { 61. } else { 66. })
    }
    pub fn labels(&self, r: R, name: &str, sub: &str, reserve: f32) -> R {
        let t = self.t;
        let w = (r.2 - reserve - 12.).max(0.);
        let h = if sub.is_empty() {
            0.
        } else {
            self.c.height(sub, w, 12) + 4.
        };
        let main = self.c.height(name, w, 14);
        let y = r.1 + (r.3 - main - h) * 0.5;
        self.c.text(R(r.0, y, w, main), name, 14, 0, 3, t.fg);
        self.c
            .text(R(r.0, y + main + 3., w, h), sub, 12, 0, 3, t.muted);
        R(r.0, y, w, main)
    }
    pub fn end(&mut self) {
        self.finish_panel();
        self.y += 9.
    }
    pub fn section(&mut self, name: &str) {
        self.c
            .text(R(self.x, self.y, self.w, 36.), name, 14, 1, 0, self.t.fg);
        self.y += 36.
    }
    pub fn plain(&mut self, name: &str, sub: &str, button: &str, a: Act, on: bool) {
        let r = self.row(name, sub, self.c.width(button, 14, 0) + 26.);
        self.button(r, button, a, on);
    }
    pub fn drop_row(&mut self, name: &str, sub: &str, items: Options, i: usize, w: f32) {
        let r = self.row(name, sub, w);
        self.combo(r, w, items, i, true)
    }
}

impl View<'_> {
    fn nav_row(&mut self, y: f32, group: Option<usize>, page: Option<usize>) {
        let t = self.t;
        let r = R(4., y, 261., 36.);
        let (label, icon, a, dx, sel) = if let Some(i) = page {
            let p = &DATA.pages[i];
            (
                p.name.as_str(),
                p.icon.as_str(),
                Page(i),
                if matches!(i, 6 | 9) { 0. } else { 30. },
                self.s.page == i && self.u.get("search").trim().is_empty(),
            )
        } else {
            let i = group.unwrap();
            (GROUPS[i].0, GROUPS[i].1, Group(i), 0., false)
        };
        let h = self.hit(r, a);
        if sel || h {
            self.c.block(
                r,
                4.,
                if sel {
                    t.layer(0x14ffffff, 0x10172038, t.hover)
                } else {
                    t.layer(0x10ffffff, 0x0b172038, t.hover)
                },
            )
        }
        if sel {
            if self.u.nav_page != page {
                self.u.nav_page = page;
                let top = y.clamp(
                    self.clip.1 + 4.,
                    (self.clip.bottom() - 40.).max(self.clip.1 + 4.),
                );
                self.u.nav_jump = Some(self.u.nav + y - top);
            }
            self.c.block(R(8. + dx, y + 10., 3., 16.), 1.5, t.accent)
        }
        self.c.icon(R(18. + dx, y, 18., 36.), icon, 14, t.fg);
        self.c
            .text(R(44. + dx, y, 190. - dx, 36.), label, 14, 0, 0, t.fg);
        if let Some(i) = group {
            self.c.icon(
                R(236., y, 24., 36.),
                if self.s.groups[i] {
                    "\u{e70e}"
                } else {
                    "\u{e70d}"
                },
                10,
                t.fg,
            )
        }
    }
    pub fn shell(&mut self) {
        let t = self.t;
        let w = self.u.w;
        let h = self.u.h;
        let c = self.c;
        let s = self.s;
        c.logo(R(14., 14., 20., 20.));
        c.text(R(42., 0., 172., 48.), "Open Gaming Control", 12, 0, 0, t.fg);
        if self.hit(REPO_ICON, Command("repo")) {
            c.block(REPO_ICON, 4., t.hover)
        }
        c.github();
        let search = search_rect(w);
        self.entry(search, "search", "Search for settings", "");
        self.icon(
            R(search.right() - 33., 10., 30., 28.),
            "\u{e721}",
            Command("focus"),
            "",
        );
        if !self.u.get("search").is_empty() {
            self.icon(
                R(search.right() - 60., 10., 26., 28.),
                "\u{e711}",
                Command("clear"),
                "Clear search",
            )
        }
        for (i, (g, name)) in [
            ("\u{e921}", "min"),
            (
                if self.u.zoomed {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
                "max",
            ),
            ("\u{e8bb}", "close"),
        ]
        .into_iter()
        .enumerate()
        {
            let b = R(w - 138. + 46. * i as f32, 0., 46., 34.);
            let hot = self.hit(b, Command(name));
            if hot {
                c.block(b, 0., if i == 2 { 0xc42b1c } else { t.hover })
            }
            c.icon(b, g, 10, if hot && i == 2 { 0xffffff } else { t.fg })
        }
        let footer = h - 81.;
        c.block(R(6., footer, 262., 1.), 0., t.edge);

        c.text(
            R(16., h - 74., 204., 20.),
            "MPG 271QRX QD-OLED",
            12,
            1,
            0,
            t.fg,
        );
        let status = if s.switching_hdr() {
            "Switching HDR mode…"
        } else if !s.notice.is_empty() {
            s.notice.as_str()
        } else if !s.drafts.is_empty()
            || s.pending
                .iter()
                .any(|j| matches!(j, crate::engine::Job::Write(_)))
        {
            "Saving to monitor…"
        } else {
            &s.connection
        };
        c.icon(
            R(16., h - 55., 12., 20.),
            if s.online { "\u{e73e}" } else { "\u{e7ba}" },
            10,
            t.muted,
        );
        c.text(R(33., h - 55., 192., 20.), status, 12, 0, 0, t.fg);
        self.icon(
            R(229., h - 66., 30., 30.),
            "\u{e72c}",
            Command("refresh"),
            "Refresh monitor settings (F5)",
        );
        for (x, k, v) in [
            (16., "Firmware", s.snap.firmware.as_str()),
            (
                129.,
                "SN",
                s.serial.as_ref().map_or("", |(value, _)| value.as_str()),
            ),
        ] {
            let b = R(x, h - 28., if x < 100. { 106. } else { 136. }, 22.);
            let dx = if x < 100. { 52. } else { 22. };
            c.text(b, k, 11, 0, 0, t.muted);
            if x > 100. && s.online && self.hit(b, Command("serial")) {
                c.block(R(x + 17., h - 28., 119., 22.), 4., t.hover)
            }
            if x > 100. && s.serial.is_none() && s.online {
                for i in 0..12 {
                    let cx = x + dx + i as f32 * 6.6;
                    let cy = b.1 + 11.;
                    for (j, f) in [(3.2, 0.08), (2.3, 0.14), (1.7, 0.35), (1., 0.63)] {
                        c.block(
                            R(cx - j, cy - j, j * 2., j * 2.),
                            j,
                            blend(t.bg, t.muted, f),
                        )
                    }
                }
            } else {
                c.text(
                    R(x + dx, b.1, b.2 - dx, b.3),
                    if v.is_empty() { "—" } else { v },
                    11,
                    if x > 100. { 3 } else { 0 },
                    0,
                    t.fg,
                )
            }
        }
        self.u.copied = s
            .serial
            .as_ref()
            .is_some_and(|(_, e)| e.elapsed().as_millis() < 900);
        if self.u.copied {
            let r = R(113., h - 61., 143., 31.);
            c.frame(r, 5., t.popup, t.line);
            c.text(r, "Serial number copied", 12, 0, 1, t.fg)
        }
    }
    fn navigation(&mut self) {
        let (c, t, s) = (self.c, self.t, self.s);
        let mut y = 52. - self.u.nav;
        self.nav_row(y, None, Some(6));
        y += 40.;
        self.nav_row(y, None, Some(9));
        y += 44.;
        c.block(R(8., y, 255., 1.), 0., t.edge);
        y += 6.;
        for (i, group) in GROUPS.iter().enumerate() {
            self.nav_row(y, Some(i), None);
            y += 40.;
            if s.groups[i] {
                for &page in group.2 {
                    self.nav_row(y, None, Some(page));
                    y += 40.
                }
            }
        }
        self.u.nav_max = (y + self.u.nav - self.clip.bottom()).max(0.);
    }
    pub fn region(&mut self, region: Region, paint: R) {
        self.clip = self.u.viewport(region);
        self.c.clip(paint);
        match region {
            Region::Page => self.content(),
            Region::Sidebar => self.navigation(),
            Region::Menu => self.menu_rows(paint),
        }
        self.c.pop();
    }
    fn draw_region(&mut self, region: Region) {
        self.region(region, self.u.viewport(region));
        let (offset, max, _) = self.u.position(region);
        if max > 0. {
            let (size, ratio) = thumb(self.clip.3, max);
            self.bar(region, self.clip.1 + ratio * offset, size, false);
        }
    }
    pub fn bar(&mut self, region: Region, y: f32, size: f32, layer: bool) {
        let r = self.clip;
        let hot = self.hit(R(r.right() - 12., y, 12., size), Scroll(region));
        self.draw_thumb(if layer { r.1 } else { y }, size, hot);
    }
    pub fn draw_thumb(&self, y: f32, size: f32, hot: bool) {
        let r = self.clip;
        self.c.block(
            R(
                r.right() - if hot { 9. } else { 6. },
                y,
                if hot { 6. } else { 3. },
                size,
            ),
            3.,
            if hot {
                self.t.layer(0xa9aebd, 0x555c6d, self.t.rail)
            } else {
                self.t.layer(0x747988, 0x838897, self.t.rail)
            },
        )
    }
    fn content(&mut self) {
        self.y -= self.u.scroll;
        let t = self.t;
        let s = self.s;
        let p = &DATA.pages[s.page];
        let searching = !self.u.get("search").trim().is_empty();
        self.c.text(
            R(self.x, self.y, self.w, 41.),
            if searching { "Search results" } else { &p.name },
            30,
            1,
            0,
            t.fg,
        );
        self.y += 42.;
        if !searching && !p.hint.is_empty() {
            self.c
                .text(R(self.x, self.y, self.w, 22.), &p.hint, 14, 0, 0, t.muted);
            self.y += 29.
        }
        let mut tabs = vec![];
        for sec in &p.sections {
            if !sec.tab.is_empty() && !tabs.contains(&&sec.tab) {
                tabs.push(&sec.tab)
            }
        }
        let i = s.tabs[s.page];
        let tab = tabs.get(i).map_or("", |v| v.as_str());
        let basic = tab == "Picture" && !s.snap.values.is_empty();
        self.y += 6.;
        if !searching && (!s.snap.values.is_empty() || s.page == 7) && !tabs.is_empty() {
            self.c
                .block(R(self.x, self.y + 39., self.w, 1.), 0., t.edge);
            let mut x = self.x;
            let total: f32 = tabs.iter().map(|tab| self.c.width(tab, 14, 1)).sum();
            let extra = ((self.w - total + 4.) / tabs.len() as f32).clamp(4., 30.);
            for (j, tab) in tabs.iter().enumerate() {
                let w = self.c.width(tab, 14, 1) + extra - 4.;
                let r = R(x, self.y, w, 39.);
                if self.hit(r, Tab(j)) {
                    self.c
                        .block(R(x + 2., self.y + 2., w - 4., 32.), 4., t.hover)
                }
                let selected = i == j;
                self.c.text(
                    r,
                    tab,
                    14,
                    selected as u8,
                    1,
                    if selected { t.fg } else { t.muted },
                );
                if selected {
                    self.c
                        .block(R(x + 7., self.y + 38., w - 14., 2.), 1., t.accent)
                }
                x += w + 4.
            }
            self.y += 57.
        }
        let offset = self.u.entered.map_or(0., |t| {
            ((1. - (t.elapsed().as_secs_f32() / 0.16).min(1.)).powi(3) * 8.).round()
        });
        self.y += offset;
        if searching {
            let hits = search(self.u.get("search"));
            if hits.is_empty() {
                self.c.text(
                    R(self.x, self.y, self.w, 48.),
                    "No settings match your search.",
                    14,
                    0,
                    0,
                    t.muted,
                )
            }
            for id in hits {
                let h = &INDEX[id];
                let b = R(self.x, self.y, self.w, 62.);
                let hot = self.hit(b, Jump(id));
                self.c.panel(b);
                if hot {
                    self.c.block(b, 7., t.hover);
                }
                let page = &DATA.pages[h.page];
                self.c
                    .icon(R(self.x + 14., self.y, 24., 62.), &page.icon, 16, t.fg);
                self.labels(
                    R(self.x + 48., self.y, self.w - 68., 62.),
                    &h.title,
                    &page.name,
                    32.,
                );
                self.c.icon(
                    R(b.right() - 40., self.y, 32., 62.),
                    "\u{e76c}",
                    11,
                    t.muted,
                );
                self.y += 66.
            }
        } else {
            if !s.online && !basic && s.page != 8 {
                self.card("Monitor connection");
                let r = self.space(175.);
                let img = (r.2 * 0.34).min(198.);
                self.c.monitor(r.0, r.1 + 87. - img * 0.393, img);
                let b = R(r.0 + img + 18., r.1 + 12., r.2 - img - 18., 147.);
                self.c
                    .text(R(b.0, b.1, b.2, 31.), &s.connection, 17, 1, 0, t.fg);
                let hint = match s.connection.as_str() {
                    "No video connection" => {
                        "Check the video cable and the monitor’s input source."
                    }
                    "Multiple QRX displays" => {
                        "Disconnect the other QRX to choose which one to control."
                    }
                    "USB disconnected" => "Connect the monitor’s USB upstream cable.",
                    "Multiple USB connections" => "Connect only one supported USB monitor.",
                    _ => "Check the USB connection and close other monitor utilities.",
                };
                self.c
                    .text(R(b.0, b.1 + 31., b.2, 62.), hint, 13, 0, 3, t.muted);
                self.button(
                    R(
                        b.0,
                        b.1 + 98.,
                        self.c.width("Check connection", 14, 0) + 26.,
                        34.,
                    ),
                    "Check connection",
                    Command("refresh"),
                    true,
                );
                self.end()
            }
            if s.online || basic || matches!(s.page, 6..=9) {
                self.body(tab)
            }
        }
        self.finish_panel();
        self.u.max = (self.y - offset
            + self.u.scroll
            + if s.error.is_empty() && !s.update {
                25.
            } else {
                88.
            }
            - self.u.h)
            .max(0.);
    }
    pub fn notices(&mut self) {
        let s = self.s;
        let t = self.t;
        self.clip = R(0., 0., self.u.w, self.u.h);
        if s.update && s.error.is_empty() {
            let r = R(self.u.w - 184., self.u.h - 46., 150., 32.);
            let h = self.hit(r, Command("update"));
            self.c.frame(r, 4., if h { t.fill } else { t.card }, t.line);
            self.c.text(r, "Update available", 14, 0, 1, t.accent)
        }
        if !s.error.is_empty() {
            let b = R(self.x, self.u.h - 79., self.w, 64.);
            self.hit(b, Command("dismiss"));
            self.c.frame(b, 7., t.popup, t.line);
            self.c.text(
                R(self.x + 16., b.1, self.w - 65., 64.),
                &s.error,
                13,
                0,
                3,
                t.err,
            );
            self.icon(
                R(b.right() - 41., b.1 + 16., 32., 32.),
                "\u{e711}",
                Command("dismiss"),
                "Dismiss",
            )
        }
    }
    fn menu_rows(&mut self, paint: R) {
        let Some(p) = &self.u.popup else {
            return;
        };
        let t = self.t;
        let y0 = self.clip.1 - p.offset;
        let first = ((paint.1 - y0) / Popup::ROW).floor() as usize;
        let end = ((paint.bottom() - y0) / Popup::ROW).ceil() as usize;
        for i in first..end.min(p.items.len()) {
            let (title, action) = &p.items[i];
            let b = p.row(i);
            let top = b.1.max(self.clip.1);
            let hit = R(
                b.0,
                top,
                b.2 - if p.max() > 0. { 9. } else { 0. },
                b.bottom().min(self.clip.bottom()) - top,
            );
            if hit.3 > 0. {
                self.u.spots.push(Spot {
                    rect: hit,
                    action: action.clone(),
                });
            }
            if hit.inside(self.u.pointer.0, self.u.pointer.1) || i == p.sel {
                self.c.block(b, ITEM_RADIUS, blend(t.popup, t.fg, 0.07));
            }
            if i == p.sel {
                self.c.block(R(b.0, b.1 + 9., 3., 16.), 1.5, t.accent);
            }
            self.c.text(b.inset(11., 0.), title, 14, 0, 0, t.fg);
        }
    }
    fn overlay(&mut self) {
        let t = self.t;
        if let Some(p) = &self.u.popup {
            let r = p.r;
            self.c.frame(r, 8., t.popup, t.line);
        } else if let Some((anchor, text)) = &self.u.tip {
            let width = (self.c.width(text, 13, 0) + 24.)
                .clamp(100., 360.)
                .min(self.u.w - 16.);
            let h =
                (self.c.height(text, width - 22., 13) + 14.).clamp(34., self.u.h.max(52.) - 16.);
            let b = R(
                anchor.0.min(self.u.w - width - 10.).max(6.),
                if anchor.bottom() + h + 16. < self.u.h {
                    anchor.bottom() + 5.
                } else {
                    (anchor.1 - h - 5.).max(6.)
                },
                width,
                h,
            );
            self.c.frame(b, 6., t.popup, t.line);
            self.c.text(b.inset(11., 5.), text, 13, 0, 3, t.fg)
        }
    }
    fn quick(&mut self) {
        let c = self.c;
        let t = self.t;
        let s = self.s;
        c.logo(R(14., 12., 20., 20.));
        c.text(R(40., 0., 298., 44.), "MPG 271QRX QD-OLED", 13, 0, 0, t.fg);
        self.x = 12.;
        self.w = 326.;
        self.y = 44.;
        c.frame(R(12., 44., 326., self.u.h - 102.), 7., t.card, t.edge);
        if !s.snap.values.is_empty() {
            for k in ["Brightness", "Contrast", "Sharpness"] {
                if s.snap.values.contains_key(k) {
                    self.setting(k)
                }
            }
        } else {
            c.text(
                R(28., 49., 288., 69.),
                "Connect the monitor’s USB upstream cable.",
                13,
                0,
                3,
                t.muted,
            )
        }
        let y = self.u.h - 48.;
        c.text(
            R(16., y, 238., 42.),
            if !s.error.is_empty() {
                &s.error
            } else if !s.notice.is_empty() {
                &s.notice
            } else {
                &s.connection
            },
            12,
            0,
            0,
            t.muted,
        );
        self.icon(
            R(265., y + 4., 32., 32.),
            "\u{e72c}",
            Command("refresh"),
            "Check USB connection",
        );
        self.icon(
            R(301., y + 4., 32., 32.),
            "\u{e713}",
            Command("show"),
            "Open settings",
        )
    }
}
