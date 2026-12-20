use crate::{desktop::copy, paint::Canvas, state::State, view::*};
use anyhow::{Result, ensure};
use serde_json::json;
use std::time::Instant;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
fn down(v: u16) -> bool {
    unsafe { GetKeyState(v as i32) < 0 }
}
fn paste(s: &State) -> String {
    unsafe {
        if OpenClipboard(s.hwnd) == 0 {
            return String::new();
        }
        let mem = GetClipboardData(13);
        let mut text = String::new();
        if !mem.is_null() {
            let size = GlobalSize(mem) / 2;
            let p = GlobalLock(mem);
            if !p.is_null() {
                text =
                    crate::usb::string(std::slice::from_raw_parts(p as *const u16, size.min(4096)));
                GlobalUnlock(mem);
            }
        }
        CloseClipboard();
        text
    }
}
fn capture(s: &mut State, i: usize, k: u16) -> Result<()> {
    if k == VK_ESCAPE {
        s.recording = None;
        return Ok(());
    }
    if matches!(k, VK_MENU | VK_SHIFT | VK_CONTROL | VK_LWIN | VK_RWIN) || k > 254 {
        return Ok(());
    }
    let mut m = 0;
    let mut names = vec![];
    for (v, flag, n) in [
        (VK_CONTROL, 2, "Ctrl"),
        (VK_MENU, 1, "Alt"),
        (VK_SHIFT, 4, "Shift"),
        (VK_LWIN, 8, "Win"),
    ] {
        if down(v) || (v == VK_LWIN && down(VK_RWIN)) {
            m |= flag;
            names.push(n)
        }
    }
    ensure!(m != 0, "Include Ctrl, Alt, Shift or Win.");
    let mut buf = [0; 80];
    unsafe {
        let scan = MapVirtualKeyW(k as u32, MAPVK_VK_TO_VSC);
        GetKeyNameTextW((scan << 16) as _, buf.as_mut_ptr(), 80);
    }
    let key = crate::usb::string(&buf);
    ensure!(!key.is_empty(), "Choose a different key.");
    names.push(&key);
    s.recording = None;
    s.shortcut(
        i,
        json!({"Key":k,"Modifiers":m,"Caption":names.join(" + ")}),
    )
}
impl Ui {
    pub fn extend_selection(&mut self, c: &Canvas) {
        if let (Some(b), Some(k)) = (self.selecting, &self.focus) {
            let text = self.get(k);
            let width = b.2 - if k == "search" { 74. } else { 20. };
            let dx = c.width(&text[..text.floor_char_boundary(self.caret)], 14, 0);
            let x = self.pointer.0 - b.0 - 10. + (dx - width + 2.).max(0.);
            self.caret = c.hit_text(text, x);
            self.blink = true;
        }
    }
    pub fn mouse_down(&mut self, s: &mut State, c: &Canvas) -> Result<()> {
        self.tip = None;
        self.keyboard = None;
        self.selecting = None;
        self.stop_scrolling();
        s.recording = None;
        self.pressed = None;
        if let Some(mut b) = self.hit() {
            if let Act::Input(k) = &b.action {
                let active = self.focus.as_ref() == Some(k);
                if !active {
                    self.act(s, b.action, b.rect)?;
                    self.caret = 0;
                }
                self.selecting = Some(b.rect);
                self.extend_selection(c);
                if !active || !down(VK_SHIFT) {
                    self.mark = self.caret;
                }
                return Ok(());
            }
            if matches!(b.action, Act::Slider(..) | Act::Place(..) | Act::Scroll(_)) {
                self.focus = None;
                if let Act::Place(_, placement) = &mut b.action {
                    placement.grab(self.pointer);
                    self.keyboard = Some(b.action.clone());
                }
                self.thumb_offset = self.pointer.1 - b.rect.1;
                self.drag = Some(b);
                self.slide(s)?
            } else {
                self.pressed = Some(b.action)
            }
        } else {
            self.dismiss_popup();
            self.focus = None
        }
        Ok(())
    }
    pub fn mouse_up(&mut self, s: &mut State, c: &Canvas) -> Result<()> {
        if self.selecting.is_some() {
            self.extend_selection(c);
            self.selecting = None;
        } else if self.drag.is_some() {
            let result = self.slide(s);
            let action = self.drag.take().map(|b| b.action);
            result?;
            match action {
                Some(Act::Place(..)) => s.finish_move()?,
                Some(Act::Slider(..)) => s.flush(),
                _ => {}
            }
        } else if let Some(b) = self.hit()
            && self.pressed.take().as_ref() == Some(&b.action)
        {
            self.act(s, b.action, b.rect)?;
        }
        self.pressed = None;
        Ok(())
    }
    pub fn wheel(&mut self, d: f32) {
        self.keyboard = None;
        self.tip = None;
        self.hover_time = None;
        self.hover_due = false;
        let region = if self.popup.is_some() {
            Region::Menu
        } else if self.pointer.0 < 272. {
            Region::Sidebar
        } else {
            Region::Page
        };
        let height = self.viewport(region).3;
        let line = if region == Region::Menu {
            Popup::ROW
        } else {
            16.
        };
        let step = match self.wheel_lines.unwrap_or(3) {
            u32::MAX => height,
            n => (n as f32 * line).min(height),
        };
        let (_, max, _) = self.position(region);
        if step == 0. || max <= 0. || d == 0. {
            return;
        }
        let now = Instant::now();
        let smooth = !self.reduced_motion && d.abs() >= 1.;
        self.direct_until = (!smooth).then(|| now + std::time::Duration::from_millis(60));
        let (motion, offset) = match region {
            Region::Sidebar => (&mut self.nav_motion, &mut self.nav),
            Region::Page => (&mut self.scroll_motion, &mut self.scroll),
            Region::Menu => {
                let Some(p) = &mut self.popup else { return };
                (&mut p.motion, &mut p.offset)
            }
        };
        Motion::wheel(motion, offset, -d * step, max, smooth, now);
    }
    pub fn type_unit(&mut self, unit: u16) {
        if self.focus.is_none() {
            return;
        }
        if (0xd800..=0xdbff).contains(&unit) {
            self.surrogate = Some(unit);
            return;
        }
        let chars = char::decode_utf16(self.surrogate.take().into_iter().chain([unit]));
        for ch in chars.flatten() {
            self.type_text(&ch.to_string());
        }
    }
    fn selection(&self, text: &str) -> std::ops::Range<usize> {
        text.floor_char_boundary(self.mark.min(self.caret))
            ..text.floor_char_boundary(self.mark.max(self.caret))
    }
    pub fn type_text(&mut self, text: &str) {
        let Some(k) = self.focus.clone() else { return };
        let is_search = k == "search";
        let name = k == "name";
        let range = self.selection(self.get(&k));
        let v = self.fields.entry(k).or_default();
        let remaining = v.chars().count() - v[range.clone()].chars().count();
        let limit: usize = if is_search {
            160
        } else if name {
            64
        } else {
            4
        };
        let input: String = text
            .chars()
            .filter(|c| !c.is_control() && (is_search || name || c.is_ascii_digit()))
            .take(limit.saturating_sub(remaining))
            .collect();
        if !text.is_empty() && input.is_empty() {
            return;
        }
        self.caret = range.start + input.len();
        self.mark = self.caret;
        v.replace_range(range, &input);
        self.blink = true;
        if is_search {
            self.scroll_motion = None;
            self.scroll = 0.
        }
    }
    pub fn key(&mut self, s: &mut State, k: u16, quick: bool) -> Result<()> {
        if let Some(i) = s.recording {
            return capture(s, i, k);
        }
        if k != VK_ESCAPE && self.drag.as_ref().is_some_and(Spot::is_placement) {
            return Ok(());
        }
        if let Some(p) = &mut self.popup {
            match k {
                VK_ESCAPE => self.dismiss_popup(),
                VK_HOME => p.step(isize::MIN),
                VK_END => p.step(isize::MAX),
                VK_UP => p.step(-1),
                VK_DOWN => p.step(1),
                VK_PRIOR => p.step(-(p.count() as isize)),
                VK_NEXT => p.step(p.count() as isize),
                VK_RETURN | VK_SPACE => {
                    let Some((_, a)) = p.items.get(p.sel) else {
                        return Ok(());
                    };
                    let b = p.row(p.sel);
                    if b.1 < p.r.1 + 4.99 || b.bottom() > p.r.bottom() - 4.99 {
                        p.step(0);
                        return Ok(());
                    }
                    let a = a.clone();
                    self.act(s, a, b)?
                }
                _ => {}
            }
            return Ok(());
        }
        let ctrl = down(VK_CONTROL);
        if k == VK_F5 {
            s.refresh();
            return Ok(());
        }
        if k == VK_ESCAPE {
            if s.moving.take().is_some() {
                self.drag = None;
                self.keyboard = None;
                return Ok(());
            }
            self.focus = None;
            self.tip = None;
            s.serial = None;
            self.keyboard = None;
            if quick {
                unsafe {
                    ShowWindow(s.tray, SW_HIDE);
                }
            } else if !self.get("search").is_empty() {
                self.fields.remove("search");
                self.scroll_motion = None;
                self.scroll = 0.
            } else {
                s.editor = None
            }
            return Ok(());
        }
        if !quick && ctrl && k == 70 {
            self.keyboard = None;
            self.edit("search", self.get("search").into());
            self.mark = 0;
            return Ok(());
        }
        if k == VK_TAB && !self.spots.is_empty() {
            let active = self
                .focus
                .take()
                .and_then(|k| {
                    self.spots
                        .iter()
                        .position(|s| matches!(&s.action,Act::Input(key) if key == &k))
                })
                .or_else(|| self.keyboard_index());
            let len = self.spots.len();
            let backward = down(VK_SHIFT);
            let mut index = active.unwrap_or(if backward { 0 } else { len - 1 });
            for _ in 0..len {
                index = if backward {
                    (index + len - 1) % len
                } else {
                    (index + 1) % len
                };
                let spot = &self.spots[index];
                match &spot.action {
                    Act::Scroll(_) => continue,
                    Act::Input(_) => {
                        let b = spot.clone();
                        self.act(s, b.action, b.rect)?;
                    }
                    _ => self.keyboard = Some(spot.action.clone()),
                }
                break;
            }
            return Ok(());
        }
        if let Some(key) = self.focus.clone() {
            let range = self.selection(self.get(&key));
            if ctrl
                && !matches!(
                    k,
                    VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE | VK_BACK
                )
            {
                match k {
                    65 => {
                        self.mark = 0;
                        self.caret = self.get(&key).len();
                    }
                    67 | 88 if !range.is_empty() => {
                        copy(s.hwnd, &self.get(&key)[range])?;
                        if k == 88 {
                            self.type_text("")
                        }
                    }
                    86 => {
                        let v = paste(s);
                        if !v.is_empty() {
                            self.type_text(&v)
                        }
                    }
                    _ => {}
                }
                return Ok(());
            }
            if k == VK_RETURN {
                if key == "name" {
                    self.act(s, Act::Command("save"), Default::default())?
                } else if key == "search"
                    && let Some(&i) = crate::catalog::search(self.get("search")).first()
                {
                    self.act(s, Act::Jump(i), Default::default())?
                }
                return Ok(());
            }
            let v = self.fields.entry(key.clone()).or_default();
            let i = v.floor_char_boundary(self.caret);
            let mut left = v[..i].char_indices().next_back().map_or(0, |x| x.0);
            let mut right = v[i..].chars().next().map_or(i, |c| i + c.len_utf8());
            if ctrl {
                let prefix = v[..i].trim_end();
                left = prefix.trim_end_matches(|c: char| !c.is_whitespace()).len();
                let suffix = v[i..].trim_start_matches(|c: char| !c.is_whitespace());
                right = v.len() - suffix.trim_start().len();
            }
            let shift = down(VK_SHIFT);
            match k {
                VK_LEFT => {
                    self.caret = if !shift && !range.is_empty() {
                        range.start
                    } else {
                        left
                    }
                }
                VK_RIGHT => {
                    self.caret = if !shift && !range.is_empty() {
                        range.end
                    } else {
                        right
                    }
                }
                VK_HOME => self.caret = 0,
                VK_END => self.caret = v.len(),
                VK_BACK | VK_DELETE => {
                    let deletion = if !range.is_empty() {
                        range
                    } else if k == VK_BACK {
                        left..i
                    } else {
                        i..right
                    };
                    self.caret = deletion.start;
                    v.replace_range(deletion, "");
                }
                _ => return Ok(()),
            }
            self.blink = true;
            if !shift || matches!(k, VK_BACK | VK_DELETE) {
                self.mark = self.caret;
            }
            if key == "search" {
                self.scroll_motion = None;
                self.scroll = 0.
            }
            return Ok(());
        }
        if let Some(i) = self.keyboard_index() {
            let b = &self.spots[i];
            if matches!(k, VK_RETURN | VK_SPACE) {
                return self.act(s, b.action.clone(), b.rect);
            }
            if matches!(k, VK_RIGHT | VK_LEFT | VK_UP | VK_DOWN) {
                match &b.action {
                    Act::Place(o, _) => {
                        let (mut xy, limits) = s.coordinates(*o);
                        let axis = usize::from(matches!(k, VK_UP | VK_DOWN));
                        let step = if matches!(k, VK_LEFT | VK_UP) { -1 } else { 1 };
                        xy[axis] = (xy[axis] + step).clamp(0, limits[axis]);
                        s.moving = Some((*o, xy));
                        return Ok(());
                    }
                    Act::Slider(key, lo, hi, n) => {
                        let step = if matches!(k, VK_LEFT | VK_DOWN) {
                            -1
                        } else {
                            1
                        };
                        return s.stage(key, (n + step).clamp(*lo, *hi));
                    }
                    _ => {}
                }
            }
        }
        self.scroll_motion = None;
        self.scroll = match k {
            VK_HOME => 0.,
            VK_END => self.max,
            VK_PRIOR => self.scroll - self.h * 0.72,
            VK_NEXT => self.scroll + self.h * 0.72,
            VK_UP => self.scroll - 44.,
            VK_DOWN => self.scroll + 44.,
            _ => self.scroll,
        }
        .clamp(0., self.max);
        Ok(())
    }
    pub fn motion(&mut self, s: &mut State, x: f32, y: f32) -> Result<()> {
        if self.pointer != (x, y) {
            self.tip = None;
            self.hover_time = Some(Instant::now());
            self.hover_due = true;
            self.pointer = (x, y)
        }
        self.slide(s)
    }
}
