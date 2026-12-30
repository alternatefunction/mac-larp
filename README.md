# <img src="assets/maclarp.png" width="36" align="absmiddle" alt=""> mac larp

this is entirely vibecoded, since this is something im doing for my own use and for fun. please dont come after me for this thanks.

![A desktop with the menu bar and the dock of mac larp](assets/screenshot.webp)

A macOS-style menu bar, dock, search, Control Center and window tiling for Windows 11.

mac larp replaces the Windows taskbar while it runs. Everything is drawn as live glass over whatever is on your screen, at the refresh rate of your display. Quit it, and Windows looks the way it did before.

## Install

1. Download `mac-larp-setup-0.9.6.exe` from the [latest release](https://github.com/alternatefunction/mac-larp/releases/latest).
2. Run it and press **Install**.

It installs for your user only and needs no administrator rights. To start right when you sign in, turn on **Open at login** in the settings; Windows asks for permission once. The installer isn't signed, so Windows may warn about an unknown publisher: choose **More info**, then **Run anyway**. The release also has a `.sha256` file to check the download with.

You need Windows 11 on a 64-bit PC with a DirectX 12 graphics card.

From 0.8 on, mac larp **updates** itself: a dot on the settings means there is a new version, and one click installs it. From 0.7, run the new installer once. Your settings stay. To **remove** it, use Windows Settings > Apps > Installed apps.

## What it does

| | |
|---|---|
| **Menu bar** | The name of the app in front, menus you make yourself, the song or video that plays, tray icons, battery, Wi-Fi, microphone, Control Center and the clock. |
| **Dock** | Click to open, switch or minimize. Drag to reorder, drag off to remove, drop a program on it to add it. Point at an open app to see its windows. |
| **Search** | Alt + Space. Finds apps, open windows, files, folders and Windows settings, and does sums. Right-click a result to run it as administrator, show it in File Explorer and more. |
| **Tiling** | Drag a window to an edge, a corner or the top, or use Win + an arrow key. Windows keep their round corners and leave room around them. Then choose what goes beside it. |
| **Player** | Click the song in the menu bar for its cover, the controls and a visualizer. |
| **My menus** | Make your own menus and submenus for the menu bar: apps, files, folders, websites, shortcuts and more. Save them as presets, and export or import them. |
| **Control Center** | Wi-Fi, Bluetooth, Focus, brightness of every monitor, volume, sound output, microphone, displays, power mode, media and more. Choose and arrange the controls yourself. |
| **Notifications** | New ones pop up as glass, and Windows' own never show. Do Not Disturb goes on by itself in full-screen apps. |
| **Volume and brightness** | The keys bring up a small glass popup instead of Windows' own. |
| **Alt + Tab** | Live previews of your windows, or large app icons. |
| **All windows at once** | Win + Tab lays every open window out side by side, live, on each monitor its own. |
| **Clipboard history** | What you copied lately, in a glass panel at your pointer, with a pin for what you need again. It is mac larp's own and stays in memory; only pinned items are saved, encrypted. |
| **Emoji** | All emoji of Windows in a panel of their own, with a search and your skin color. |
| **Screenshots** | In place of Windows' Snipping Tool: take an area, a window or the whole screen. A preview in the corner opens it to crop, draw, write and blur, or drag it into an app. It is only copied unless you choose to save it too. |
| **Full-screen apps and games** | The Windows key brings out the menu bar and the dock over them, and puts them away again. |
| **Other monitors** | Each can have its own dock and menu bar. |

Open the settings with **mac larp settings** in the first menu of the menu bar, by right-clicking the dock, or by starting mac larp again.

### Keys

| Keys | What happens |
|---|---|
| Windows key, Ctrl + Esc | Brings out the menu bar and the dock where they are hidden. Again, and they go back. |
| Alt + Space, Win + S, Win + Q | Shows or hides the search. Settings > Search has other shortcuts. |
| Alt + Tab | Switches windows. Hold Alt and use Tab, the arrow keys or the mouse; Delete closes a window, Esc cancels. |
| Win + Tab | Shows all open windows at once. Click one, or use the arrow keys and Enter. |
| Win + 1 to 0 | Opens the first to tenth app in the dock. Again goes to its next window, and with Shift it opens a new one. |
| Win + an arrow key | Puts the window in a half or a corner. Win + Up maximizes it, Win + Down minimizes it into the dock. |
| Win + Z | Shows all places for the window in front: the whole screen, halves and quarters. |
| Win + V | Shows what you copied lately. Enter pastes it, Tab pins it, Delete forgets it. |
| Win + Shift + S | Takes the part of the screen you drag over. Press Space to take a window instead, Esc to cancel. |
| Print Screen | Opens the screenshot toolbar: whole screen, window or area, with a timer if you like. |
| Alt + Print Screen | Takes the window in front. |
| Win + Print Screen | Takes the whole screen the mouse is on. |
| Win + . or ; | Shows the emoji. Type to search. |
| Win + T | The arrow keys go through the dock. Enter opens, Up shows the menu. |
| Win + B | The arrow keys go through the tray icons. Enter clicks one, Down opens its menu. |
| Win + X | Opens the menu of the logo, with Windows' own tools in it. |
| Win + , | Nothing. Settings can give it back to Windows, which hides all windows while you hold it. |
| Ctrl + Shift + Enter in the search | Runs a command as administrator. |
| Win + N | Opens the Notification Center. |
| Win + A | Opens the Control Center. |
| Ctrl + Win + V | Opens the sound in it, to choose what it comes out of. |
| Win + P | Opens the displays in it, to duplicate or extend them. |
| Win + K | Opens the wireless displays in it. |
| Shift in an app's menu | Turns Quit into Force Quit. |

### Looks

- **Materials**: liquid glass, opaque, tinted or acrylic, for the dock and the menu bar separately.
- **App icons**: original, white on glass, or on macOS-style tiles in color, in clear glass or in one tint.
- **Accent color**: Windows' own, one from your wallpaper, or one you pick.
- **Shadow behind windows**: Windows' own is off while mac larp runs. Settings > Tiling turns it on again.
- **Hiding**: the dock and the menu bar can each hide always, or only when a window needs the room.

## Good to know

- **Programs running as administrator**: Windows doesn't let other programs see the keys pressed there, so with one in front Windows' own Alt + Tab opens. Settings > General > **Run as administrator** changes that; Windows then asks for permission at every start.
- **Brightness** of monitors is set over their cable (DDC/CI). Where a display can't be set, its picture is darkened instead.
- **Do Not Disturb** uses an undocumented part of Windows, so a Windows update could break that switch.
- **Notifications with buttons** or a reply box show only their text.
- **Tray icons, notification popups and search** are on the main monitor.
- **Font**: the menu bar uses SF Pro if it is installed in Windows, and Inter or Segoe UI if not.
- **Search** keeps the names of your files in memory, about 55 MB per million files. They never leave your PC. It also runs commands as Windows' own Run does; they aren't saved. Choosing the web result opens a Google search in your browser; Settings > Search turns it off.
- **Clipboard history**: the last 25 things you copied, in memory only. Pinned items are saved encrypted by Windows for your account, so no other account or PC can read them; a program that already runs as you could. What password managers mark as secret is left out. Settings > Clipboard turns off the saving or all of it.
- **Screenshots**: Settings > Screenshots turns off single shortcuts or all of it, and Windows' own are back. While Print Screen is mac larp's, the Windows setting that opens the Snipping Tool with it is off; you get it back after that. mac larp doesn't record the screen: Win + Shift + R is still Windows' own.

Settings are stored in `%USERPROFILE%\.maclarp`. If something goes wrong, the settings can copy the log for you to send.

## Copyright

Copyright © 2026 alternatefunction. All rights reserved.

You can use the releases for free and read the code. Copying it, changing it, or publishing it or anything based on it needs my written permission: see [LICENSE](LICENSE).

The glass is drawn by [liquid-rust](https://github.com/al1h3n/liquid-rust). The installer brings the licenses of all packages along as `LICENSES.txt`.

mac larp is not made by, connected to or endorsed by Apple. macOS is a trademark of Apple Inc.
