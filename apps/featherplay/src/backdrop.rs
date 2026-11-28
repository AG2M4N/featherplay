//! The window's background (Settings › Window › Background, Windows 11 22H2 and later): Solid,
//! or a system backdrop that DWM draws under the window (`featherplay_platform::window::
//! backdrop`), which the sidebar and the top row show raw and the page under one layer
//! (`Theme.page-layer`, `ui/theme.slint`). A pick shows at once, on either renderer. With
//! Windows' Transparency effects off, or a contrast theme on, the window shows Solid until
//! they change (the first says so under the row). Nothing runs per frame: DWM draws the
//! material.

use featherplay_platform::window::{self, Backdrop as Material, Handle};
use featherplay_platform::{Feature, supports};
use featherplay_store::Backdrop;
use slint::ComponentHandle;

use crate::ui::{AppWindow, SettingsData, Theme};

/// The chips in the page's order, which `Theme.backdrop` and `SettingsData.backdrop` number.
pub const CHOICES: [Backdrop; 4] = [
    Backdrop::Solid,
    Backdrop::Mica,
    Backdrop::MicaAlt,
    Backdrop::Acrylic,
];

/// `b`'s place in `CHOICES`.
pub fn index(b: Backdrop) -> i32 {
    CHOICES.iter().position(|&c| c == b).unwrap_or(0) as i32
}

/// What DWM is to draw for `setting`: none on Solid, where the system has no backdrops
/// (`offered`), with Windows' Transparency effects off, or under a contrast theme, whose
/// colours must stay as they are.
pub fn shown(
    setting: Backdrop,
    offered: bool,
    transparency: bool,
    contrast: bool,
) -> Option<Material> {
    if !offered || !transparency || contrast {
        return None;
    }
    match setting {
        Backdrop::Solid => None,
        Backdrop::Mica => Some(Material::Mica),
        Backdrop::MicaAlt => Some(Material::MicaAlt),
        Backdrop::Acrylic => Some(Material::Acrylic),
    }
}

/// The window has been made: Background is offered where the system has backdrops, and the
/// saved one goes under the window. Solid touches nothing, as before the setting.
pub fn install(ui: &AppWindow, h: Handle, setting: Backdrop) {
    ui.global::<SettingsData>()
        .set_offer_backdrop(supports(Feature::Backdrop));
    if setting != Backdrop::Solid {
        apply(ui, Some(h), setting);
    }
}

/// Shows `setting` now, and again when Windows' colours or Transparency effects change
/// (`when_colours_change`). Without a window of its own (`h` is `None`: tests, snapshots) it's
/// Solid. The caption's colours follow (`title_bar::colours`), and the whole window repaints:
/// every pixel's alpha changes.
pub fn apply(ui: &AppWindow, h: Option<Handle>, setting: Backdrop) {
    let offered = h.is_some() && supports(Feature::Backdrop);
    let transparency = offered && window::transparency_effects();
    let mut material = shown(setting, offered, transparency, window::contrast().is_some());
    let theme = ui.global::<Theme>();
    let was = theme.get_backdrop();
    if let Some(h) = h
        && offered
        && (material.is_some() || was != 0)
        && let Err(e) = window::backdrop(h, material)
    {
        log!("background: {e}");
        material = None;
    }
    let now = material.map_or(0, |m| match m {
        Material::Mica => 1,
        Material::MicaAlt => 2,
        Material::Acrylic => 3,
    });
    ui.global::<SettingsData>()
        .set_transparency_off(offered && setting != Backdrop::Solid && !transparency);
    if now == was {
        return;
    }
    log!("background: {material:?}");
    show(ui, now);
    if let Some(h) = h {
        crate::title_bar::colours(ui, h);
    }
}

/// The window shows backdrop `now` (`Theme.backdrop`'s number): the whole window repaints,
/// as every pixel's alpha changes, and on the GPU the bitmap under its frames is cleared
/// (`clear_under`).
pub fn show(ui: &AppWindow, now: i32) {
    ui.global::<Theme>().set_backdrop(now);
    clear_under();
    crate::repaint::all(ui.window());
}

/// On a system backdrop, a GPU surface's frames are see-through, and DWM composes them over
/// the window's own bitmap: what GDI or the processor last put there (a frame drawn before a
/// switch to the GPU, a restore's ground) would show through every frame, a still ghost of
/// it. While the window shows a backdrop and draws on the GPU, that bitmap is cleared, each
/// time either starts: a new GPU surface (`app::drawn_with`) or a backdrop picked (`show`).
/// On Solid the frames are opaque and hide it, and the processor's frames are the bitmap.
pub fn clear_under() {
    let Some(ctx) = crate::app::Ctx::get() else {
        return;
    };
    let (Some(ui), Some(native)) = (ctx.window(), ctx.native()) else {
        return;
    };
    if ui.global::<Theme>().get_see_through()
        && crate::app::draws_on_gpu()
        && let Err(e) = native.paint(None)
    {
        log!("background: clearing the window's bitmap: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backdrop_shows_only_where_windows_can_draw_it() {
        let mica = Some(Material::Mica);
        assert_eq!(shown(Backdrop::Mica, true, true, false), mica);
        assert_eq!(
            shown(Backdrop::MicaAlt, true, true, false),
            Some(Material::MicaAlt)
        );
        assert_eq!(
            shown(Backdrop::Acrylic, true, true, false),
            Some(Material::Acrylic)
        );
        assert_eq!(shown(Backdrop::Solid, true, true, false), None);
        // Not offered (Windows 10, before 22H2, Linux), transparency effects off, a contrast
        // theme: Solid.
        assert_eq!(shown(Backdrop::Mica, false, true, false), None);
        assert_eq!(shown(Backdrop::Mica, true, false, false), None);
        assert_eq!(shown(Backdrop::Mica, true, true, true), None);
        for (i, b) in CHOICES.into_iter().enumerate() {
            assert_eq!(index(b), i as i32);
        }
    }
}
