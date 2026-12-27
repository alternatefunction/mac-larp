// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Settings, stored as JSON in `%USERPROFILE%\.maclarp\config.json`.
use liquid_rust::{Color, Material};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Preset {
    ClearBar,
    Clear,
    Regular,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Backdrop {
    Wallpaper,
    Live,
}

#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize, Debug)]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

/// Only in older settings files.
#[derive(Clone, Copy, PartialEq, Deserialize, Debug)]
enum OldStyle {
    Default,
    Clear,
}

/// What the dock or the menu bar is made of.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Surface {
    /// Nothing at all; only for the menu bar.
    Clear,
    Liquid,
    /// A plain colour that lets some of the screen through.
    Tinted,
    /// Windows 11's frosted, grainy pane.
    Acrylic,
    /// A plain colour that lets nothing through.
    Opaque,
}

/// The colour of a tinted or acrylic surface.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Paint {
    /// `rgb` instead of the theme's grey.
    pub own: bool,
    pub rgb: [u8; 3],
    /// How solid Tinted is.
    pub tinted: f32,
    /// How much colour is in Acrylic.
    pub acrylic: f32,
}
impl Default for Paint {
    fn default() -> Self {
        Self {
            own: false,
            rgb: [38, 70, 120],
            tinted: 0.6,
            acrylic: 0.55,
        }
    }
}

/// How a window goes into its dock icon: bent and pulled in, straight, or thrown in an arc.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Shrink {
    #[serde(alias = "Swoop")]
    Genie,
    Scale,
}
impl Shrink {
    pub const ALL: [(Self, &str); 2] = [(Self::Genie, "Genie"), (Self::Scale, "Scale")];
}

/// When the dock or the menu bar slides out of the way.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Hide {
    Never,
    /// Only while a window is maximized or overlaps it.
    Covered,
    Always,
}

/// How the icons look. Mono and the two glass ones are artwork without its own colours, on glass.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Look {
    Default,
    /// Every app on the same tile, in its own colours.
    MacOs,
    /// The same tiles as clear glass, with white artwork.
    MacGlass,
    /// That glass and its artwork in one colour.
    #[serde(alias = "Tinted")]
    MacTinted,
    Squircle,
    /// Also stands in for styles that older settings files may still name.
    #[serde(
        alias = "Full",
        alias = "White",
        alias = "Clear",
        alias = "Edge",
        alias = "Frosted",
        alias = "Smoked",
        alias = "Stained"
    )]
    Mono,
    /// Mono in one colour.
    MonoTinted,
}
impl Look {
    pub const ALL: [(Self, &str); 7] = [
        (Self::Default, "Default"),
        (Self::Mono, "Mono"),
        (Self::MonoTinted, "Tinted"),
        (Self::MacOs, "macOS"),
        (Self::MacGlass, "macOS Glass"),
        (Self::MacTinted, "macOS Tinted"),
        (Self::Squircle, "Squircle"),
    ];
    pub fn clear(self) -> bool {
        matches!(self, Self::Mono | Self::MonoTinted)
    }
    /// The dock draws glass under these icons.
    pub fn glass(self) -> bool {
        matches!(self, Self::Mono | Self::MonoTinted | Self::MacGlass | Self::MacTinted)
    }
    /// They take one colour, picked in the settings.
    pub fn tinted(self) -> bool {
        matches!(self, Self::MonoTinted | Self::MacTinted)
    }
    /// How much the glass under an icon is darkened.
    pub fn shade(self) -> f32 {
        match self {
            Self::MacTinted => 0.45,
            Self::MacGlass => 0.16,
            _ => 0.22,
        }
    }
}

/// Where the accent colour comes from.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum Accent {
    /// The wallpaper's main colour.
    Auto,
    Manual,
    Windows,
}
impl Accent {
    pub const ALL: [(Self, &str); 3] = [
        (Self::Auto, "Auto"),
        (Self::Manual, "Manual"),
        (Self::Windows, "Windows"),
    ];
}

