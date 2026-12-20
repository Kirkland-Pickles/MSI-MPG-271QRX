use crate::{
    catalog::*,
    desktop::*,
    paint::*,
    state::*,
    view::{Act::*, *},
};
impl View<'_> {
    fn profile_row(&mut self, g: &str, label: &str, sub: &str) -> R {
        self.anchor(label);
        let height = self.row_height(label, sub, self.w - 65., 124.).max(62.);
        let b = R(self.x, self.y, self.w, height);
        self.panel_row(b);
        self.c
            .icon(R(b.0 + 12., b.1, 24., height), g, 16, self.t.muted);
        let r = R(b.0 + 48., b.1, b.2 - 65., height);
        self.labels(r, label, sub, 124.);
        self.y += height;
        r
    }
    fn editor(&mut self, k: &str) {
        if self.u.anchor == "Name editor" {
            if self.y < self.clip.1 + 62. {
                self.u.jump = Some(self.u.scroll + self.y - self.clip.1 - 70.);
            } else if self.y + 64. > self.clip.bottom() {
                self.u.jump = Some(self.u.scroll + self.y + 64. - self.clip.bottom());
            }
        }
        let r = self.space(55.);
        let b = self.button(r, "Cancel", Command("cancel"), true);
        let b = self.button(
            b,
            "Save",
            Command("save"),
            !self.u.get("name").trim().is_empty()
                && (self.s.editor.as_deref() != Some("")
                    || (self.s.online && !self.s.busy() && !self.s.capturing())),
        );
        self.c.text(R(r.0, r.1, 97., r.3), k, 14, 0, 0, self.t.fg);
        let w = (b.2 - 100.).clamp(48., 300.);
        self.entry(
            R(
                b.0 + 100. + ((b.2 - 100. - w) / 2.).max(0.),
                b.1 + 11.,
                w,
                32.,
            ),
            "name",
            "",
            "",
        )
    }
    pub fn saved_page(&mut self) {
        let s = self.s;
        let t = self.t;
        let f = &s.files;
        self.section("Named presets");
        if !s.activity.is_empty() {
            self.c.text(
                R(self.x, self.y, self.w, 28.),
                &s.activity,
                12,
                0,
                0,
                t.muted,
            );
            self.y += 30.
        }
        let r = self.profile_row(
            "\u{e74e}",
            "Save current settings",
            if s.online {
                "Save the current picture mode, color and gaming settings."
            } else {
                "Connect the monitor over USB to capture its settings."
            },
        );
        if s.editor.as_deref() == Some("") {
            self.editor("Preset name")
        } else {
            self.button(
                r,
                "New preset…",
                Command("new"),
                s.online && !s.busy() && !s.capturing(),
            );
        }
        self.y += 4.;
        let lib = &s.library.data;
        let mut items: Vec<_> = lib.presets.iter().collect();
        items.sort_by_key(|p| p.name.to_lowercase());
        for p in items {
            let id = &p.id;
            let links: Vec<_> = lib
                .preset_links
                .iter()
                .filter(|(_, v)| v == &id)
                .map(|(k, _)| k)
                .collect();
            let signal = match expected(&p.profile) {
                Some(true) => "HDR",
                Some(false) => "SDR",
                None => "Saved settings",
            };
            let sub = format!(
                "{signal} · {}",
                match links.len() {
                    0 => "No linked apps".to_owned(),
                    1 => "1 linked app".into(),
                    n => format!("{n} linked apps"),
                }
            );
            let r = self.profile_row("\u{e8b7}", &p.name, &sub);
            let b = R(r.right() - 32., r.1 + (r.3 - 32.) * 0.5, 32., 32.);
            let mut list = vec![("Rename…", "rename"), ("Link app…", "link")];
            if !links.is_empty() {
                list.push((
                    if s.manage == *id {
                        "Hide linked apps"
                    } else {
                        "Manage linked apps"
                    },
                    "manage",
                ))
            }
            if s.online && !s.busy() && !s.capturing() {
                list.push(("Update from monitor", "capture"))
            }
            list.push(("Delete preset…", "delete"));
            self.icon(
                b,
                "\u{e712}",
                Menu(
                    list.into_iter()
                        .map(|(n, a)| (n.into(), Preset(a, id.clone())))
                        .collect(),
                    999,
                ),
                "More options",
            );
            self.button(
                R(r.0, r.1, r.2 - 38., r.3),
                "Apply",
                Preset("apply", id.clone()),
                s.compatible(&p.profile) && !s.busy(),
            );
            if s.editor.as_ref() == Some(id) {
                self.editor("Preset name")
            }
            if s.manage == *id {
                for path in links {
                    self.plain(file_name(path), path, "Unlink", Unlink(path.clone()), true)
                }
            }
            self.y += 4.
        }
        self.y += 15.;
        self.section("Profile files");
        let r = self.profile_row(
            "\u{e896}",
            "Export picture profiles",
            "Choose the picture modes to include in one file.",
        );
        self.button(r, "Export…", Command("export"), s.online && !s.busy());
        self.y += 4.;
        let r = self.profile_row(
            "\u{e8e5}",
            "Import picture profiles",
            "Open a profile file and choose which picture mode to restore.",
        );
        self.button(r, "Import…", Command("import"), true);
        self.end();
        if !f.exports.is_empty() {
            self.card("Choose profiles to export");
            let all = f.exports.iter().all(|(_, v, c)| *v == "Unreadable" || *c);
            let r = self.row(
                "All profiles",
                "Include the current picture and previously used modes.",
                32.,
            );
            self.check(
                R(r.right() - 24., r.1, 28., r.3),
                "",
                all,
                Command("all"),
                true,
            );
            for (idx, (p, origin, yes)) in f.exports.iter().enumerate() {
                let name = title(&serde_json::to_value(p).unwrap_or_default());
                let r = self.row(&name, origin, 32.);
                self.check(
                    R(r.right() - 24., r.1, 28., r.3),
                    "",
                    *yes,
                    Select("export", idx),
                    true,
                );
            }
            let n = f.exports.iter().filter(|v| v.2).count();
            let b = self.row(&format!("{n} selected"), "", 180.);
            let b = self.button(b, "Export…", Command("save_file"), n > 0);
            self.button(b, "Cancel", Command("cancel_file"), true);
            self.end()
        }
        if let Some(v) = f.imports.get(f.index) {
            self.card("Review profile");
            let Some(map) = v.get("settings").unwrap_or(v).as_object() else {
                return;
            };
            let summary = if !s.online {
                "Connect the monitor over USB to restore this profile.".into()
            } else if s.compatible(v) {
                format!("{} saved values", map.len())
            } else {
                format!(
                    "Switch the display to {} to apply this profile.",
                    if expected(v) == Some(true) {
                        "HDR"
                    } else {
                        "SDR"
                    }
                )
            };
            if f.imports.len() > 1 {
                self.drop_row(
                    "Picture profile",
                    &summary,
                    options("import", f.imports.iter().map(title)),
                    f.index,
                    240.,
                )
            } else {
                self.row(&title(v), &summary, 0.);
            }
            let changes: Vec<_> = map
                .iter()
                .filter_map(|(k, n)| {
                    let number = n.as_i64()? as i32;
                    (s.current(k) != Some(number)).then_some((k, number))
                })
                .collect();
            if s.online && !changes.is_empty() {
                self.end();
                self.card("Settings in this profile");
                if s.review {
                    for (k, n) in changes {
                        let before = s
                            .current(k)
                            .map_or_else(|| "Unavailable".to_string(), |v| value(k, v));
                        let diff = format!("{before}  →  {}", value(k, n));
                        let b = self.row(label(k), "", self.c.width(&diff, 14, 0));
                        self.c.text(b, &diff, 14, 0, 2, t.accent)
                    }
                }
            }
            let b = self.space(52.);
            let b = self.button(
                b,
                "Apply profile",
                Command("restore"),
                s.compatible(v) && !s.busy(),
            );
            self.button(b, "Cancel", Command("cancel_file"), true);
        }
    }
    fn zones(&mut self, i: usize, b: R, tile: bool) {
        let t = self.t;
        let ws = &self.s.workspace;
        for (idx, &[x, y, w, h]) in LAYOUTS[i].zones.iter().enumerate() {
            let x1 = (b.0 + b.2 * x as f32).round();
            let y1 = (b.1 + b.3 * y as f32).round();
            let x2 = (b.0 + b.2 * (x + w) as f32).round();
            let y2 = (b.1 + b.3 * (y + h) as f32).round();
            let r = R(x1, y1, x2 - x1, y2 - y1)
                .inset(if tile { 0.5 } else { 1. }, if tile { 0.5 } else { 1. });
            let hot = !tile && self.hit(r, Select("zone", idx));
            let active = !tile && idx == ws.zone;
            self.c.frame(
                r,
                if tile { 2. } else { 6. },
                if active {
                    blend(t.card, t.accent, 0.17)
                } else if hot {
                    t.fill
                } else {
                    blend(t.card, t.fg, 0.057)
                },
                if active { t.accent } else { t.muted },
            );
            let name = if !tile && ws.assigned[idx].id != 0 {
                ws.assigned[idx].title.clone()
            } else {
                (idx + 1).to_string()
            };
            self.c.text(
                r.inset(if tile { 0. } else { 5. }, 0.),
                &name,
                if tile { 9 } else { 14 },
                1,
                1,
                t.fg,
            )
        }
    }
    pub fn windows_page(&mut self) {
        let s = self.s;
        let ws = &s.workspace;
        let t = self.t;
        self.card("Window layouts");
        let screens = ws.screens.iter().enumerate().map(|(i, d)| {
            if d.msi {
                "MSI MPG 271QRX QD-OLED".to_string()
            } else {
                format!(
                    "Display {} · {} × {}",
                    i + 1,
                    d.bounds[2] - d.bounds[0],
                    d.bounds[3] - d.bounds[1]
                )
            }
        });
        self.drop_row(
            "Target display",
            "",
            options("display", screens),
            ws.target,
            280.,
        );
        if !s.layouts.data.is_empty() {
            let names = s.layouts.data.keys();
            let selected = names.clone().position(|p| *p == ws.selected);
            let buttons = self.button_width("Delete…") + self.button_width("Load") + 16.;
            let width = (self.w - 34. - buttons - 122.).clamp(96., 210.);
            let r = self.row("Saved layouts", "", buttons + width);
            let b = self.button(r, "Delete…", Command("delete_layout"), selected.is_some());
            let b = self.button(b, "Load", Command("load_layout"), selected.is_some());
            self.combo(
                b,
                width,
                options("layout", names),
                selected.unwrap_or(999),
                true,
            )
        }
        let n = if self.w >= 654. {
            6
        } else if self.w >= 416. {
            4
        } else {
            3
        };
        let tiles = self.space(14. + (12 / n) as f32 * 80.);
        for i in 0..12 {
            let w = tiles.2 / n as f32;
            let r = R(
                tiles.0 + (i % n) as f32 * w + 2.,
                tiles.1 + 9. + (i / n) as f32 * 80.,
                w - 5.,
                74.,
            );
            let hot = self.hit(r, Select("shape", i));
            self.c.frame(
                r,
                5.,
                if hot || i == ws.shape {
                    t.fill
                } else {
                    t.input
                },
                if i == ws.shape { t.accent } else { t.line },
            );
            self.zones(i, R(r.0 + (r.2 - 64.) / 2., r.1 + 7., 64., 36.), true);
            self.c.text(
                R(r.0, r.bottom() - 28., r.2, 23.),
                &LAYOUTS[i].name,
                11,
                0,
                1,
                t.fg,
            )
        }
        let w = (self.w - 38.).min(450.);
        let r = self.space(w * 0.786 + 18.);
        if let Some(screen) = ws.screens.get(ws.target) {
            let frame = if screen.msi {
                self.c.monitor(r.0 + (r.2 - w) * 0.5, r.1 + 10., w)
            } else {
                let aspect = (screen.bounds[2] - screen.bounds[0]) as f32
                    / (screen.bounds[3] - screen.bounds[1]).max(1) as f32;
                let h = (w / aspect).min(r.3 - 36.);
                let boxr = R(r.0 + (r.2 - h * aspect) * 0.5, r.1 + 10., h * aspect, h);
                self.c.frame(boxr, 5., t.bg, t.rail);
                self.c.block(
                    R(boxr.0 + boxr.2 / 2. - 40., boxr.bottom() + 6., 80., 5.),
                    2.,
                    t.rail,
                );
                boxr.inset(3., 3.)
            };
            self.c.tint(frame, 0x141619, 0.78);
            self.zones(ws.shape, frame, false)
        } else {
            self.c
                .text(r, "Choose a target display.", 14, 0, 1, t.muted)
        }
        let mut choices = vec![("No window selected".into(), Select("window", 0))];
        let mut sel = 0;
        for (i, w) in ws.open.iter().enumerate() {
            if w.id == ws.assigned[ws.zone].id {
                sel = choices.len()
            } else if ws.assigned.iter().any(|a| a.id == w.id) {
                continue;
            }
            choices.push((w.title.clone(), Select("window", i + 1)))
        }
        self.drop_row(
            &format!("Zone {}", ws.zone + 1),
            "",
            choices,
            sel,
            self.w - 140.,
        );
        let assigned = ws.assigned.iter().any(|w| w.id != 0);
        let ready = assigned && ws.target < ws.screens.len();
        let actions = [
            ("Apply layout", "place", ready),
            ("Save layout…", "save_layout", ready),
            ("Clear assignments", "clear_windows", assigned),
            ("Refresh windows", "windows", true),
            (
                "Fill empty zones",
                "fill",
                ws.target < ws.screens.len() && ws.assigned.iter().any(|w| w.id == 0),
            ),
        ];
        let mut rows = actions.map(|_| 0);
        let mut row = 0;
        let width = self.w - 34.;
        let mut remaining = width;
        for ((label, _, _), index) in actions.iter().zip(&mut rows) {
            let w = self.button_width(label);
            if remaining < w {
                remaining = width;
                row += 1;
            }
            *index = row;
            remaining -= w + 8.;
        }
        let b = self.space(63. + row as f32 * 48.);
        let mut end = R(b.0, b.1, b.2, 57.);
        let pending = s
            .pending
            .iter()
            .any(|j| matches!(j, crate::engine::Job::Layout(_)));
        for ((label, cmd, on), index) in actions.into_iter().zip(rows) {
            let y = b.1 + index as f32 * 48.;
            if y != end.1 {
                end = R(b.0, y, b.2, 57.);
            }
            end = self.button(end, label, Command(cmd), on && !pending);
        }
        if s.editor.as_deref() == Some("layout") {
            self.editor("Layout name")
        }
        if !ws.feedback.is_empty() {
            let r = self.space(22. + ws.feedback.lines().count() as f32 * 22.);
            self.c.text(r, &ws.feedback, 13, 0, 3, t.muted)
        }
        self.end();
        self.card("Display and projection");
        self.plain(
            "Windows display settings",
            "",
            "Open",
            Command("display_settings"),
            true,
        );
        let r = self.row("Projection mode", "", 265.);
        let b = self.button(r, "Apply", Command("project"), ws.projection.is_some());
        self.combo(
            b,
            177.,
            options(
                "project",
                [
                    "PC screen only",
                    "Duplicate",
                    "Extend",
                    "Second screen only",
                ],
            ),
            ws.projection.unwrap_or(999),
            true,
        );
        self.end()
    }
}
