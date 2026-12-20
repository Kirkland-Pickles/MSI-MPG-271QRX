use crate::catalog::label;
use crate::{protocol::*, usb::Transport};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
#[cfg(test)]
pub fn root() -> PathBuf {
    thread_local! {
        static DIR: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("fixtures")
            .join(uuid::Uuid::new_v4().to_string());
    }
    DIR.with(Clone::clone)
}
#[cfg(not(test))]
pub fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA")).join("OpenGamingControl")
}
pub fn read<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    Ok(serde_json::from_str(
        fs::read_to_string(p)?.trim_start_matches('\u{feff}'),
    )?)
}
pub fn save<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    save_bytes(p, &serde_json::to_vec_pretty(v)?)
}
pub fn save_bytes(p: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(p.parent().context("Invalid save path")?)?;
    let temp = p.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = fs::write(&temp, bytes).and_then(|_| fs::rename(&temp, p)) {
        let _ = fs::remove_file(temp);
        return Err(e.into());
    }
    Ok(())
}
pub fn picture_modes(hdr: Option<bool>) -> impl Iterator<Item = (&'static str, i32)> {
    std::iter::once((GAME, 5))
        .chain((0..=4).map(|n| (GAME, n)))
        .chain(
            (1..=7)
                .filter(move |n| hdr != Some(true) || !(4..=6).contains(n))
                .map(|n| (PRO, n)),
        )
}
const ORDER: &[&str] = &[
    "EyeCare",
    "ColorTemperature",
    "ColorR",
    "ColorG",
    "ColorB",
    "AI_Vision",
    "Nightvision",
    "Brightness",
    "Contrast",
    "Sharpness",
    "ContrastEnhance",
    "Gamma",
    "Hue",
    "Saturation",
    "HueR",
    "HueG",
    "HueB",
    "HueC",
    "HueM",
    "HueY",
    "SaturationR",
    "SaturationG",
    "SaturationB",
    "SaturationC",
    "SaturationM",
    "SaturationY",
    "DisplayHDR",
    "Crosshair",
    "SmartCrosshairColor",
    "FPSCounter",
    "FPSCounterLoc",
];
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub format: String,
    pub signal: i32,
    pub mode: Values,
    pub settings: Values,
}
impl Profile {
    pub fn parts(&self) -> Result<(&str, i32)> {
        ensure!(
            self.format == "mpg271qrx-v1" && self.mode.len() == 1 && matches!(self.signal, 0 | 1),
            "Expected one MPG 271QRX picture profile."
        );
        let (f, &n) = self.mode.first_key_value().unwrap();
        ensure!(
            matches!(f.as_str(), GAME | PRO) && valid(f, n),
            "Unsupported picture mode."
        );
        ensure!(
            picture_modes(Some(self.signal == 1)).any(|v| v == (f.as_str(), n)),
            "The picture mode is unavailable for this signal."
        );
        validate(&self.settings)?;
        let mut s = Snapshot {
            hdr: Some(self.signal == 1),
            active: Some(if f == GAME { GAME } else { PRO }),
            values: self.settings.clone(),
            ..Default::default()
        };
        s.values.extend(self.mode.clone());
        for k in self.settings.keys() {
            ensure!(
                ORDER.contains(&k.as_str()),
                "Unsupported profile setting {}.",
                label(k)
            );
            if s.color_restriction(k).is_some() {
                continue;
            }
            if k != "DisplayHDR" {
                ensure_available(&s, k)?;
            } else {
                ensure!(self.signal == 1, "DisplayHDR requires HDR.");
            }
        }
        Ok((f, n))
    }
    pub fn capture(s: &Snapshot) -> Result<Self> {
        let f = s.field()?;
        let n = *s.values.get(f).context("Missing picture mode.")?;
        let mut settings = Values::new();
        for &k in ORDER {
            if s.color_restriction(k).is_some() {
                continue;
            }
            if !s.values.contains_key(k)
                && (channel(k).is_some() || matches!(k, "Hue" | "Saturation" | "Gamma"))
            {
                continue;
            }
            let &v = s
                .values
                .get(k)
                .with_context(|| format!("Missing {}. Refresh before saving.", label(k)))?;
            ensure!(valid(k, v), "Unsupported {} value ({v}).", label(k));
            if s.available(k) {
                settings.insert(k.into(), v);
            }
        }
        let p = Self {
            format: "mpg271qrx-v1".into(),
            signal: i32::from(s.hdr.context("Missing signal.")?),
            mode: one(f, n),
            settings,
        };
        p.parts()?;
        Ok(p)
    }
    fn path(&self) -> Result<PathBuf> {
        let (k, n) = self.parts()?;
        Ok(file(k, n, self.signal))
    }
}
pub fn archive_modes(dir: &Path) -> Result<()> {
    let modes = dir.join("modes");
    if modes.try_exists()? {
        fs::rename(
            modes,
            dir.join(format!("before-reset-{}", uuid::Uuid::new_v4())),
        )
        .context("Reset sent. Could not archive the previous picture modes.")?;
    }
    Ok(())
}
fn file(k: &str, n: i32, signal: i32) -> PathBuf {
    root().join("modes").join(format!("{signal}-{k}-{n}.json"))
}
fn cached(f: &str, n: i32, signal: i32) -> Result<Option<Profile>> {
    let path = file(f, n, signal);
    if !path.try_exists()? {
        return Ok(None);
    }
    let p: Profile = read(&path)?;
    ensure!(
        p.parts()? == (f, n) && p.signal == signal,
        "Saved picture mode does not match its file."
    );
    Ok(Some(p))
}
pub fn export(s: &Snapshot) -> Result<Vec<(Profile, &'static str)>> {
    let current = Profile::capture(s)?;
    let mut list = vec![];
    for signal in 0..=1 {
        for (f, n) in picture_modes(Some(signal == 1)) {
            if current.parts()? == (f, n) && current.signal == signal {
                continue;
            }
            if let Some(p) = cached(f, n, signal)? {
                list.push((p, "Saved"))
            }
        }
    }
    list.insert(0, (current, "Current"));
    Ok(list)
}
pub fn collection(v: Value) -> Result<Vec<Value>> {
    let list = if v["format"] == "qrx-profiles-v1" {
        v["profiles"]
            .as_array()
            .context("Missing profiles.")?
            .clone()
    } else {
        vec![v]
    };
    ensure!(!list.is_empty(), "No picture profiles.");
    let mut seen = std::collections::BTreeSet::new();
    for v in &list {
        let p: Profile = serde_json::from_value(v.clone())?;
        p.parts()?;
        ensure!(seen.insert((p.mode, p.signal)), "Duplicate picture mode.")
    }
    Ok(list)
}
pub fn switch(
    t: &mut dyn Transport,
    k: &str,
    n: i32,
    profile: Option<&Profile>,
) -> Result<Snapshot> {
    ensure!(
        matches!(k, GAME | PRO) && valid(k, n),
        "Unknown picture mode."
    );
    if let Some(p) = profile {
        ensure!(p.parts()? == (k, n), "Picture mode mismatch.")
    }
    let mut s = read_all(t)?;
    if s.active.is_none() {
        t.reconnect()?;
        s = read_all(t)?;
    }
    ensure!(
        picture_modes(s.hdr).any(|v| v == (k, n)),
        "Switch to SDR to use this picture mode."
    );
    let signal = i32::from(s.hdr.context("Missing signal.")?);
    let changed = s.active != Some(k) || s.values.get(k) != Some(&n);
    let target = match profile {
        Some(p) => {
            ensure!(
                p.signal == signal,
                "Switch to the preset’s HDR or SDR signal first."
            );
            Some(p.clone())
        }
        None if changed => cached(k, n, signal)?,
        None => None,
    };
    if changed {
        if let Some(family) = s.active
            && picture_modes(s.hdr).any(|slot| slot == (family, s.values[family]))
        {
            let old = Profile::capture(&s)?;
            save(&old.path()?, &old)?;
        }
        write(t, k, n)?;
        s = read_all(t)?;
    }
    if let Some(mut p) = target {
        let check_mode = |s: &Snapshot| -> Result<()> {
            ensure!(
                s.field()? == k && s.values.get(k) == Some(&n) && s.hdr == Some(p.signal == 1),
                "The picture mode or signal changed during restore."
            );
            Ok(())
        };
        check_mode(&s)?;
        p.settings
            .retain(|key, _| s.color_restriction(key).is_none());
        for &key in ORDER {
            if let Some(&v) = p.settings.get(key)
                && s.values.get(key) != Some(&v)
            {
                ensure_available(&s, key)?;
                if let Some(snapshot) = write(t, key, v)? {
                    check_mode(&snapshot)?;
                    s = snapshot;
                } else {
                    s.values.insert(key.into(), v);
                }
            }
        }
        s = read_all(t)?;
        check_mode(&s)?;
        for (key, v) in p.settings {
            ensure!(
                s.values.get(&key) == Some(&v),
                "The monitor did not keep {}.",
                label(&key)
            );
        }
    }
    Ok(s)
}
pub fn import_file(path: &Path) -> Result<Vec<Value>> {
    use serde::de::{Error, MapAccess, SeqAccess, Visitor};
    struct Strict(Value);
    struct ReadProfile;
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            d.deserialize_any(ReadProfile)
        }
    }
    impl<'de> Visitor<'de> for ReadProfile {
        type Value = Strict;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("profile, integer or text")
        }
        fn visit_str<E: Error>(self, s: &str) -> std::result::Result<Strict, E> {
            Ok(Strict(Value::from(s)))
        }
        fn visit_u64<E: Error>(self, n: u64) -> std::result::Result<Strict, E> {
            Ok(Strict(Value::from(n)))
        }
        fn visit_i64<E: Error>(self, n: i64) -> std::result::Result<Strict, E> {
            Ok(Strict(Value::from(n)))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Strict, A::Error> {
            let mut values = Vec::new();
            while let Some(Strict(v)) = seq.next_element()? {
                values.push(v)
            }
            Ok(Strict(Value::Array(values)))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Strict, A::Error> {
            let mut values = serde_json::Map::new();
            while let Some((k, Strict(v))) = map.next_entry::<String, Strict>()? {
                if values.contains_key(&k) {
                    return Err(A::Error::custom(format!("Duplicate setting: {k}")));
                }
                values.insert(k, v);
            }
            Ok(Strict(Value::Object(values)))
        }
    }
    ensure!(
        fs::metadata(path)?.len() <= 16 * 1024 * 1024,
        "Profile file is too large."
    );
    collection(read::<Strict>(path)?.0)
}
