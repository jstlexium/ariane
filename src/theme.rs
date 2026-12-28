//! Couleurs d'Ariane. Le rouge garance n'appartient qu'au fil : le chemin, l'historique, la position.
//!
//! La fenêtre laisse deviner ce qu'il y a derrière, flouté par Windows. Un voile (`chrome`) la teinte,
//! et les panneaux ne sont qu'une couche plus claire posée dessus. Les menus et dialogues restent
//! opaques : rien ne floute ce qui est dans la fenêtre même, le texte se mélangerait.

use ariane_core::entree::Kind;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::reglages::Settings;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    /// Voile translucide de toute la fenêtre.
    pub chrome: Hsla,
    /// Couche posée sur le voile : listes, onglet actif.
    pub surface: Hsla,
    /// Ce qui flotte : menus, dialogues.
    pub raised: Hsla,
    pub line: Hsla,
    pub ink: Hsla,
    pub ink2: Hsla,
    pub ink3: Hsla,
    pub hover: Hsla,
    pub select: Hsla,
    pub fil: Hsla,
    /// Ce qui est choisi ou à cliquer. Jamais la position : c'est le rôle du fil.
    pub accent: Hsla,
    pub danger: Hsla,
}

impl Global for Palette {}

impl Palette {
    /// Texte posé sur un fond plein de la couleur du fil ou de l'accent.
    pub fn on_ink(&self) -> Hsla {
        if self.dark { self.chrome.alpha(1.) } else { self.raised }
    }
}

fn hex(color: u32) -> Hsla {
    rgb(color).into()
}

fn veil(color: u32, alpha: f32) -> Hsla {
    hex(color).alpha(alpha)
}

const NIGHT: fn() -> Palette = || Palette {
    dark: true,
    // Le flou sombre de Windows est un gris moyen (0x525252 mesuré) : il faut un voile dense pour rester sombre.
    chrome: veil(0x05080B, 0.9),
    surface: veil(0xC4DCE9, 0.04),
    raised: hex(0x15191E),
    line: veil(0xC4DCE9, 0.1),
    ink: hex(0xF3F6F8),
    ink2: hex(0xB9C5CE),
    ink3: hex(0x8A98A5),
    hover: veil(0xC4DCE9, 0.075),
    select: veil(0x4CC2FF, 0.2),
    fil: hex(0xFF5C7C),
    accent: hex(0x4CC2FF),
    danger: hex(0xFF6A5C),
};

const DAY: fn() -> Palette = || Palette {
    dark: false,
    chrome: veil(0xE6EDF0, 0.6),
    surface: veil(0xFFFFFF, 0.62),
    raised: hex(0xFDFEFE),
    line: veil(0x10242F, 0.1),
    ink: hex(0x14262F),
    ink2: hex(0x425863),
    ink3: hex(0x5A707C),
    hover: veil(0x10242F, 0.05),
    select: veil(0x0A74D0, 0.16),
    fil: hex(0xD12B52),
    accent: hex(0x0A6CC4),
    danger: hex(0xC42B1C),
};

pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

/// Les couleurs de la vue Espace : celles d'Ariane, ou la nuit si le fond étoilé est demandé.
pub fn space(cx: &App) -> Palette {
    if Settings::get(cx).sky { night_sky() } else { palette(cx) }
}

/// La nuit, même quand Ariane est claire.
pub fn night_sky() -> Palette {
    Palette {
        dark: true,
        chrome: hex(0x05071A),
        surface: veil(0x070A20, 0.86),
        raised: hex(0x12173A),
        line: veil(0xAAB8FF, 0.14),
        ink: hex(0xF4F6FF),
        ink2: hex(0xBCC5EC),
        ink3: hex(0x8D97C6),
        hover: veil(0xAAB8FF, 0.12),
        select: veil(0x6F90FF, 0.36),
        accent: hex(0xFFC45E),
        ..NIGHT()
    }
}

/// Une teinte vive par nature de fichier, accordée à son icône.
pub fn kind_color(kind: Kind, cx: &App) -> Hsla {
    kind_tint(kind, palette(cx).dark)
}