/// How icon images are prepared.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Art {
    Plain,
    Tile,
    Mac,
    MacGlass,
    Clear,
    Glass,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Pin {
    pub id: String,
    pub name: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct DockCfg {
    pub enabled: bool,
    pub surface: Surface,
    pub paint: Paint,
    pub icon: f32,
    pub magnify: bool,
    pub magnified: f32,
    pub spacing: f32,
    pub padding: f32,
    pub gap: f32,
    pub radius: f32,
    #[serde(alias = "pane")]
    pub look: Look,
    /// Colour of tinted icons.
    pub icon_tint: [u8; 3],
    /// `Look::MonoTinted` takes the accent colour instead.
    pub icon_accent: bool,
    /// Older settings files said how icons look in two more places.
    #[serde(skip_serializing)]
    icon_style: Option<OldStyle>,
    #[serde(skip_serializing)]
    tiles: Option<bool>,
    pub hide: Hide,
    /// How fast it hides and comes back; 1 is normal.
    pub hide_speed: f32,
    /// Older settings files only had on and off.
    #[serde(skip_serializing)]
    auto_hide: Option<bool>,
    pub indicators: bool,
    pub bounce: bool,
    pub labels: bool,
    /// Windows shrink into their icon instead of the taskbar.
    pub minimize: bool,
    pub shrink: Shrink,
    /// How fast that goes, 1 being usual.
    pub shrink_speed: f32,
    /// Pointing at an open app shows its windows, after this many seconds.
    pub peek: bool,
    pub peek_delay: f32,
    pub peek_size: f32,
    pub show_running: bool,
    pub show_trash: bool,
}
impl Default for DockCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            surface: Surface::Liquid,
            paint: Paint {
                own: false,
                rgb: [255; 3],
                tinted: 0.7,
                acrylic: 0.0,
            },
            icon: 30.0,
            magnify: false,
            magnified: 50.0,
            spacing: 10.0,
            padding: 9.5,
            gap: 5.0,
            radius: 15.0,
            look: Look::Mono,
            icon_tint: [255; 3],
            icon_accent: true,
            icon_style: None,
            tiles: None,
            hide: Hide::Never,
            hide_speed: 1.0,
            auto_hide: None,
            indicators: true,
            bounce: false,
            labels: false,
            minimize: true,
            shrink: Shrink::Scale,
            shrink_speed: 1.25,
            peek: true,
            peek_delay: 0.4,
            peek_size: 0.9,
            show_running: true,
            show_trash: true,
        }
    }
}

