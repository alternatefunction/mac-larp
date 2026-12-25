# <img src="assets/maclarp.png" width="36" align="absmiddle" alt=""> mac larp

this is entirely vibecoded, since this is something im doing for my own use and for fun. please dont come after me for this thanks.

![A desktop with the menu bar and the dock of mac larp](assets/screenshot.webp)

A macOS-style menu bar, dock, Start menu, window switcher and search for Windows 11.

mac larp replaces the Windows taskbar while it runs. Everything is drawn as live glass over whatever is on your screen, at the refresh rate of your display. Quit it, and Windows looks the way it did before.

## Install

1. Download `mac-larp-setup-0.7.0.exe` from the latest release.
2. Run it and press **Install**.

It installs for your user only and needs no administrator rights. The installer isn't signed, so Windows may warn about an unknown publisher: choose **More info**, then **Run anyway**.

You need Windows 11 on a 64-bit PC with a DirectX 12 graphics card.

To **update**, run the newer installer; your settings stay. To **remove** it, use Windows Settings > Apps > Installed apps. The uninstaller asks whether your settings should go too.

## What it does

| | |
|---|---|
| **Dock** | Click to open, switch or minimize. Drag to reorder, drag off to remove, drop a program on it to add it. Point at an open app to see its windows. Minimized windows bend into their icon like a genie. |
| **Menu bar** | Shows the menus of the app in front, the tray icons, Wi-Fi, microphone, Control Center and the clock. |
| **Start menu** | The Windows key opens the search with a list of all your apps below it. Press it again to hide it. |
| **Alt + Tab** | Live previews of your windows, or large app icons. |
| **Search** | Win + Space finds apps, open windows, files, folders and Windows settings, and does sums. |
| **Control Center** | Wi-Fi, Bluetooth, Focus, brightness, volume, media and more. Choose and arrange the controls yourself. |
| **Notifications** | New ones pop up as glass. The clock opens the Notification Center with a calendar. |
| **Other monitors** | Each can have its own dock and menu bar. |

Open the settings with **mac larp settings** in the first menu of the menu bar, by right-clicking the dock, or by starting mac larp again.

### Keys

| Keys | What happens |
|---|---|
| Windows key | Shows or hides Start. Over an open search, only the list of apps comes. |
| Win + Space | Shows or hides the search. Settings > Search has other shortcuts. |
| Alt + Tab | Switches windows. Hold Alt and use Tab, the arrow keys or the mouse; Delete closes a window, Esc cancels. |
| Win + Left or Right | Snaps a window to that half of the screen, as always in Windows. |
| Win + Up | Maximizes a window, as always in Windows. |
| Win + Down | Minimizes a window into the dock; Win + Up right after it brings it back. A maximized or snapped window first changes its size or place, as always in Windows. |
| Shift in an app's menu | Turns Quit into Force Quit. |

### Looks

- **Materials**: liquid glass, opaque, tinted or acrylic, for the dock and the menu bar separately.
- **App icons**: original, white on glass, or on macOS-style tiles in color, in clear glass or in one tint.
- **Tray icons**: in the color of the menu bar's text, in a color of yours, or as they are.
- **Hiding**: the dock and the menu bar can each hide always, or only when a window needs the room.

## Good to know

- **Programs running as administrator**: Windows doesn't let other programs see the keys pressed there. With one in front, Windows' own Alt + Tab opens, and Start may come a moment later.
- **Full-screen games and videos** hide the dock and the menu bar. Alt + Tab works over them, unless the game runs as administrator.
- **Win + Space** no longer switches the keyboard language. Use Alt + Shift, or pick another shortcut for the search.
- **Brightness** needs a monitor that can be dimmed over its cable (DDC/CI).
- **Do Not Disturb** uses an undocumented part of Windows, so a Windows update could break that switch.
- **Notifications with buttons** or a reply box show only their text.
- **Tray icons, notification popups and search** are on the main monitor.
- **Font**: the menu bar uses SF Pro if it is installed in Windows, and Inter or Segoe UI if not.
- **Search** keeps the names of your files in memory, about 55 MB per million files. They never leave your PC. Choosing the web result opens a Google search in your browser; Settings > Search turns it off.

Settings are stored in `%USERPROFILE%\.maclarp`. If something goes wrong, `log.txt` in there is the first place to look.

## Build it yourself

You need [Rust](https://rustup.rs) (1.100 or newer) and the C++ build tools of Visual Studio.

```powershell
cargo build --release
```

This makes `target\release\maclarp.exe`, which runs from anywhere. The installer also needs Python 3:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-installer.ps1
```

If linking fails with `LNK1104`, the folder's path is too long for the linker: set `CARGO_TARGET_DIR` to something short, such as `C:\t`.

[CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is laid out and tested.

## License

[MIT](LICENSE). The glass is drawn by [liquid-rust](https://github.com/al1h3n/liquid-rust). The installer brings the licenses of all packages along as `LICENSES.txt`.

mac larp is not made by, connected to or endorsed by Apple. macOS is a trademark of Apple Inc.