pub fn kind_tint(kind: Kind, dark: bool) -> Hsla {
    hex(match (kind, dark) {
        (Kind::Folder, true) => 0xFFC247,
        (Kind::Folder, false) => 0xD68A00,
        (Kind::Image, true) => 0xC98BFF,
        (Kind::Image, false) => 0x9A45DC,
        (Kind::Video, true) => 0xFF6F96,
        (Kind::Video, false) => 0xD6336C,
        (Kind::Audio, true) => 0x3FDDA6,
        (Kind::Audio, false) => 0x0F9A6E,
        (Kind::Document, true) => 0x5CB2FF,
        (Kind::Document, false) => 0x2378D6,
        (Kind::Code, true) => 0x9B8CFF,
        (Kind::Code, false) => 0x6A52EC,
        (Kind::Archive, true) => 0xFF9350,
        (Kind::Archive, false) => 0xD9601B,
        (Kind::App, true) => 0x46CFF4,
        (Kind::App, false) => 0x0A8BBD,
        (Kind::Other, true) => 0x8AA0AD,
        (Kind::Other, false) => 0x6A7F8A,
    })
}

/// Demande à Windows le flou de derrière la fenêtre, clair ou sombre comme Ariane.
pub fn backdrop(window: &Window, cx: &App) {
    let blur = !Settings::get(cx).performance;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        ariane_core::win::backdrop(handle.hwnd.get(), palette(cx).dark, blur);
    }
}

pub fn apply(cx: &mut App) {
    let (mode, light) = (Settings::get(cx).theme, Settings::get(cx).performance);
    cx.set_reduce_motion(light);
    let system = matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
    let dark = match mode {
        Mode::System => system,
        Mode::Light => false,
        Mode::Dark => true,
    };
    let mut p = if dark { NIGHT() } else { DAY() };
    if light {
        p.chrome = p.chrome.alpha(1.);
    }
    cx.set_global(p);
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |theme| {
        theme.font_family = "Segoe UI Variable Text".into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(14.);
        theme.radius = px(7.);
        theme.radius_lg = px(14.);
        // Le voile est peint une seule fois, par la fenêtre.
        theme.background = transparent_black();
        theme.foreground = p.ink;
        theme.popover = p.raised;
        theme.popover_foreground = p.ink;
        theme.border = p.line;
        theme.input = p.line;
        theme.ring = p.accent;
        theme.caret = p.fil;
        theme.selection = p.fil.opacity(0.3);
        theme.primary = p.accent;
        theme.primary_hover = p.accent.opacity(0.88);
        theme.primary_active = p.accent.opacity(0.76);
        theme.primary_foreground = p.on_ink();
        theme.button_primary = theme.primary;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.accent = p.hover;
        theme.accent_foreground = p.ink;
        theme.secondary = p.hover;
        theme.secondary_hover = p.select;
        theme.secondary_active = p.select;
        theme.secondary_foreground = p.ink;
        theme.muted = p.hover;
        theme.muted_foreground = p.ink2;
        theme.title_bar = transparent_black();
        theme.title_bar_border = transparent_black();
        theme.scrollbar = transparent_black();
        theme.scrollbar_thumb = p.ink3.opacity(0.45);
        theme.scrollbar_thumb_hover = p.ink3.opacity(0.8);
        theme.drag_border = p.fil;
    });
}

/// Barre de remplissage d'un disque : bleu vers violet, puis ambre et rouge quand la place manque.
pub fn gauge(share: f32, height: f32, cx: &App) -> Div {
    let p = palette(cx);
    let (from, to) = match share {
        s if s > 0.92 => (kind_color(Kind::Archive, cx), p.danger),
        s if s > 0.8 => (kind_color(Kind::Folder, cx), kind_color(Kind::Archive, cx)),
        _ => (p.accent, kind_color(Kind::Code, cx)),
    };
    let fill = linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.));
    let radius = px(height / 2.);
    div()
        .w_full()
        .h(px(height))
        .rounded(radius)
        .bg(p.line)
        .child(div().h_full().rounded(radius).w(relative(share.clamp(0.02, 1.))).bg(fill))
}