impl DockCfg {
    pub fn art(&self) -> Art {
        match self.look {
            Look::Default => Art::Plain,
            Look::Squircle => Art::Tile,
            Look::MacOs => Art::Mac,
            Look::MacGlass | Look::MacTinted => Art::MacGlass,
            Look::Mono | Look::MonoTinted => Art::Glass,
        }
    }
    /// What icon images are multiplied with.
    pub fn colour(&self) -> egui::Color32 {
        if self.look == Look::MonoTinted && self.icon_accent {
            return crate::accent::on(true);
        }
        let [r, g, b] = self.icon_tint;
        if self.look.tinted() {
            egui::Color32::from_rgb(r, g, b)
        } else {
            egui::Color32::WHITE
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct GlassCfg {
    pub preset: Preset,
    pub backdrop: Backdrop,
    pub transparency: f32,
    pub refraction: f32,
    pub depth: f32,
    pub dispersion: f32,
    pub frost: f32,
    pub splay: f32,
    pub specular: f32,
    pub light_angle: f32,
    /// How much of the preset's outline shows.
    pub border: f32,
    /// How much a bright wallpaper is darkened behind white text, and a dark one lightened behind black text.
    pub darken: f32,
    pub tint: bool,
    pub tint_rgb: [u8; 3],
    pub tint_strength: f32,
}
impl Default for GlassCfg {
    fn default() -> Self {
        Self {
            backdrop: Backdrop::Live,
            transparency: 0.0,
            refraction: 0.7,
            depth: 30.0,
            dispersion: 0.0,
            frost: 6.0,
            splay: 0.0,
            specular: 0.0,
            light_angle: 0.0,
            border: 0.3,
            darken: 0.5,
            tint_rgb: [255; 3],
            ..Self::from_preset(Preset::Clear)
        }
    }
}
impl GlassCfg {
    pub fn base(p: Preset) -> Material {
        match p {
            Preset::ClearBar => Material::clear_bar(),
            Preset::Clear => Material::clear(),
            Preset::Regular => Material::regular(),
        }
    }
    pub fn from_preset(p: Preset) -> Self {
        let m = Self::base(p);
        Self {
            preset: p,
            backdrop: Backdrop::Wallpaper,
            transparency: 0.5,
            refraction: m.refraction,
            depth: m.depth,
            dispersion: 0.0,
            frost: m.frost,
            splay: m.splay,
            specular: m.specular,
            light_angle: -45.0,
            border: 1.0,
            darken: 0.75,
            tint: false,
            tint_rgb: [0, 136, 255],
            tint_strength: 0.5,
        }
    }
    /// Loads a preset's optics but keeps the choices a preset says nothing about.
    pub fn apply_preset(&mut self, p: Preset) {
        *self = Self {
            backdrop: self.backdrop,
            transparency: self.transparency,
            light_angle: self.light_angle,
            border: self.border,
            darken: self.darken,
            tint: self.tint,
            tint_rgb: self.tint_rgb,
            tint_strength: self.tint_strength,
            ..Self::from_preset(p)
        };
    }
    pub fn material(&self) -> Material {
        let m = Self::base(self.preset);
        // The outline's darkness is capped, so in a straight line it would hardly fade until the very end.
        let outline = m.edge * self.border * self.border;
        let [r, g, b] = self.tint_rgb.map(|c| c as f32 / 255.0);
        Material {
            refraction: self.refraction,
            depth: self.depth,
            dispersion: self.dispersion,
            frost: self.frost,
            splay: self.splay,
            specular: self.specular,
            tint: self.tint.then_some(Color {
                r,
                g,
                b,
                a: self.tint_strength,
            }),
            rim: m.rim * self.border,
            rim_shade: m.rim_shade * self.border,
            hairline: m.hairline * self.border,
            edge: outline,
            ..m
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct BarCfg {
    pub enabled: bool,
    pub height: f32,
    pub hide: Hide,
    pub hide_speed: f32,
    /// Picture for the first menu; None is the Windows logo.
    pub logo: Option<String>,
    /// Turns that picture into plain white artwork.
    pub logo_white: bool,
    pub surface: Surface,
    pub paint: Paint,
    pub text: TextColor,
    /// Older settings files only had glass or nothing.
    #[serde(skip_serializing)]
    glass: Option<bool>,
    pub menus: bool,
    /// How large the logo is; 1 is normal.
    pub logo_size: f32,
    pub clock_24h: bool,
    pub seconds: bool,
    pub date: bool,
    pub battery: bool,
    pub battery_look: BatteryLook,
    pub network: bool,
    /// The microphone, next to the network; a click mutes it.
    pub mic: bool,
    pub volume: bool,
    pub search: bool,
    /// The song or video that plays; a click opens the player.
    pub playing: bool,
    /// It stays while that is paused.
    pub paused: bool,
    /// How much room its name gets, 1 for some 35 letters.
    pub song: f32,
    /// How dark the top of a bright wallpaper gets for light text.
    pub shade: f32,
    /// Icons of running programs, as in the taskbar's corner.
    pub tray: bool,
    pub tray_look: TrayLook,
    /// The color of `TrayLook::Tint`.
    pub tray_rgb: [u8; 3],
    /// Programs whose icons only show after a click on the three dots.
    pub tray_hidden: Vec<String>,
    /// The order they were dragged into, from the right. New ones go to the left.
    pub tray_order: Vec<String>,
}
impl Default for BarCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            height: 30.1,
            hide: Hide::Never,
            hide_speed: 1.0,
            logo: None,
            logo_white: true,
            surface: Surface::Clear,
            paint: Paint {
                tinted: 1.0,
                acrylic: 0.0,
                ..Default::default()
            },
            text: TextColor::Light,
            glass: None,
            menus: true,
            logo_size: 1.0,
            clock_24h: false,
            seconds: false,
            date: true,
            battery: false,
            battery_look: BatteryLook::Beside,
            network: true,
            volume: false,
            search: false,
            playing: true,
            paused: true,
            song: 2.0,
            shade: crate::fade::BLACK,
            mic: true,
            tray: true,
            tray_look: TrayLook::Mono,
            tray_rgb: [120, 180, 255],
            // Which icons someone has is up to their own programs.
            tray_hidden: vec![],
            tray_order: vec![],
        }
    }
}

/// The text and the icons of the menu bar: by what is behind them, or always the same.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum TextColor {
    Auto,
    Light,
    Dark,
}
impl TextColor {
    pub const ALL: [(Self, &str); 3] = [(Self::Auto, "Automatic"), (Self::Light, "Light"), (Self::Dark, "Dark")];
}

/// Where the battery's percentage is.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum BatteryLook {
    Beside,
    Inside,
    Hidden,
}
impl BatteryLook {
    pub const ALL: [(Self, &str); 3] = [
        (Self::Beside, "Next to the battery"),
        (Self::Inside, "Inside the battery"),
        (Self::Hidden, "Hidden"),
    ];
}

/// The tray icons in the color of the bar's text, in one of the user's, or as their programs draw them.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum TrayLook {
    Mono,
    Tint,
    Original,
}
impl TrayLook {
    pub const ALL: [(Self, &str); 3] = [(Self::Mono, "Mono"), (Self::Tint, "Tint"), (Self::Original, "Original")];
}

