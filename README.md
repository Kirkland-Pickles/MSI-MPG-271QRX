# Open Gaming Control

This is a Windows app to control the **MSI MPG 271QRX QD-OLED** locally over USB. It uses Windows’ built-in HID driver.

## Getting started

1. Connect the monitor’s **USB upstream** port to your PC.
2. Run `OpenGamingControl.exe` on Windows x64. It’s a single executable and runs without Gaming Intelligence or Mystic Light installed.
3. Press **F5** to refresh the monitor or **Ctrl+F** to find a setting. Closing the window keeps shortcuts and linked presets running in the tray.

The app checks [GitHub Releases](https://github.com/Kirkland-Pickles/MSI-MPG-271QRX/releases) at startup. It doesn't download anything.

## What it controls

Picture modes, SDR and HDR settings, inputs, KVM, PIP/PBP, OLED Care, on-screen overlays, the Macro Key and all nine rear LEDs.

I also added window layouts, keyboard shortcuts and named presets. Go to **Saved settings → New preset** to capture your current settings. Choose **… → Link app** on a preset to apply it when that app comes into focus.

## Build or use the protocol

On Windows, install stable Rust for x64 and the Visual Studio C++ build tools with the Windows SDK.

```powershell
.\build.ps1
```

The script runs the tests and builds `target\release\OpenGamingControl.exe`. With the monitor connected, run this for a read-only hardware check.

```powershell
cargo test --locked read_device -- --ignored --nocapture
```

Sharing the protocol work so anyone can build their own monitor tool. Start with [USB transport](src/usb.rs), [the control map](catalog.json), [writes and readback](src/protocol.rs) and [RGB reports](src/lighting.rs).

## License - [Zero-Clause BSD](LICENSE).

Open Gaming Control is an independent project with no affiliation with MSI.

The monitor previews use an MSI product photo. The Zero-Clause BSD license covers the project code.
