//! Window operations on a window's `Handle` (its AppKit `NSView` here). Most are stubs
//! still: the watches are made but never fire, the queries find nothing, and the title bar
//! keeps the system's look (`supports(Feature::TitleBarColour)` is false). The mini player
//! opens as an ordinary window (`supports(Feature::MiniPlayerPlacement)` is false), and
//! macOS brings a window forward by itself when the app is activated.

use raw_window_handle::RawWindowHandle;

pub use crate::common::window::*;

use crate::{Feature, Unsupported};

/// Where the pointer is on screen: not read here.
pub fn pointer() -> Option<(i32, i32)> {
    None
}

/// A point on the screen the user is working on: not known here.
pub fn active_point() -> Option<(i32, i32)> {
    None
}

/// A window, as the window functions take it: here its AppKit view. Made from the windowing
/// library's raw handle (`from_raw`); its `Debug` prints it in hex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle(usize);

impl Handle {
    /// The window `raw` names, if it's an AppKit view.
    pub fn from_raw(raw: RawWindowHandle) -> Option<Handle> {
        match raw {
            RawWindowHandle::AppKit(h) => Some(Handle(h.ns_view.as_ptr() as usize)),
            _ => None,
        }
    }
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NSView {:#x}", self.0)
    }
}
/// Always an error: `Feature::TitleBarColour` isn't supported here.
pub fn title_bar(_h: Handle, _dark: bool, _colours: Option<(Rgb, Rgb)>) -> Result<(), String> {
    Err(Unsupported(Feature::TitleBarColour).to_string())
}

/// What the app draws of the window buttons and the window: never asked for here, where the
/// system draws the title bar (`Feature::OwnTitleBar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionState {
    pub hover: Option<CaptionButton>,
    pub pressed: Option<CaptionButton>,
    pub active: bool,
    pub maximised: bool,
}

/// Always an error: `Feature::OwnTitleBar` isn't supported here; the system's title bar stays.
pub fn own_title_bar(
    _h: Handle,
    _on: bool,
    _bar: impl Fn() -> TitleBar + 'static,
    _changed: impl Fn(CaptionState) + 'static,
) -> Result<(), String> {
    Err(Unsupported(Feature::OwnTitleBar).to_string())
}

/// Always an error, as `own_title_bar`.
pub fn set_own_title_bar(_h: Handle, _on: bool) -> Result<(), String> {
    Err(Unsupported(Feature::OwnTitleBar).to_string())
}

/// No contrast theme is read here yet.
pub fn contrast() -> Option<Contrast> {
    None
}

/// Does nothing: the system's title bar has the window buttons.
pub fn caption_button(_h: Handle, _button: CaptionButton) {}

/// Nothing to do: the window is opaque already.
pub fn opaque(_h: Handle) -> Result<(), String> {
    Ok(())
}

/// Always an error: `Feature::Backdrop` is Windows 11's; the window keeps its own ground.
pub fn backdrop(_h: Handle, _backdrop: Option<Backdrop>) -> Result<(), String> {
    Err(Unsupported(Feature::Backdrop).to_string())
}

/// None here: no backdrop to let through.
pub fn transparency_effects() -> bool {
    false
}

/// Never calls back yet; each paint runs as it would without the watch.
pub fn repaint_when_invalidated(
    _h: Handle,
    _invalidated: impl Fn() + 'static,
    _around_paint: impl Fn(bool, &mut dyn FnMut()) + 'static,
    _wheel: impl Fn(i16) + 'static,
) -> Result<(), String> {
    Ok(())
}

/// Leaves the icon to the app bundle.
pub fn set_icon(_h: Handle, _scale: f32, _ico: &[u8]) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_colours_change(
    _h: Handle,
    _changed: impl Fn() + 'static,
    _handled: impl Fn() + 'static,
) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_minimised(_h: Handle, _changed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_displays_change(_h: Handle, _changed: impl Fn() + 'static) -> Result<(), String> {
    Ok(())
}

/// Never calls back yet.
pub fn when_sizing(_h: Handle, _changed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: the app's activation (a second launch, the Dock icon) brings its window
/// forward.
pub fn bring_forward(_h: Handle) {}

/// Does nothing yet.
pub fn minimise(_h: Handle) {}

/// Never calls back yet.
pub fn when_pressed(_h: Handle, _pressed: impl Fn(bool) + 'static) -> Result<(), String> {
    Ok(())
}

/// No window is known to be in front yet.
pub fn foreground() -> Option<Foreground> {
    None
}

/// A watch on presses anywhere on screen, which never fires here: there's no taskbar of the
/// app's to press, and a press on another window takes the focus from the mini player, which
/// closes it (winit's `Focused(false)`).
pub struct PressWatch {
    _none: (),
}

/// A watch that never fires (`PressWatch`).
pub fn watch_presses(_on_press: fn(&str)) -> Result<PressWatch, String> {
    Ok(PressWatch { _none: () })
}

/// Not known yet: never minimised.
pub fn is_minimised(_h: Handle) -> bool {
    false
}

/// Not known yet.
pub fn client_origin(_h: Handle) -> Option<(i32, i32)> {
    None
}

/// Not known yet: no frame.
pub fn frame_insets(_scale: f32) -> ScreenRect {
    (0, 0, 0, 0)
}

/// Never calls back yet.
pub fn when_taskbar_button(_h: Handle, _created: impl Fn() + 'static) -> Result<(), String> {
    Ok(())
}

/// Where the taskbar is: never known here, so the mini player goes by the click alone.
pub fn taskbar() -> Option<Taskbar> {
    None
}

/// The work area of the monitor at a point: not read here.
pub fn work_area_at(_x: i32, _y: i32) -> Option<(ScreenRect, f32)> {
    None
}

/// The monitors: not read here, so a saved place isn't checked against them.
pub fn monitors() -> Vec<Monitor> {
    Vec::new()
}

/// Not needed here: a window made maximised (winit's attribute) is mapped so by the window
/// manager or compositor, without showing first.
pub fn maximise_quietly(_h: Handle, _normal: Option<ScreenRect>) -> Result<(u32, u32), String> {
    Err("made maximised by its attributes on macOS".into())
}

/// Nothing to do: the window draws in software here, and its surface stays while hidden.
pub fn fill(_h: Handle, _colour: Option<Rgb>) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: a window is never shown before it's maximised here (`maximise_quietly`).
pub fn cloak(_h: Handle, _cloaked: bool) -> Result<(), String> {
    Ok(())
}

/// Not kept anywhere an app can read it: `None`, and the app reads the window's own bounds
/// while it's on screen and not maximised.
pub fn restored_bounds(_h: Handle) -> Option<Restored> {
    None
}

/// Nothing to do: winit sets whether the window lets clicks through.
pub fn layered_opaque(_h: Handle) -> Result<(), String> {
    Ok(())
}

/// Nothing to do: the system draws its own border.
pub fn popup_border(_h: Handle, _colour: Rgb) -> Result<(), String> {
    Ok(())
}

/// Animations on, as on Windows when the setting can't be read.
pub fn animations_enabled() -> bool {
    true
}