/// Everything the Control Center can hold.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Control {
    Wifi,
    Bluetooth,
    Nearby,
    Focus,
    TaskView,
    Cast,
    Project,
    Brightness,
    Volume,
    Dim,
    Media,
    Dark,
    Mic,
    Awake,
    Calculator,
    Clock,
    Screenshot,
    NightLight,
    Hotspot,
    Airplane,
    Output,
    Lock,
    Sleep,
    Desktop,
    TaskManager,
    Clipboard,
    Settings,
    App(Pin),
}
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct ControlCfg {
    /// Its icon is in the menu bar.
    pub enabled: bool,
    pub size: f32,
    /// Light along the edges of its tiles.
    pub edge: bool,
    /// Brightness of a dimmed display, in percent, and how many seconds it takes there and back.
    pub dim: u8,
    pub dim_in: f32,
    pub dim_out: f32,
    pub items: Vec<Control>,
}
impl Default for ControlCfg {
    fn default() -> Self {
        use Control::*;
        Self {
            enabled: true,
            size: 0.9,
            edge: false,
            dim: 0,
            dim_in: 4.2,
            dim_out: 1.7,
            items: vec![
                Wifi,
                Media,
                Bluetooth,
                Focus,
                Nearby,
                Project,
                Mic,
                Brightness,
                Volume,
                Dim,
                Cast,
                TaskManager,
                Settings,
            ],
        }
    }
}

/// What opens the search.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum Hotkey {
    /// Win + Space was one once, but Windows keeps that for the keyboard language.
    #[serde(alias = "WinSpace")]
    AltSpace,
    CtrlSpace,
    CtrlAltSpace,
    WinAltSpace,
}
impl Hotkey {
    pub const ALL: [(Self, &str); 4] = [
        (Self::AltSpace, "Alt + Space"),
        (Self::CtrlSpace, "Ctrl + Space"),
        (Self::CtrlAltSpace, "Ctrl + Alt + Space"),
        (Self::WinAltSpace, "Win + Alt + Space"),
    ];
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct SearchCfg {
    pub enabled: bool,
    pub key: Hotkey,
    pub files: bool,
    pub web: bool,
    /// Opens over full-screen games too.
    pub fullscreen: bool,
    /// A button below the empty search that lists every app.
    pub apps: bool,
}
impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            key: Hotkey::AltSpace,
            files: true,
            web: true,
            fullscreen: false,
            apps: false,
        }
    }
}

/// What the Windows key does.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct StartCfg {
    /// Brings out the menu bar and the dock, instead of opening Windows' Start menu.
    pub enabled: bool,
}
impl Default for StartCfg {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// What Alt + Tab shows.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum SwitchLook {
    /// A small live picture of every window.
    Previews,
    /// A large icon of every app.
    Icons,
}
impl SwitchLook {
    pub const ALL: [(Self, &str); 2] = [(Self::Previews, "Windows"), (Self::Icons, "App icons")];
}
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct SwitchCfg {
    /// Ours instead of Windows'.
    pub enabled: bool,
    pub look: SwitchLook,
    pub size: f32,
}
impl Default for SwitchCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            look: SwitchLook::Previews,
            size: 0.9,
        }
    }
}

/// The Notification Center and the popups of new notifications.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct NotesCfg {
    /// Nothing of Windows' own notifications shows while mac larp runs.
    pub hide: bool,
    /// Do not disturb goes on by itself while an app fills a screen.
    pub quiet: bool,
    /// Ours instead of Windows'.
    pub popups: bool,
    pub seconds: f32,
    pub most: u8,
    pub size: f32,
    /// Shows what they say, not just who from.
    pub text: bool,
    pub fullscreen: bool,
    /// Our Notification Center instead of Windows'.
    pub center: bool,
    pub calendar: bool,
    /// What a click on the clock opens, with the left and with the right button.
    pub clock_left: ClockClick,
    pub clock_right: ClockClick,
}
/// What a click on the clock opens.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub enum ClockClick {
    Notes,
    Calendar,
    Nothing,
}
impl ClockClick {
    pub const ALL: [(Self, &str); 3] = [
        (Self::Notes, "Notification Center"),
        (Self::Calendar, "Calendar"),
        (Self::Nothing, "Nothing"),
    ];
}
impl Default for NotesCfg {
    fn default() -> Self {
        Self {
            hide: true,
            quiet: true,
            popups: true,
            seconds: 3.0,
            most: 3,
            size: 0.9,
            text: true,
            fullscreen: false,
            center: true,
            calendar: false,
            clock_left: ClockClick::Notes,
            clock_right: ClockClick::Calendar,
        }
    }
}

