use crate::{
    catalog::*,
    desktop::*,
    paint::*,
    profile::*,
    protocol::*,
    view::{Act::*, *},
};
impl View<'_> {
    pub fn body(&mut self, tab: &str) {
        let s = self.s;
        let t = self.t;
        let p = s.page;
        match p {
            0 => {
                self.card("Picture mode");
                if s.online {
                    let mut items = Options::new();
                    let mut index = usize::MAX;
                    for (k, n) in picture_modes(s.snap.hdr) {
                        if s.snap.field().ok() == Some(k) && s.current(k) == Some(n) {
                            index = items.len();
                        }
                        items.push((
                            format!(
                                "{} · {}",
                                if k == GAME { "Game" } else { "Pro" },
                                value(k, n)
                            ),
                            Mode(k.into(), n),
                        ));
                    }
                    let signal = s
                        .snap
                        .hdr
                        .map(|v| if v { "HDR" } else { "SDR" })
                        .unwrap_or("Unknown signal");
                    let hz = s
                        .current("RefreshRateHz")
                        .map(|v| format!(" · {v} Hz"))
                        .unwrap_or_default();
                    let source = s
                        .current("InputSource")
                        .map(|v| format!("{} · ", value("InputSource", v)))
                        .unwrap_or_default();
                    let r = self.row("Preset", &format!("{source}{signal}{hz}"), 215.);
                    self.combo(r, 215., items, index, !s.busy());
                }
                if tab == "Picture" {
                    self.anchor("Windows HDR");
                    if let Some(enabled) = s.windows_hdr {
                        let r = self.row("Windows HDR", "", 94.);
                        self.toggle(
                            r,
                            "windows_hdr",
                            enabled,
                            Command("windows_hdr"),
                            !s.busy() && s.drafts.is_empty(),
                        );
                    } else {
                        self.plain(
                            "Windows HDR",
                            "",
                            "Display settings",
                            Command("display_settings"),
                            true,
                        );
                    }
                }
                self.end()
            }
            2 => self.pip(),
            6 => {
                self.card("App preferences");
                let r = self.row(
                    "Launch on startup",
                    if s.startup.1 {
                        "Disabled by Windows. Open Startup apps to enable it."
                    } else {
                        "Start in the tray when you sign in to Windows."
                    },
                    if s.startup.1 { 218. } else { 90. },
                );
                if s.startup.1 {
                    self.button(
                        R(r.0, r.1, r.2 - 100., r.3),
                        "Startup apps",
                        Command("startup_apps"),
                        true,
                    );
                }
                self.toggle(r, "startup", s.startup.0, Command("startup"), true);
                self.end();
                if s.online {
                    self.card("Monitor maintenance");
                    self.plain(
                        "Factory reset",
                        "",
                        "Reset",
                        Action("FactoryReset"),
                        !s.busy(),
                    );
                    self.end()
                }
            }
            8 => return self.windows_page(),
            9 => return self.saved_page(),
            _ => {}
        }
        if s.online || p == 0 {
            for sec in &DATA.pages[p].sections {
                if sec.tab != tab {
                    continue;
                }
                let keys: Vec<_> = sec
                    .keys
                    .iter()
                    .filter(|k| s.snap.values.contains_key(*k))
                    .collect();
                if keys.is_empty() {
                    continue;
                }
                self.card(&sec.name);
                if sec.name == "Timer" && !s.timer {
                    self.end();
                    continue;
                }
                for k in &keys {
                    self.setting(k)
                }
                match sec.name.as_str() {
                    "Mystic Light" => self.lights(),
                    "Timer" => {
                        if s.current("GameTimerCounterLoc") == Some(4) {
                            self.position(Overlay::Timer);
                        }
                        self.countdowns();
                    }
                    "Smart Crosshair" if s.current("Crosshair").is_some_and(|v| v > 0) => self.position(Overlay::Aim),
                    "Refresh rate counter" if s.current("FPSCounterLoc") == Some(4) && s.current("FPSCounter") == Some(1) => self.position(Overlay::Counter),
                    "Panel protection" => self.monitor_action(
                        "Panel Protect",
                        "Runs the OLED maintenance cycle. The display is unavailable for several minutes.",
                        "Start…",
                        "PanelProtect",
                    ),
                    "Navi Key" => self.plain(
                        "Defaults",
                        "Restore the monitor’s factory mappings for the four joystick directions.",
                        "Restore defaults",
                        Command("navi"),
                        keys.len() == 4 && !s.busy(),
                    ),
                    _ => {}
                }
                self.end();
            }
        }
        match p {
            2 => {
                self.card("Signal routing");
                for (title, button, a) in [
                    ("Swap picture sources", "Swap", "PIPDisplaySwap"),
                    ("Switch audio source", "Switch", "PIPAudioSwap"),
                ] {
                    self.monitor_action(
                        title,
                        "Requires PIP or PBP with two active video signals.",
                        button,
                        a,
                    )
                }
                self.end()
            }
            6 if s.online => {
                self.y += 10.;
                let b = R(self.x, self.y, self.w, 44.);
                self.hit(b, Command("reported"));
                self.c
                    .text(b.inset(15., 0.), "Reported values", 14, 0, 0, t.muted);
                self.c.icon(
                    R(b.right() - 32., b.1, 30., 44.),
                    if s.reported { "\u{e70e}" } else { "\u{e70d}" },
                    11,
                    t.fg,
                );
                self.y += 44.;
                if s.reported {
                    self.y += 8.;
                    for k in s
                        .snap
                        .values
                        .keys()
                        .filter(|k| !DATA.limits.contains_key(*k))
                    {
                        self.setting(k)
                    }
                }
            }
            7 if tab == "Macro Key" => self.macro_key(),
            7 => self.shortcuts(tab),
            _ => {}
        }
    }
    fn monitor_action(&mut self, name: &str, sub: &str, button: &str, a: &'static str) {
        let s = self.s;
        self.plain(
            name,
            sub,
            button,
            Action(a),
            !s.busy()
                && s.online
                && (a == "PanelProtect" || s.current("PIPPBPOff").is_some_and(|v| v > 0)),
        )
    }
    pub fn setting(&mut self, k: &str) {
        let s = self.s;
        let t = self.t;
        let Some(n) = s.current(k) else { return };
        let name = label(k);
        self.anchor(name);
        let range = DATA.limits.get(k);
        let on = s.snap.available(k) && !s.busy();
        let reason = if range.is_some() && !s.snap.available(k) {
            why(&s.snap, k)
        } else {
            String::new()
        };
        let subtitle = if matches!(k, "PIPPBPOff" | "DisplayHDR" | "Brightness") {
            reason.as_str()
        } else {
            ""
        };
        let rw = self.w - 34.;
        let is_slider = range.is_some_and(|[lo, hi]| {
            (hi - lo >= 10 && crate::protocol::step(k) == 1 && !DATA.choices.contains_key(k))
                || k == "Sharpness"
        });
        let mut items = Options::new();
        let width = if self.quick {
            rw - 27.
        } else if toggle(k) {
            94.
        } else if is_slider {
            239f32.min(rw * 0.56)
        } else {
            let [lo, hi] = range.copied().unwrap_or([n, n]);
            items = (lo..=hi)
                .filter(|&v| valid(k, v))
                .map(|v| {
                    let caption = if k == "GameTimer" && v > 0 {
                        let sec = s.countdowns()[(v - 1) as usize];
                        format!("Timer {v} · {:02}:{:02}", sec / 60, sec % 60)
                    } else {
                        value(k, v)
                    };
                    (caption, Set(k.into(), v))
                })
                .collect();
            items
                .iter()
                .map(|(label, _)| self.c.width(label, 14, 0))
                .fold(94., f32::max)
                .min(183.)
                + 42.
        };
        let r = self.space(if self.quick {
            37.
        } else {
            self.row_height(name, subtitle, rw, width + 22.)
        });
        if self.quick {
            self.c.icon(
                R(r.0 - 6., r.1, 21., r.3),
                match k {
                    "Brightness" => "\u{e706}",
                    "Contrast" => "\u{e7f8}",
                    _ => "\u{e91b}",
                },
                14,
                t.muted,
            )
        } else {
            let title = self.labels(r, name, subtitle, width + 22.);
            let mut info = DATA.help.get(k).cloned().unwrap_or_default();
            if !reason.is_empty() && subtitle.is_empty() {
                info = format!("{reason}\n\n{info}").trim().into()
            }
            if !info.is_empty() {
                let b = self.c.info_anchor(title, name);
                if self.hit(b, Info(info.clone())) {
                    self.c.block(b.inset(0.5, 0.5), ITEM_RADIUS, t.fill);
                    self.u.tip = Some((b, info))
                }
                self.c.info_icon(b, t.muted)
            }
        }
        let end = R(r.right() - width, r.1, width, r.3);
        if let Some(&limits) = range {
            if is_slider {
                self.slider(end, k, limits, n, on)
            } else if toggle(k) {
                self.toggle(r, k, n != 0, Set(k.into(), 1 - n), on)
            } else {
                let selected = items
                    .iter()
                    .position(|(_, act)| matches!(act,Set(_,v)if *v==n))
                    .unwrap_or(usize::MAX);
                self.combo(r, width, items, selected, on)
            }
        } else {
            self.c.text(end, &value(k, n), 13, 0, 2, t.muted)
        }
    }
    fn screen_preview(&mut self, label: Option<&str>) -> R {
        let w = if label.is_some() {
            ((self.w - 34.) * 0.55).min(344.)
        } else {
            (self.w - 34.).min(431.)
        };
        let height = w * 888. / 1532.;
        let r = self.space(height + 28.);
        let x = if let Some(title) = label {
            self.labels(
                r,
                title,
                "Drag to place. Use the arrow keys to fine-tune.",
                w,
            );
            r.right() - w
        } else {
            r.0 + (r.2 - w) / 2.
        };
        self.c.clip(R(x, r.1 + 14., w, height));
        let screen = self.c.monitor(x, r.1 + 14., w);
        self.c.pop();
        self.c.block(screen.inset(-0.75, -0.75), 0., self.t.bg);
        screen
    }
    fn position(&mut self, o: Overlay) {
        let (title, label) = match o {
            Overlay::Counter => {
                let hz = self.s.current("RefreshRateHz").filter(|&v| v > 0);
                (
                    "Move counter",
                    Some(hz.map_or_else(|| "Hz".into(), |v| v.to_string())),
                )
            }
            Overlay::Timer => {
                let slot = self.s.current("GameTimer").unwrap_or(1).clamp(1, 4);
                let seconds = self.s.countdowns()[slot as usize - 1];
                (
                    "Move timer",
                    Some(format!("{:02}:{:02}", seconds / 60, seconds % 60)),
                )
            }
            Overlay::Aim => ("Move crosshair", None),
            Overlay::Inset => return,
        };
        let screen = self.screen_preview(Some(title));
        let t = self.t;
        let grid = t.layer(0x19ffffff, 0x18000000, t.rail);
        for f in [1. / 3., 2. / 3.] {
            self.c
                .block(R(screen.0 + screen.2 * f, screen.1, 1., screen.3), 0., grid);
            self.c
                .block(R(screen.0, screen.1 + screen.3 * f, screen.2, 1.), 0., grid);
        }
        self.c.outline(screen, 1., t.line);
        let color = if self.s.busy() { t.rail } else { t.accent };
        if let Some(label) = label {
            let size = (self.c.width(&label, 12, 1) + 12., 22.);
            let marker = self.placement(o, screen, size);
            self.c.block(marker, 4., color);
            self.c.text(marker, &label, 12, 1, 1, t.on);
        } else {
            let marker = self.placement(o, screen, (24., 24.));
            self.c.outline(marker.inset(4., 4.), 8., color);
            self.c.block(marker.inset(11., 0.), 1., color);
            self.c.block(marker.inset(0., 11.), 1., color);
        }
    }
    fn placement(&mut self, o: Overlay, screen: R, size: (f32, f32)) -> R {
        let t = self.t;
        let placement = Placement::new(screen, size, self.s.coordinates(o));
        let r = placement.marker;
        if !self.s.busy() && self.hit(screen, Place(o, placement)) {
            self.c.outline(screen, 2., t.accent);
        }
        if self.s.moving.is_some_and(|(id, _)| id == o) {
            self.c
                .tint(R(r.0 + r.2 / 2., screen.1, 1., screen.3), t.accent, 0.45);
            self.c
                .tint(R(screen.0, r.1 + r.3 / 2., screen.2, 1.), t.accent, 0.45);
        }
        r
    }
    fn countdowns(&mut self) {
        for (i, n) in self.s.countdowns().into_iter().enumerate() {
            let r = self.row(&format!("Timer {}", i + 1), "Minutes and seconds", 212.);
            let b = self.button(r, "Start", Select("countdown", i), !self.s.busy());
            let y = b.1 + (b.3 - 32.) * 0.5;
            self.entry(
                R(b.right() - 125., y, 53., 32.),
                &format!("min{i}"),
                "mm",
                &format!("{:02}", n / 60),
            );
            self.c
                .text(R(b.right() - 72., y, 18., 32.), ":", 14, 0, 1, self.t.muted);
            self.entry(
                R(b.right() - 54., y, 53., 32.),
                &format!("sec{i}"),
                "ss",
                &format!("{:02}", n % 60),
            );
        }
    }
    fn pip(&mut self) {
        self.card("Screen layout");
        let s = self.s;
        let t = self.t;
        let b = self.screen_preview(None);
        let mode = |k: &str| s.current(k).unwrap_or(0);
        let c = self.c;
        let draw = |r: R, text: &str, active: bool| {
            c.frame(
                r.inset(1., 1.),
                4.,
                if active { t.fill } else { t.input },
                if active { t.accent } else { t.rail },
            );
            c.text(r, text, 13, 1, 1, t.fg)
        };
        let primary = value("InputSource", mode("InputSource"));
        if mode("PIPPBPOff") == 2 {
            if mode("PBPMode") == 2 {
                draw(b, "Custom split", false)
            } else {
                let x = b.2 * 0.5;
                draw(
                    R(b.0, b.1, x, b.3),
                    &value("PBPSource1", mode("PBPSource1")),
                    false,
                );
                draw(
                    R(b.0 + x, b.1, b.2 - x, b.3),
                    &value("PBPSource2", mode("PBPSource2")),
                    true,
                )
            }
        } else if mode("PIPPBPOff") == 1 {
            draw(b, "", false);
            let i = mode("PIPLoc");
            let w = b.2 * (0.25 + 0.10 * mode("PIPSize").clamp(0, 2) as f32);
            let h = w * 9. / 16.;
            let inset = if i == 4 {
                self.placement(Overlay::Inset, b, (w, h))
            } else {
                let pad = b.2 * 9. / 400.;
                R(
                    b.0 + pad + (i % 2) as f32 * (b.2 - w - 2. * pad),
                    b.1 + pad + (i / 2) as f32 * (b.3 - h - 2. * pad),
                    w,
                    h,
                )
            };
            let label_y = if inset.1 + inset.3 / 2. < b.1 + b.3 / 2. {
                b.bottom() - 30.
            } else {
                b.1 + 6.
            };
            c.text(R(b.0, label_y, b.2, 24.), &primary, 13, 1, 1, t.muted);
            draw(inset, &value("PIPSource", mode("PIPSource")), true)
        } else {
            draw(b, &primary, false)
        }
        self.end()
    }
    fn lights(&mut self) {
        let s = self.s;
        let Some(draft) = s.lights() else {
            return;
        };
        let enabled = !s.busy() && s.current("MysticLight") == Some(1) && s.snap.lighting.is_some();
        let effects = crate::lighting::EFFECTS;
        self.anchor("Lighting effect");
        let r = self.row("Lighting effect", "", 168.);
        self.combo(
            r,
            168.,
            options("effect", effects.iter().map(|&(_, name)| name)),
            effects
                .iter()
                .position(|e| e.0 == draft.effect)
                .unwrap_or(usize::MAX),
            enabled,
        );
        if draft.effect == 1 {
            self.anchor("Rear LEDs");
            let r = self.row("Rear LEDs", "Select an LED to change its color.", 132.);
            self.button(r, "Set all colors…", Select("led", 9), enabled);
            let r = self.space(62.);
            let w = (r.2 / 9.).min(78.);
            for (i, color) in draft.colors.into_iter().enumerate() {
                let b = R(
                    r.0 + (r.2 - 9. * w) / 2. + i as f32 * w + 3.,
                    r.1 + 3.,
                    w - 6.,
                    38.,
                );
                let hover = enabled && self.hit(b, Select("led", i));
                self.c.frame(
                    b,
                    6.,
                    if enabled {
                        color
                    } else {
                        blend(color, self.t.card, 0.68)
                    },
                    if hover { self.t.fg } else { self.t.line },
                );
                if hover {
                    self.c.outline(b.inset(-2., -2.), 7., self.t.accent);
                }
                let bright =
                    ((color >> 16) * 299 + ((color >> 8) & 255) * 587 + (color & 255) * 114)
                        > 142000;
                self.c.text(
                    b,
                    &(i + 1).to_string(),
                    12,
                    1,
                    1,
                    if bright { 0x101010 } else { 0xffffff },
                );
            }
        }
    }
    fn macro_key(&mut self) {
        let s = self.s;
        let b = &s.bind;
        self.card("Macro Key");
        self.drop_row(
            "Action",
            "Runs when you press the monitor’s Macro Key while this app is in the tray.",
            options("gkey", GKEY),
            GKEY.iter().position(|&v| v == b.kind).unwrap_or(0),
            225.,
        );
        if b.kind == "Open an app" {
            self.plain(
                "Executable",
                &b.target,
                "Choose app…",
                Command("choose_app"),
                true,
            )
        } else if GKEY[1..7].contains(&b.kind.as_str()) {
            let targets = s.targets();
            let i = targets.iter().position(|v| v.0 == b.target);
            if targets.is_empty() {
                self.row(
                    match b.kind.as_str() {
                        "Monitor setting" => "Connect USB to choose a monitor setting",
                        "Named preset" => "Save a named preset first",
                        _ => "Save a window layout first",
                    },
                    "",
                    0.,
                );
            } else {
                self.drop_row(
                    &b.kind,
                    "",
                    options("target", targets.iter().map(|v| v.1.clone())),
                    i.unwrap_or(999),
                    240.,
                );
                if b.kind == "Monitor setting"
                    && let Some(&[lo, hi]) = DATA.limits.get(&b.target)
                {
                    let items = std::iter::once(if toggle(&b.target) {
                        "Toggle".into()
                    } else {
                        "Cycle values".into()
                    })
                    .chain(
                        (lo..=hi)
                            .filter(|&n| valid(&b.target, n))
                            .map(|n| value(&b.target, n)),
                    );
                    self.drop_row(
                        "Value",
                        "",
                        options("gvalue", items),
                        b.value
                            .filter(|n| valid(&b.target, *n))
                            .map_or(0, |n| (lo..=n).filter(|&v| valid(&b.target, v)).count()),
                        205.,
                    );
                }
                self.plain(
                    "Assignment",
                    "",
                    "Save action",
                    Command("save_action"),
                    i.is_some(),
                )
            }
        }
        self.end()
    }
    fn shortcuts(&mut self, tab: &str) {
        let s = self.s;
        let enabled = s.shortcuts_enabled();
        self.card(match tab {
            "Gaming" => "Game shortcuts",
            "Inputs & KVM" => "Input shortcuts",
            _ => "Keyboard shortcuts",
        });
        self.anchor("Enable keyboard shortcuts");
        let r = self.row(
            "Enable keyboard shortcuts",
            "Applies to all keyboard shortcuts. The Macro Key works separately.",
            94.,
        );
        self.toggle(
            r,
            "shortcuts_enabled",
            enabled,
            Command("shortcuts_enabled"),
            true,
        );
        for (i, &(group, a)) in ACTIONS.iter().enumerate() {
            if group != tab {
                continue;
            }
            self.anchor(a);
            let cap = s.prefs.data["Shortcuts"][a]["Caption"].as_str();
            let shortcut = if s.recording == Some(i) {
                "Press keys…"
            } else {
                cap.unwrap_or("Set shortcut")
            };
            let clear = self.button_width("Clear") + 8.;
            let available = self.w - 34. - 118.;
            let reserve = (self.button_width(shortcut) + clear).min(available);
            let r = self.row(
                a,
                if enabled && cap.is_some() && !s.registered[i] {
                    "This shortcut is already in use."
                } else {
                    ""
                },
                reserve,
            );
            let r = self.button(
                r,
                "Clear",
                Select("unregister", i),
                enabled && cap.is_some(),
            );
            self.button(
                R(r.right() - (reserve - clear), r.1, reserve - clear, r.3),
                shortcut,
                Select("record", i),
                enabled,
            );
        }
        self.end()
    }
}
