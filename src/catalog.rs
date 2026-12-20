use crate::protocol::*;
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};
#[derive(Deserialize)]
pub struct Catalog {
    pub pages: Vec<Page>,
    pub limits: BTreeMap<String, [i32; 2]>,
    pub queries: Routes,
    pub labels: Routes,
    pub choices: BTreeMap<String, Vec<String>>,
    pub help: Routes,
    pub icons: Routes,
}
#[derive(Deserialize)]
pub struct Page {
    pub name: String,
    pub hint: String,
    pub icon: String,
    pub sections: Vec<Section>,
}
#[derive(Deserialize)]
pub struct Section {
    pub name: String,
    pub tab: String,
    pub keys: Vec<String>,
}
pub static DATA: LazyLock<Catalog> = LazyLock::new(|| parse(include_str!("../catalog.json")));
pub const GROUPS: [(&str, &str, &[usize]); 3] = [
    ("Display", "\u{e7f8}", &[0, 4, 3, 5]),
    ("Connections", "\u{e88e}", &[1, 2]),
    ("Controls & Windows", "\u{e765}", &[7, 8]),
];
pub fn label(k: &str) -> &str {
    DATA.labels.get(k).map_or(k, String::as_str)
}
pub fn toggle(k: &str) -> bool {
    DATA.limits.get(k) == Some(&[0, 1]) && !DATA.choices.contains_key(k)
}
pub fn value(k: &str, n: i32) -> String {
    if let Some(s) = DATA.choices.get(k).and_then(|a| a.get(n as usize)) {
        return s.clone();
    }
    if k.ends_with("ReducingLevel") {
        return format!("Level {}", n + 1);
    }
    if toggle(k) {
        return if n == 0 { "Off" } else { "On" }.into();
    }
    let suffix = match k {
        "RGBBrightness" | "Contrast" | "Brightness" => "%",
        "OSDTimeOut" => " s",
        "RefreshRateHz" => " Hz",
        _ => "",
    };
    format!("{n}{suffix}")
}
pub fn why(s: &Snapshot, k: &str) -> String {
    s.reason(k).unwrap_or_default().into()
}
pub struct Hit {
    pub title: String,
    pub page: usize,
    pub tab: String,
    pub anchor: String,
    text: String,
}
pub static INDEX: LazyLock<Vec<Hit>> = LazyLock::new(|| {
    let mut v = vec![];
    let mut add = |i: usize, title: &str, tab: &str, anchor: &str, extra: &str| {
        v.push(Hit {
            title: title.into(),
            page: i,
            tab: tab.into(),
            anchor: anchor.into(),
            text: format!("{title} {extra}").to_lowercase(),
        })
    };
    for (i, p) in DATA.pages.iter().enumerate() {
        add(i, &p.name, "", "", "");
        for s in &p.sections {
            add(i, &s.name, &s.tab, &s.name, "");
            for k in &s.keys {
                add(i, label(k), &s.tab, label(k), &format!("{} {k}", s.name))
            }
        }
    }
    for k in [GAME, PRO] {
        add(
            0,
            label(k),
            "Picture",
            "Picture mode",
            &format!("picture mode {}", DATA.choices[k].join(" ")),
        )
    }
    add(
        5,
        "Custom countdown",
        "Overlays",
        "Timer",
        "duration minutes seconds alarm clock",
    );
    add(
        4,
        "Crosshair position",
        "",
        "Smart Crosshair",
        "coordinates",
    );
    add(
        3,
        "Panel Protect",
        "Panel care",
        "Panel protection",
        "maintenance",
    );
    add(
        0,
        "Windows HDR",
        "Picture",
        "Windows HDR",
        "high dynamic range SDR signal",
    );
    add(
        6,
        "Lighting effect",
        "",
        "Mystic Light",
        "LED RGB static rainbow color breathing",
    );
    add(6, "Rear LEDs", "", "Mystic Light", "LED zones colors");
    add(
        5,
        "Overlays",
        "Overlays",
        "Refresh rate counter",
        "OSD refresh rate timer",
    );
    add(
        5,
        "Restore defaults",
        "Menu & controls",
        "Navi Key",
        "joystick reset",
    );
    add(
        9,
        "New preset",
        "",
        "Save current settings",
        "snapshot save named preset",
    );
    add(
        9,
        "Link an app",
        "",
        "Save current settings",
        "app linked presets",
    );
    for (i, t, a) in [
        (6, "Launch on startup", ""),
        (6, "Factory reset", "reset to defaults"),
        (8, "Window layouts", "arrange windows zones"),
        (9, "Export picture profiles", ""),
        (9, "Import picture profiles", ""),
    ] {
        add(i, t, "", t, a)
    }
    add(
        7,
        "Enable keyboard shortcuts",
        "Display",
        "Enable keyboard shortcuts",
        "disable pause global hotkeys",
    );
    for &(tab, title) in crate::desktop::ACTIONS {
        add(7, title, tab, title, "shortcut hotkey");
    }
    for t in [
        "Target display",
        "Saved layouts",
        "Windows display settings",
        "Projection mode",
    ] {
        add(8, t, "", t, "")
    }
    v
});
pub fn search(s: &str) -> Vec<usize> {
    let term = s.trim().to_lowercase();
    if term.is_empty() {
        return vec![];
    }
    let mut v: Vec<_> = INDEX
        .iter()
        .enumerate()
        .filter(|(_, h)| term.split_whitespace().all(|w| h.text.contains(w)))
        .map(|(i, _)| i)
        .collect();
    v.sort_by_key(|&i| {
        (
            !INDEX[i].title.to_lowercase().starts_with(&term),
            INDEX[i].title.len(),
        )
    });
    v.truncate(16);
    v
}