/// The menu bars and docks of the monitors beside the main one.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct MonitorsCfg {
    pub enabled: bool,
    pub bar: bool,
    pub bar_hide: Hide,
    pub bar_hide_speed: f32,
    /// The name and the menus of the app in front are on the monitor it is on, and only there.
    pub follow: bool,
    pub control: bool,
    /// The icons on the right of the bar; None is as on the main monitor.
    pub search: Option<bool>,
    pub tray: Option<bool>,
    pub network: Option<bool>,
    pub mic: Option<bool>,
    pub volume: Option<bool>,
    pub battery: Option<bool>,
    pub playing: Option<bool>,
    pub dock: bool,
    pub dock_hide: Hide,
    pub dock_hide_speed: f32,
    /// Monitors that stay empty.
    pub off: Vec<String>,
}
impl Default for MonitorsCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            bar: true,
            bar_hide: Hide::Never,
            bar_hide_speed: 1.0,
            follow: true,
            control: true,
            search: None,
            tray: None,
            network: None,
            mic: None,
            volume: None,
            battery: None,
            playing: None,
            dock: true,
            dock_hide: Hide::Covered,
            dock_hide_speed: 1.0,
            off: vec![],
        }
    }
}

/// Text size of the menu bar and everything that pops up; 1 is normal.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct TextCfg {
    pub bar: f32,
    pub menus: f32,
    pub labels: f32,
    pub settings: f32,
}
impl Default for TextCfg {
    fn default() -> Self {
        Self {
            bar: 0.9,
            menus: 0.9,
            labels: 1.0,
            settings: 1.0,
        }
    }
}

/// The popup that shows the volume and the brightness, in place of Windows' own.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct LevelCfg {
    pub enabled: bool,
    pub seconds: f32,
    pub size: f32,
}
impl Default for LevelCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            seconds: 1.4,
            size: 1.0,
        }
    }
}

/// How strong the accent color is in menus, and how fast things leave.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Feel {
    /// How much of the accent color lies behind the entry of a menu.
    pub menu: f32,
    /// How fast menus and panels fade out.
    pub leave: f32,
}
impl Default for Feel {
    fn default() -> Self {
        Self { menu: 0.25, leave: 1.0 }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Config {
    pub feel: Feel,
    pub dock: DockCfg,
    pub text: TextCfg,
    pub glass: GlassCfg,
    pub bar: BarCfg,
    pub control: ControlCfg,
    pub search: SearchCfg,
    pub start: StartCfg,
    pub switch: SwitchCfg,
    pub notes: NotesCfg,
    pub level: LevelCfg,
    pub monitors: MonitorsCfg,
    pub theme: Theme,
    pub accent: Accent,
    /// The colour of `Accent::Manual`.
    pub accent_rgb: [u8; 3],
    /// Asks GitHub now and then whether there is a new version.
    pub updates: bool,
    pub hide_taskbar: bool,
    /// Maximized windows keep round corners and leave room at the sides: so much, or as much as there is above the dock.
    pub round: bool,
    pub sides: Option<f32>,
    /// Windows go side by side at the edges of the screen, instead of with Windows' Snap.
    pub tiles: bool,
    /// After that, the other windows are offered for what is still free.
    pub beside: bool,
    pub tiling: TilingCfg,
    /// Windows' own shadow behind every window.
    pub shadow: bool,
    pub reduce_motion: bool,
    /// The log says more than what went wrong.
    pub detail: bool,
    /// The apps kept in the dock; none until someone adds one.
    pub pins: Option<Vec<Pin>>,
}
/// How windows get to their place at an edge.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TilingCfg {
    /// By being dragged to an edge; to the top to fill the screen, and to a corner for a quarter of it.
    pub drag: bool,
    pub top: bool,
    pub corners: bool,
    /// Shows where a dragged window will go.
    pub preview: bool,
    /// How much of what is behind it that hides.
    pub opacity: f32,
    /// From darkening what is behind it to lightening it.
    pub brightness: f32,
    /// With the Windows key and an arrow.
    pub keys: bool,
    /// The room between two of them, if it isn't the same as at the sides.
    pub gap: Option<f32>,
}
impl Default for TilingCfg {
    fn default() -> Self {
        Self {
            drag: true,
            top: true,
            corners: true,
            preview: true,
            opacity: 0.2,
            brightness: 0.66,
            keys: true,
            gap: None,
        }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            dock: Default::default(),
            text: Default::default(),
            glass: Default::default(),
            bar: Default::default(),
            control: Default::default(),
            search: Default::default(),
            start: Default::default(),
            switch: Default::default(),
            notes: Default::default(),
            level: Default::default(),
            monitors: Default::default(),
            feel: Feel::default(),
            theme: Theme::Auto,
            accent: Accent::Auto,
            accent_rgb: crate::accent::BLUE,
            updates: true,
            hide_taskbar: true,
            round: true,
            sides: None,
            tiles: true,
            beside: true,
            tiling: Default::default(),
            shadow: false,
            reduce_motion: false,
            detail: false,
            pins: None,
        }
    }
}

static DETAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_detail(on: bool) {
    if DETAIL.swap(on, std::sync::atomic::Ordering::Relaxed) != on {
        log(if on {
            "the detailed log is on"
        } else {
            "the detailed log is off"
        });
    }
}
pub fn detailed() -> bool {
    DETAIL.load(std::sync::atomic::Ordering::Relaxed)
}
/// Logged only while the settings ask for details.
pub fn detail(what: impl FnOnce() -> String) {
    if detailed() {
        let s = what();
        log(&s.chars().take(300).collect::<String>());
    }
}
pub fn log_file() -> PathBuf {
    path().with_file_name("log.txt")
}
/// The newest part of the log to send to somebody, without the name of the user's folder.
pub fn report() -> String {
    let all = |p: PathBuf| std::fs::read(p).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned());
    let s = all(log_file().with_file_name("log-old.txt")) + &all(log_file());
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    without_home(&newest(&s, 800), &home)
}
fn newest(s: &str, lines: usize) -> String {
    let v: Vec<&str> = s.lines().collect();
    v[v.len().saturating_sub(lines)..].join("\r\n")
}
/// Paths are written in small letters here and there, and with two backslashes where they are quoted.
fn without_home(s: &str, home: &str) -> String {
    let mut s = s.to_string();
    for h in [home.replace('\\', "\\\\"), home.to_string()] {
        if h.is_empty() {
            continue;
        }
        let small = h.to_ascii_lowercase();
        while let Some(i) = s.to_ascii_lowercase().find(&small) {
            s.replace_range(i..i + h.len(), "~");
        }
    }
    s
}

