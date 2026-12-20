use crate::usb::Transport;
use anyhow::{Result, ensure};
use windows_sys::Win32::{Foundation::HWND, UI::Controls::Dialogs::*};

pub const EFFECTS: &[(u8, &str)] = &[
    (0, "Off"),
    (1, "Static"),
    (2, "Breathing"),
    (3, "Flashing"),
    (5, "Lightning"),
    (7, "Meteor"),
    (8, "Water drop"),
    (21, "Color pulse"),
    (22, "Color shift"),
    (23, "Color wave"),
    (24, "Marquee"),
    (26, "Rainbow"),
    (31, "Random"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lights {
    pub effect: u8,
    pub colors: [u32; 9],
}

impl Lights {
    pub fn decode(p: &[u8; 168]) -> Result<Self> {
        ensure!(p[0] == 0x72, "Unexpected rear lighting report.");
        let colors = std::array::from_fn(|i| {
            let at = 95 + 3 * i;
            u32::from_be_bytes([0, p[at], p[at + 1], p[at + 2]])
        });
        Ok(Self {
            effect: p[12],
            colors,
        })
    }
    pub fn apply(self, t: &mut dyn Transport) -> Result<Self> {
        ensure!(
            EFFECTS.iter().any(|e| e.0 == self.effect),
            "Choose a supported effect."
        );
        t.check()?;
        let mut p = t.read_led()?;
        let old = Self::decode(&p)?;
        if old == self {
            return Ok(old);
        }
        p[12] = self.effect;
        let marquee = self.effect == 24;
        p[2] = if marquee { 255 } else { 0 };
        p[13] = p[2];
        p[21] = if marquee { 128 } else { 0 };
        for (rgb, value) in p[95..122]
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(self.colors)
        {
            rgb.copy_from_slice(&value.to_be_bytes()[1..]);
        }
        p[167] = 1;
        t.write_led(&mut p)?;
        t.wait(120);
        let saved = Self::decode(&t.read_led()?)?;
        ensure!(
            saved == self,
            "The monitor did not confirm the selected lighting. Refresh and check Mystic Light."
        );
        Ok(saved)
    }
    pub fn pick(&mut self, hwnd: HWND, i: usize) -> Result<()> {
        ensure!(i <= 9, "Unknown LED.");
        let swap = |c: u32| c.swap_bytes() >> 8;
        let mut palette = [0xffffff; 16];
        for (dst, src) in palette.iter_mut().zip(self.colors) {
            *dst = swap(src);
        }
        let mut dialog = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as _,
            hwndOwner: hwnd,
            rgbResult: swap(self.colors[i % 9]),
            lpCustColors: palette.as_mut_ptr(),
            Flags: CC_FULLOPEN | CC_RGBINIT | CC_ANYCOLOR,
            ..Default::default()
        };
        if unsafe { ChooseColorW(&mut dialog) } != 0 {
            let color = swap(dialog.rgbResult);
            if i == 9 {
                self.colors.fill(color)
            } else {
                self.colors[i] = color
            }
            self.effect = 1;
        }
        Ok(())
    }
}
