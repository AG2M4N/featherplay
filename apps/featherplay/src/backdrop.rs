//! The window's background (Settings › Window › Background, Windows 11 22H2 and later): Solid,
//! or a system backdrop that DWM draws under the window (`featherplay_platform::window::
//! backdrop`), which the sidebar and the top row show raw and the page under one layer
//! (`Theme.page-layer`, `ui/theme.slint`). A pick shows at once, on either renderer. With
//! Windows' Transparency effects off, or a contrast theme on, the window shows Solid until
//! they change (the first says so under the row). Nothing runs per frame: DWM draws the
//! material.

use featherplay_platform::window::Backdrop as Material;
use featherplay_store::Backdrop;
use slint::ComponentHandle;

use crate::app::NativeWindow;
use crate::ui::{AppWindow, SettingsData, Theme};

/// The chips in the page's order, which `Theme.backdrop` and `SettingsData.backdrop` number.
pub const CHOICES: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::MicaAlt];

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
    }
}

/// The window has been made, hidden: its ground before the first frame, in the order a pick
/// of Background sets it. Blur-behind off first (`opaque`: winit turned it on for a
/// see-through window), then the caption's dark or light mode, which picks the material's
/// variant, then the saved background. With blur-behind turned off after the backdrop went
/// in, the window started on the frame's plain colour until Background was picked again.
/// Background is offered where the system has backdrops; Solid touches nothing more.
pub fn install(ui: &AppWindow, window: &dyn NativeWindow, setting: Backdrop) {
    if let Err(e) = window.opaque() {
        log!("opaque window: {e}");
    }
    crate::title_bar::colours(ui, window);
    ui.global::<SettingsData>()
        .set_offer_backdrop(window.backdrop_conditions().0);
    if setting != Backdrop::Solid {
        apply(ui, Some(window), setting);
    }
}

/// Shows `setting` now, and again when Windows' colours or Transparency effects change
/// (`when_colours_change`). Without a window of its own (`None`: tests, snapshots) it's Solid.
/// The caption's colours follow (`title_bar::colours`), and the whole window repaints: every
/// pixel's alpha changes.
pub fn apply(ui: &AppWindow, window: Option<&dyn NativeWindow>, setting: Backdrop) {
    let (offered, transparency, contrast) =
        window.map_or((false, false, false), |w| w.backdrop_conditions());
    let mut material = shown(setting, offered, transparency, contrast);
    let theme = ui.global::<Theme>();
    let was = theme.get_backdrop();
    if let Some(w) = window
        && offered
        && (material.is_some() || was != 0)
        && let Err(e) = w.backdrop(material)
    {
        log!("background: {e}");
        material = None;
    }
    let now = material.map_or(0, |m| match m {
        Material::Mica => 1,
        Material::MicaAlt => 2,
    });
    ui.global::<SettingsData>()
        .set_transparency_off(offered && setting != Backdrop::Solid && !transparency);
    if now == was {
        return;
    }
    log!("background: {material:?}");
    show(ui, now);
    if let Some(w) = window {
        crate::title_bar::colours(ui, w);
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