/// Adds a line to `log.txt` next to the settings, so that a dock that is gone leaves a reason.
pub fn log(what: &str) {
    use std::io::Write;
    eprintln!("{what}");
    if cfg!(test) {
        return;
    }
    let p = log_file();
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 500_000) {
        let _ = std::fs::rename(&p, p.with_file_name("log-old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {what}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("MACLARP_CONFIG") {
        return p.into();
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default())
        .join(".maclarp")
        .join("config.json")
}

/// Copies the settings from when the app had another name, the newest one first. The old ones stay where they are.
fn adopt_old(home: &std::path::Path) {
    let new = home.join(".maclarp");
    if new.join("config.json").exists() {
        return;
    }
    let old = [".wacslop", ".glassdock"].map(|d| home.join(d));
    let Some(old) = old.iter().find(|d| d.join("config.json").exists()) else {
        return;
    };
    let _ = std::fs::create_dir_all(&new);
    for f in ["tray.json", "config.json"] {
        let _ = std::fs::copy(old.join(f), new.join(f));
    }
}

impl Config {
    pub fn load() -> Self {
        let p = path();
        if std::env::var_os("MACLARP_CONFIG").is_none()
            && let Some(home) = p.parent().and_then(|d| d.parent())
        {
            adopt_old(home);
        }
        let Ok(s) = std::fs::read_to_string(&p) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(s.trim_start_matches('\u{feff}')) {
            Ok(c) => c.sane(),
            Err(e) => {
                // Keep the unreadable file: the next save would otherwise overwrite it.
                eprintln!("config.json is not valid ({e}); using defaults");
                let _ = std::fs::rename(&p, p.with_extension("bad.json"));
                Self::default()
            }
        }
    }
    /// Hand-edited values can be anything; keep them inside what the layout can draw.
    pub fn sane(mut self) -> Self {
        let d = &mut self.dock;
        match d.auto_hide.take() {
            Some(true) => d.hide = Hide::Always,
            Some(false) => d.hide = Hide::Never,
            None => {}
        }
        match (d.icon_style.take(), d.tiles.take()) {
            (Some(OldStyle::Default), Some(false)) => d.look = Look::Default,
            (Some(OldStyle::Default), _) => d.look = Look::Squircle,
            (Some(OldStyle::Clear), _) if !d.look.clear() => d.look = Look::Mono,
            _ => {}
        }
        if d.surface == Surface::Clear {
            d.surface = Surface::Liquid;
        }
        if self.bar.glass.take() == Some(true) {
            self.bar.surface = Surface::Liquid;
        }
        for p in [&mut d.paint, &mut self.bar.paint] {
            (p.tinted, p.acrylic) = (p.tinted.clamp(0.0, 1.0), p.acrylic.clamp(0.0, 1.0));
        }
        d.icon = d.icon.clamp(24.0, 96.0);
        d.magnified = d.magnified.clamp(24.0, 160.0);
        d.spacing = d.spacing.clamp(0.0, 30.0);
        d.padding = d.padding.clamp(2.0, 30.0);
        d.gap = d.gap.clamp(0.0, 40.0);
        let l = &mut self.level;
        (l.seconds, l.size) = (l.seconds.clamp(0.5, 5.0), l.size.clamp(0.7, 1.6));
        let f = &mut self.feel;
        f.menu = f.menu.clamp(0.2, 1.0);
        f.leave = f.leave.clamp(0.25, 3.0);
        self.bar.song = self.bar.song.clamp(0.4, 2.5);
        self.bar.shade = self.bar.shade.clamp(0.0, 0.8);
        self.glass.darken = self.glass.darken.clamp(0.0, 1.0);
        self.sides = self.sides.map(|s| s.clamp(0.0, 40.0));
        d.radius = d.radius.clamp(0.0, 60.0);
        d.hide_speed = d.hide_speed.clamp(0.5, 2.0);
        d.shrink_speed = d.shrink_speed.clamp(0.25, 2.0);
        d.peek_delay = d.peek_delay.clamp(0.1, 1.5);
        d.peek_size = d.peek_size.clamp(0.6, 1.8);
        (self.control.dim_in, self.control.dim_out) = (
            self.control.dim_in.clamp(0.0, 10.0),
            self.control.dim_out.clamp(0.0, 10.0),
        );
        let n = &mut self.notes;
        (n.seconds, n.most, n.size) = (n.seconds.clamp(2.0, 30.0), n.most.clamp(1, 5), n.size.clamp(0.7, 1.6));
        self.control.dim = self.control.dim.min(50) / 10 * 10;
        self.switch.size = self.switch.size.clamp(0.6, 1.6);
        self.bar.hide_speed = self.bar.hide_speed.clamp(0.5, 2.0);
        self.bar.height = self.bar.height.clamp(22.0, 48.0);
        self.control.size = self.control.size.clamp(0.7, 1.6);
        let t = &mut self.text;
        t.bar = t.bar.clamp(0.7, 1.6);
        t.menus = t.menus.clamp(0.7, 2.0);
        t.labels = t.labels.clamp(0.7, 2.0);
        t.settings = [0.85, 1.0, 1.25, 1.5]
            .into_iter()
            .min_by(|a, b| (a - t.settings).abs().total_cmp(&(b - t.settings).abs()))
            .unwrap_or(1.0);
        let g = &mut self.glass;
        for v in [
            &mut g.transparency,
            &mut g.refraction,
            &mut g.dispersion,
            &mut g.splay,
            &mut g.specular,
            &mut g.border,
            &mut g.tint_strength,
        ] {
            *v = v.clamp(0.0, 1.0);
        }
        (g.depth, g.frost, g.light_angle) = (
            g.depth.clamp(1.0, 60.0),
            g.frost.clamp(0.0, 40.0),
            g.light_angle.clamp(-180.0, 180.0),
        );
        for v in [&mut self.monitors.bar_hide_speed, &mut self.monitors.dock_hide_speed] {
            *v = v.clamp(0.5, 2.0);
        }
        // Everything is there once; two of the same would be moved and removed together.
        let mut v: Vec<Control> = vec![];
        for c in self.control.items.drain(..) {
            if !v.contains(&c) {
                v.push(c);
            }
        }
        self.control.items = v;
        for p in self.pins.iter_mut() {
            let mut seen = std::collections::HashSet::new();
            p.retain(|p| seen.insert(p.id.clone()));
        }
        self
    }
    pub fn save(&self) {
        let p = path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("tmp");
        let ok = serde_json::to_string_pretty(self)
            .ok()
            .and_then(|s| std::fs::write(&tmp, s).ok())
            .and_then(|_| std::fs::rename(&tmp, &p).ok());
        if ok.is_none() {
            eprintln!("could not save {}", p.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_log_to_send_names_no_user() {
        let s = without_home(
            "a C:\\Users\\Ann\\x.exe b c:\\users\\ann\\y \"C:\\\\Users\\\\Ann\\\\z\"",
            "C:\\Users\\Ann",
        );
        assert_eq!(s, "a ~\\x.exe b ~\\y \"~\\\\z\"");
        assert_eq!(newest("1\n2\n3", 2), "2\r\n3");
    }
    #[test]
    fn a_shortcut_that_is_gone_becomes_the_usual_one() {
        let c: SearchCfg = serde_json::from_str(r#"{"key":"WinSpace","web":false}"#).unwrap();
        assert!(c.key == Hotkey::AltSpace && !c.web && c.key == SearchCfg::default().key);
    }
    #[test]
    fn partial_and_wild_configs_load() {
        let c: Config = serde_json::from_str(r#"{"dock":{"icon":500,"magnified":10}}"#).unwrap();
        let c = c.sane();
        assert_eq!((c.dock.icon, c.dock.magnified), (96.0, 24.0));
        assert!(c.dock.enabled && c.bar.enabled);
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
    #[test]
    fn settings_follow_the_app_to_its_new_name() {
        let home = std::env::temp_dir().join(format!("maclarp-names-{}", std::process::id()));
        let write = |f: &str, s: &str| {
            let p = home.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        let read = |f: &str| std::fs::read_to_string(home.join(f)).ok();
        write(".glassdock/config.json", "oldest");
        write(".wacslop/config.json", "old");
        write(".wacslop/tray.json", "tray");
        adopt_old(&home);
        assert_eq!(read(".maclarp/config.json").as_deref(), Some("old"));
        assert_eq!(read(".maclarp/tray.json").as_deref(), Some("tray"));
        assert_eq!(
            read(".wacslop/config.json").as_deref(),
            Some("old"),
            "the old ones stay"
        );
        // Only the first time.
        write(".maclarp/config.json", "new");
        adopt_old(&home);
        assert_eq!(read(".maclarp/config.json").as_deref(), Some("new"));
        let _ = std::fs::remove_dir_all(&home);
    }
    #[test]
    fn the_old_hide_switch_still_counts() {
        let load = |s: &str| serde_json::from_str::<Config>(s).unwrap().sane().dock.hide;
        assert_eq!(load(r#"{"dock":{"auto_hide":true}}"#), Hide::Always);
        assert_eq!(load(r#"{"dock":{"auto_hide":false}}"#), Hide::Never);
        assert_eq!(load(r#"{"dock":{"hide":"Covered"}}"#), Hide::Covered);
    }
    #[test]
    fn the_old_icon_options_become_a_look() {
        let load = |s: &str| serde_json::from_str::<Config>(s).unwrap().sane().dock.look;
        assert_eq!(
            load(r#"{"dock":{"icon_style":"Clear","clear_tiles":false,"pane":"Full","tiles":false}}"#),
            Look::Mono
        );
        assert_eq!(load(r#"{"dock":{"icon_style":"Clear","pane":"Smoked"}}"#), Look::Mono);
        for old in ["Full", "White", "Clear", "Edge", "Frosted", "Smoked", "Stained"] {
            assert_eq!(load(&format!(r#"{{"dock":{{"look":"{old}"}}}}"#)), Look::Mono);
        }
        assert_eq!(
            load(r#"{"dock":{"icon_style":"Default","pane":"Full","tiles":false}}"#),
            Look::Default
        );
        assert_eq!(
            load(r#"{"dock":{"icon_style":"Default","pane":"Full","tiles":true}}"#),
            Look::Squircle
        );
        assert_eq!(load(r#"{"dock":{"look":"Tinted"}}"#), Look::MacTinted);
    }
    #[test]
    fn the_old_glass_switch_of_the_menu_bar_still_counts() {
        let load = |s: &str| serde_json::from_str::<Config>(s).unwrap().sane();
        assert_eq!(load(r#"{"bar":{"glass":true}}"#).bar.surface, Surface::Liquid);
        assert_eq!(load(r#"{"bar":{"glass":false}}"#).bar.surface, Surface::Clear);
        assert_eq!(
            (
                load(r#"{"dock":{"surface":"Clear"}}"#).dock.surface,
                load(r#"{"dock":{"surface":"Acrylic"}}"#).dock.surface
            ),
            (Surface::Liquid, Surface::Acrylic)
        );
    }
    #[test]
    fn preset_keeps_unrelated_choices() {
        let mut g = GlassCfg {
            tint: true,
            backdrop: Backdrop::Live,
            ..Default::default()
        };
        g.apply_preset(Preset::Regular);
        assert!(g.tint && g.backdrop == Backdrop::Live && g.frost == Material::regular().frost);
    }
}
