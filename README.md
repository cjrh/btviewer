# BT Viewer

BT Viewer is a Linux Bluetooth manager. It reads controllers and devices directly from BlueZ, the service behind `bluetoothctl`. It refreshes every four seconds and after actions. Pairings, trust, connections, and audio settings all live in the system services.

<p align="center">
  <img src="sshot.png" alt="BT Viewer scanning for Bluetooth devices, with connected, paired, and nearby devices listed" width="560">
</p>

## Build and run

Download the x86-64 AppImage and make it executable before running it. [GitHub Releases](https://github.com/cjrh/btviewer/releases/latest)

Install Git, a C compiler and linker, and Rust 1.90 or later. The app runs in a Wayland or X11 desktop session with a wgpu-compatible graphics driver. The first build fetches its Rust dependencies, including the pinned iced-themer revision.

| Distribution | Install Bluetooth and audio tools |
| --- | --- |
| Linux Mint, Ubuntu, Debian | `sudo apt install bluez pulseaudio-utils` |
| Fedora | `sudo dnf install bluez pulseaudio-utils` |

Run from a terminal in your desktop session as your regular user.

```sh
cargo run --locked
```

## System tray

On desktops with a system tray, closing the window keeps BT Viewer running. Use **Open BT Viewer** to bring the window back or **Quit** to exit. Closing the window exits the app when the desktop has no tray host.

Linux Mint Cinnamon and Fedora KDE Plasma provide tray support through their panels. On Fedora Workstation with GNOME, install `gnome-shell-extension-appindicator` and enable **AppIndicator and KStatusNotifierItem Support** in the Extensions app. [Fedora package](https://packages.fedoraproject.org/pkgs/gnome-shell-extension-appindicator/gnome-shell-extension-appindicator/)

## Build an AppImage

Install `just`, Zig, `curl`, `file`, `binutils`, `desktop-file-utils`, and the `cargo-zigbuild` Cargo subcommand. Put the standalone `appimagetool` executable on your `PATH`. The recipe builds for the current Linux architecture on x86-64 and AArch64. [cargo-zigbuild installation](https://github.com/rust-cross/cargo-zigbuild#installation) · [appimagetool downloads](https://github.com/AppImage/appimagetool/releases)

```sh
cargo install --locked cargo-zigbuild
just appimage
```

The output is `target/appimage/BT-Viewer-<arch>.AppImage`. The recipe targets glibc 2.28, checks the executable's glibc requirements, and uses the statically linked AppImage runtime. The first build downloads and caches that runtime. The running app uses the host's graphics stack, BlueZ service, and `pactl` for audio profiles. [AppImage runtime](https://github.com/AppImage/type2-runtime)

Run the file directly. If FUSE is unavailable, run it with `--appimage-extract-and-run`.

## Publish a release

Install `cargo-release` with `cargo install --locked cargo-release`. From a clean, up-to-date `main`, preview the next version with `cargo release patch`, then run `cargo release patch --execute` to commit the bump and push the tag. Use `minor` or `major` for a larger bump. GitHub Actions builds the x86-64 AppImage from the tag and attaches it to the release after the startup check passes.

## Manage devices

- **Bluetooth on/off** changes the selected controller’s power. If you have several controllers, choose one from the controller menu.
- **Scan for devices** starts discovery on that controller. Put the other device into pairing mode, then choose **Pair** and follow any code prompt. Use **Connect** and **Trust** separately as needed. **Remove** forgets the pairing in BlueZ.
- **Audio profile** shows the choices reported by PulseAudio or PipeWire’s PulseAudio service. For most headphones, A2DP gives higher-quality stereo playback. A headset profile such as HFP or HSP enables the microphone, usually with lower playback quality. Choose a playback-only profile for music or a profile with a microphone for calls, where those options are available. The desktop audio session can switch profiles itself, and the displayed selection follows it.

To compare the display with the terminal, run `bluetoothctl show`, `bluetoothctl devices`, `bluetoothctl devices Paired`, and `bluetoothctl devices Connected`. For audio, run `pactl --format=json list cards`.

## License

BT Viewer is licensed under the GNU General Public License, version 3 only. [Full license text](LICENSE)
