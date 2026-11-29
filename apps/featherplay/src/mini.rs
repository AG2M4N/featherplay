//! The tray's mini player (`ui/mini_player.slint`): a left click on the tray icon opens it
//! over the notification area, another click, Escape or a click elsewhere closes it.
//! Pinned (its pin button), a click elsewhere, the tray icon's menu and showing the main
//! window leave it open: it stays on top (the window always is), its × closes it and a press
//! off its controls drags it. The pin lasts for that opening: every mini player opens
//! unpinned, at the tray. Unpinned with a click that brought it from behind another window,
//! it closes, as it would have had it been unpinned all along. Where the desktop has no tray
//! (Linux without one), the bar's mini player button and Ctrl+M open and close it the same
//! way, above the button (`toggle_from_bar`).
//!
//! Unpinned, it also watches which window is in front, four times a second: opened from the
//! hidden icons' flyout (^), it never gets the activation, so it can't lose it either. And
//! it hears every press on screen: one on the taskbar closes it, even with the taskbar
//! already in front, where the window in front doesn't change.
//!
//! On Linux neither watch sees anything: unpinned, the mini player closes when the focus
//! goes elsewhere. On X11 it opens by the tray icon as on Windows; Wayland lets no app place
//! its windows or learn where the icon is, so there it's an ordinary window in the desktop's
//! frame, wherever the desktop puts it (`popup::placed`).
//!
//! The window exists only while it shows: `open` creates it (a few milliseconds) and `close`
//! drops it, so a closed mini player costs nothing, no window and no timer. While open it
//! mirrors the main window's `Player` and `Theme` globals (each window has its own) on every
//! state change and on the bar's tick (`bar::next_step`), the cover colours on every step of a
//! song change's crossfade (`follow_changed`), and its buttons go through the main
//! window's `Player` callbacks, the same path as the bar's (`popup`). It never touches the
//! main window's visibility, page or size; only "Open featherplay" shows it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use featherplay_platform::window::{self, Handle};
use slint::ComponentHandle;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};

use crate::app::{self, Ctx};
use crate::ui::{AppWindow, MiniData, MiniPlayer, Player, SettingsData, Theme};
use crate::ui_bridge::shown_duration;
use crate::{chrome, popup, shell};

/// The window's size in logical pixels.
pub const SIZE: (f32, f32) = (340.0, 170.0);
/// The cover's size in logical pixels.
const COVER: u32 = 64;
/// A click on the tray icon takes the activation from an open mini player, which closes;
/// the click itself arrives just after and must not open it again.
const REOPEN_GUARD: Duration = Duration::from_millis(400);
/// How often the open, unpinned mini player looks at the window in front.
pub const POLL: Duration = Duration::from_millis(250);

pub use featherplay_platform::window::Foreground;

/// The window classes whose coming to the front doesn't close the mini player: the shell's
/// own, which take the foreground on the way to it, and the tray icon's menu. Seen on
/// Windows 11 (build 26300): the taskbar (`Shell_TrayWnd`, `Shell_SecondaryTrayWnd` on
/// other screens), the hidden icons' flyout (`TopLevelWindowForOverflowXamlIsland`; Windows
/// 10's is `NotifyIconOverflowWindow`), and Explorer's `ForegroundStaging`, which holds the
/// foreground for a moment while it hands it on. tray-icon's own window (`tray_icon_app`)
/// takes the foreground while its menu (`#32768`) shows.
///
/// The taskbar stays neutral here, as the shell hands the foreground through it on the way
/// to the mini player; a press on it closes the mini player instead (`closes_on_press`).
const NEUTRAL: [&str; 7] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "ForegroundStaging",
    "tray_icon_app",
    "#32768",
];

/// The taskbar's window classes (`Shell_SecondaryTrayWnd` on other screens): a press on it,
/// anywhere (Start, an app's button, the tray, empty space), closes the mini player.
const TASKBAR: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

struct Mini {
    ui: MiniPlayer,
    cover_url: RefCell<String>,
    /// The last press on it is what brought it to the front (`pressed`).
    pressed_from_behind: Cell<bool>,
    /// Its window's handle, once it shows on screen (none on the offscreen platform).
    handle: Cell<Option<Handle>>,
    /// Looks at the window in front every `POLL`, while it's unpinned (`watch`).
    poll: slint::Timer,
    /// The window in front when the poll last looked.
    front: Cell<Option<Handle>>,
    /// Hears every press on screen while it shows unpinned (`listen`).
    presses: RefCell<Option<window::PressWatch>>,
}

thread_local! {
    static MINI: RefCell<Option<Rc<Mini>>> = const { RefCell::new(None) };
    /// When the mini player last closed on its own (lost activation, Escape, the poll).
    static DISMISSED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// What the poll reads the window in front with: Windows', or a test's.
    static READ_FOREGROUND: Cell<fn() -> Option<Foreground>> =
        const { Cell::new(window::foreground) };
}

/// Has the foreground poll read the window in front with `read` from now on: the offscreen
/// platform has no windows of its own in front, and tests put theirs there.
pub fn read_foreground_with(read: fn() -> Option<Foreground>) {
    READ_FOREGROUND.set(read);
}

/// Whether the foreground poll runs: only while the mini player shows, unpinned.
pub fn polls() -> bool {
    MINI.with_borrow(|m| m.as_ref().is_some_and(|m| m.poll.running()))
}

/// Whether the mini player shows.
pub fn is_open() -> bool {
    MINI.with_borrow(Option::is_some)
}

/// Whether the mini player shows, pinned.
fn is_pinned() -> bool {
    MINI.with_borrow(|m| {
        m.as_ref()
            .is_some_and(|m| m.ui.global::<MiniData>().get_pinned())
    })
}

/// A left click on the tray icon at `(x, y)` (physical screen pixels): opens the mini
/// player there, or closes it.
pub fn toggle(x: i32, y: i32) {
    if is_open() {
        close();
        return;
    }
    if DISMISSED.take().is_some_and(|t| t.elapsed() < REOPEN_GUARD) {
        return;
    }
    let Some(ctx) = Ctx::get() else { return };
    if let Err(e) = open(&ctx, x, y) {
        log!("mini player: {e}");
        close();
    }
}

/// The bar's mini player button (or Ctrl+M), shown where the desktop has no tray: toggles
/// the mini player as a click on the tray icon does, above the button, whose top centre is
/// at `(x, y)` in `window` (logical pixels).
pub fn toggle_from_bar(window: &slint::Window, x: f32, y: f32) {
    let scale = window.scale_factor();
    // The window's content on screen: winit's inner position (the frame's title bar is
    // above it), else Slint's.
    let (left, top) = window
        .with_winit_window(|w| w.inner_position().ok().map(|p| (p.x, p.y)))
        .flatten()
        .unwrap_or_else(|| {
            let p = window.position();
            (p.x, p.y)
        });
    toggle(
        left + (x * scale).round() as i32,
        top + (y * scale).round() as i32,
    );
}

/// Builds the mini player with the main window's state, without showing it: `open` places
/// and shows it, the snapshot and the render tests take it as it is.
pub fn create(ctx: &Rc<Ctx>) -> Result<MiniPlayer, String> {
    let main = ctx.window().ok_or("no main window")?;
    let ui = popup::creating(|| {
        MiniPlayer::new().inspect(|ui| {
            let data = ui.global::<MiniData>();
            data.set_framed(popup::framed());
            data.set_active(true);
            ui.window()
                .set_size(slint::LogicalSize::new(SIZE.0, SIZE.1));
        })
    })
    .map_err(|e| format!("window: {e}"))?;
    wire(&ui, &main);
    let mini = Rc::new(Mini {
        ui: ui.clone_strong(),
        cover_url: RefCell::new(String::new()),
        pressed_from_behind: Cell::new(false),
        handle: Cell::new(None),
        poll: slint::Timer::default(),
        front: Cell::new(None),
        presses: RefCell::new(None),
    });
    // Registered first: a cover already decoded arrives inside `sync`.
    MINI.with_borrow_mut(|m| *m = Some(mini.clone()));
    sync(ctx, &mini, &main);
    // The bar's clock stops while the main window shows nothing: it ticks again for this.
    crate::bar::showing(ctx);
    crate::follow::showing(ctx);
    watch(&mini);
    Ok(ui)
}

/// Opens the mini player for a click at `(x, y)` (physical screen pixels): above the
/// taskbar's notification area, or beside a taskbar on the left or right. On Wayland, as an
/// ordinary window wherever the desktop puts it (`popup::placed`), and so it is when no
/// monitor is known at the click (macOS tells the screens only on its main thread), as the
/// quick search does.
pub fn open(ctx: &Rc<Ctx>, x: i32, y: i32) -> Result<(), String> {
    let started = Instant::now();
    let ui = create(ctx)?;
    let border = popup::border(&ui.global::<Theme>());
    let known = featherplay_platform::window::work_area_at(x, y).is_some();
    let at = if popup::placed() && known {
        let (left, top) = popup::show_at(&ui, (x, y), SIZE)?;
        format!("at {left},{top}")
    } else {
        popup::show_unplaced(ui.window())?;
        "where the desktop put it".to_string()
    };
    // Winit makes the window on a later turn of the loop: what needs its handle waits for it.
    let native = ctx.native();
    shell::when_handle(
        &ui,
        move |ui, handle| {
            popup::dress(handle, border);
            let theme = ui.global::<Theme>();
            let was = theme.get_backdrop();
            crate::backdrop::apply_popup(
                &theme,
                handle,
                native.as_deref(),
                crate::pages::settings::backdrop(),
                crate::pages::settings::frosted_glass(),
            );
            // Winit resets DWMWA_USE_IMMERSIVE_DARK_MODE to Windows' app mode on every
            // WM_SETTINGCHANGE; put the app's own theme back right afterwards.
            let weak = ui.as_weak();
            if let Err(e) = window::when_colours_change(
                handle,
                || {},
                move || {
                    if let Some(ui) = weak.upgrade() {
                        let _ = window::dark_mode(handle, ui.global::<Theme>().get_dark());
                    }
                },
            ) {
                log!("mini player: colours hook: {e}");
            }
            if theme.get_backdrop() != was {
                crate::repaint::all(ui.window());
            }
            window::bring_forward(handle);
            // `bring_forward` gives it the activation on Windows; elsewhere winit asks the window
            // manager for it (on X11; Wayland lets only the desktop decide).
            if cfg!(not(windows)) {
                ui.window().with_winit_window(|w| w.focus_window());
            }
            window_ready(handle);
            if let Err(e) = window::when_pressed(handle, pressed) {
                log!("mini player: presses: {e}");
            }
        },
        |_| log!("mini player: its window never came"),
    );
    log!(
        "mini player opened {at} ({:.1} ms)",
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// The open mini player's window exists now, with handle `handle`: the poll can tell it from
/// other windows, and unpinned, it hears presses on screen.
fn window_ready(handle: Handle) {
    MINI.with_borrow(|m| {
        if let Some(mini) = m {
            mini.handle.set(Some(handle));
            if !mini.ui.global::<MiniData>().get_pinned() {
                listen(mini);
            }
        }
    });
}

/// Gives the open mini player window handle `handle` without listening for presses: the
/// offscreen platform has no handles, and the poll judges nothing without one.
#[doc(hidden)]
pub fn own_window_for_tests(handle: Handle) {
    MINI.with_borrow(|m| {
        if let Some(mini) = m {
            mini.handle.set(Some(handle));
        }
    });
}

/// Closes and drops the mini player, if it shows.
pub fn close() {
    let Some(mini) = MINI.with_borrow_mut(Option::take) else {
        return;
    };
    let _ = mini.ui.hide();
    crate::bar::stop_timer_if_hidden();
}

/// Closes the mini player unless it's pinned: the tray icon's menu opens, or the main window
/// shows.
pub fn close_unpinned() {
    if !is_pinned() {
        close();
    }
}

/// The player changed: the open mini player shows it.
pub fn update(ctx: &Rc<Ctx>) {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    if let Some(main) = ctx.window() {
        sync(ctx, &mini, &main);
    }
}

/// The bar's tick while sound plays: the progress line moves on, and on a new `second` the
/// time too.
pub fn tick(at: Duration, second: bool) {
    MINI.with_borrow(|m| {
        if let Some(mini) = m {
            let p = mini.ui.global::<Player>();
            p.set_line_s(at.as_secs_f32());
            if second {
                p.set_position_s(at.as_secs_f32());
                p.set_elapsed(shown_duration(at));
            }
        }
    });
}

/// The open mini player's seek line's length in physical pixels (`Player.line-px`), 0 closed.
pub fn line_px() -> f32 {
    MINI.with_borrow(|m| {
        m.as_ref()
            .map_or(0.0, |mini| mini.ui.global::<Player>().get_line_px())
    })
}

fn wire(ui: &MiniPlayer, main: &AppWindow) {
    let player = ui.global::<Player>();
    popup::wire_player(&player, main, || {
        if let Some(ctx) = Ctx::get() {
            update(&ctx);
        }
    });
    // A seek on its line goes the bar's way, and shows here at once.
    let m = main.as_weak();
    player.on_seek(move |fraction| {
        let Some(main) = m.upgrade() else { return };
        main.global::<Player>().invoke_seek(fraction);
        if let Some(ctx) = Ctx::get() {
            update(&ctx);
        }
    });
    // Not for me as the tray icon menu's: toast and Undo when the window is on screen, else
    // just rated and skipped; on a song it shows disliked, it takes the dislike off.
    player.on_not_for_me(|| {
        if let Some(ctx) = Ctx::get() {
            crate::not_for_me::from_mini(&ctx);
        }
    });

    let data = ui.global::<MiniData>();
    // Both close the window from inside its own callbacks: the next turn of the loop does.
    data.on_open_app(|| {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(ctx) = Ctx::get() {
                app::show_window(&ctx);
            }
        });
    });
    data.on_dismiss(|| dismiss("Escape or its ×"));
    data.on_activation_lost(activation_lost);
    data.on_toggle_pin(toggle_pin);
    let weak = ui.as_weak();
    data.on_drag(move || {
        let Some(ui) = weak.upgrade() else { return };
        // Windows moves it from here until the button is released.
        if let Some(Err(e)) = ui.window().with_winit_window(|w| w.drag_window()) {
            log!("mini player: drag: {e}");
        }
    });
    // Winit's word on the activation, should the focus have left the key scope. Only a focus
    // it had can be lost: on X11, winit reports a new window unfocused before the window
    // manager has given it anything (seen in WSLg), which would close it as it opens.
    let had_focus = Cell::new(false);
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, ev| {
        match ev {
            winit::event::WindowEvent::Focused(true) => {
                had_focus.set(true);
                if let Some(ui) = weak.upgrade() {
                    ui.global::<MiniData>().set_active(true);
                }
            }
            winit::event::WindowEvent::Focused(false) if had_focus.get() => {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<MiniData>().set_active(false);
                }
                activation_lost();
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Another window took the activation: a flyout closes, a pinned mini player stays.
fn activation_lost() {
    if !is_pinned() {
        dismiss("another window took the activation");
    }
}

/// The pin button: pins or unpins the open mini player, for this opening. Unpinned from
/// behind another window (the click on the pin brought it forward), it closes: the user had
/// moved on, and unpinned all along, it would have closed then.
fn toggle_pin() {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    let data = mini.ui.global::<MiniData>();
    let pinned = !data.get_pinned();
    data.set_pinned(pinned);
    if pinned {
        mini.poll.stop();
        mini.presses.take();
    } else if mini.pressed_from_behind.take() {
        dismiss("unpinned from behind another window");
    } else {
        watch(&mini);
    }
}

/// Starts the foreground poll from the window in front now, and listens for presses:
/// unpinned, the mini player closes once another app comes to the front (`moved_away`) or
/// the taskbar is pressed (`closes_on_press`).
fn watch(mini: &Mini) {
    mini.front.set(READ_FOREGROUND.get()().map(|f| f.window));
    mini.poll
        .start(slint::TimerMode::Repeated, POLL, look_at_the_front);
    listen(mini);
}

/// Hears every press on screen from now on, once the mini player shows on screen (the
/// offscreen platform has no screen to press). Pinning or closing it stops that.
fn listen(mini: &Mini) {
    if mini.handle.get().is_none() || mini.presses.borrow().is_some() {
        return;
    }
    match window::watch_presses(pressed_on) {
        Ok(watch) => {
            log!("mini player: listening for presses");
            *mini.presses.borrow_mut() = Some(watch);
        }
        Err(e) => log!("mini player: presses on screen: {e}"),
    }
}

/// A press somewhere on screen, on a top-level window of class `class`. Windows calls this
/// from the UI thread's message loop and it can't unwind, so it only reads `MINI`: nothing
/// may hold `MINI` mutably while it pumps messages.
fn pressed_on(class: &str) {
    log!("mini player: a press on {class:?}");
    if closes_on_press(class) {
        dismiss("a press on the taskbar");
    }
}

/// Whether a press on a top-level window of class `class` closes the unpinned mini player:
/// one on the taskbar does. With the mini player in front, that press takes the activation
/// from it anyway; opened from the flyout, the taskbar is already in front and stays there,
/// so the poll can't see it. A press on the tray icon closes it before the click arrives,
/// which then doesn't open it again (`REOPEN_GUARD`). Presses elsewhere are the poll's and
/// the activation's to judge: the mini player itself, the flyout, the tray icon's menu.
fn closes_on_press(class: &str) -> bool {
    TASKBAR.contains(&class)
}

/// One round of the foreground poll.
fn look_at_the_front() {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    let front = READ_FOREGROUND.get()();
    let mut last = mini.front.get();
    let away = moved_away(front.as_ref(), mini.handle.get(), &mut last);
    mini.front.set(last);
    if away {
        mini.poll.stop();
        dismiss("another window came to the front");
    }
}

/// Whether the window in front, `front`, means the user has moved on from the mini player
/// (window `own`), given the one in front when the poll last looked (`last`, updated).
///
/// Only a change counts: whatever was in front when the poll started (the taskbar, the
/// hidden icons' flyout the click came from, an app that kept the foreground) leaves it
/// open. A change to the mini player itself, to a `NEUTRAL` shell window (the flyout
/// handing the foreground to the taskbar as it closes, a second click on the tray icon,
/// which then toggles it) or to no window at all (Windows between two) leaves it open too.
/// Any other window, an app or the desktop (`Progman`, `WorkerW`), closes it.
fn moved_away(front: Option<&Foreground>, own: Option<Handle>, last: &mut Option<Handle>) -> bool {
    // Until its own window is known (winit makes it after `show` returns), the mini player
    // coming to the front can't be told from another app: nothing is judged, or taken as seen.
    let (Some(front), Some(own)) = (front, own) else {
        return false;
    };
    if *last == Some(front.window) {
        return false;
    }
    *last = Some(front.window);
    front.window != own && !NEUTRAL.contains(&front.class.as_str())
}

/// A mouse button, finger or pen went down on the open mini player; `from_behind` when that
/// press is what brought it to the front (`window::when_pressed`). The window is in front by
/// the time a click's callback runs either way, so this is how the pin tells the two apart.
pub fn pressed(from_behind: bool) {
    MINI.with_borrow(|m| {
        if let Some(mini) = m {
            mini.pressed_from_behind.set(from_behind);
        }
    });
}

/// Closes the open mini player for `why`, which the log keeps.
fn dismiss(why: &str) {
    if !is_open() {
        return;
    }
    log!("mini player closes: {why}");
    DISMISSED.set(Some(Instant::now()));
    let _ = slint::invoke_from_event_loop(close);
}

/// The theme flipped (`follow::theme_changed`, once the main window's switch has started):
/// the open mini player takes the new theme with the switch where the main window has it,
/// its border too, rather than at the player's next change.
pub fn theme_changed(ctx: &Rc<Ctx>) {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    let Some(main) = ctx.window() else { return };
    sync_theme(&mini, &main);
    let own = mini.ui.global::<Theme>();
    popup::sync_switch(&main.global::<Theme>(), &own);
    if let Some(handle) = mini.handle.get() {
        let _ = chrome::popup_border(handle, popup::border(&own));
        let was = own.get_backdrop();
        crate::backdrop::apply_popup(
            &own,
            handle,
            ctx.native().as_deref(),
            crate::pages::settings::backdrop(),
            crate::pages::settings::frosted_glass(),
        );
        if own.get_backdrop() != was {
            crate::repaint::all(mini.ui.window());
        }
    }
}

/// The background or frosted glass setting, or Transparency effects, changed: update the open
/// mini player's system backdrop and frosted flag live.
pub fn backdrop_changed() {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    let Some(ctx) = Ctx::get() else { return };
    let own = mini.ui.global::<Theme>();
    let was_frosted = own.get_frosted();
    if let Some(main) = ctx.window() {
        own.set_frosted(main.global::<Theme>().get_frosted());
    }
    let mut changed = own.get_frosted() != was_frosted;
    if let Some(handle) = mini.handle.get() {
        let was = own.get_backdrop();
        crate::backdrop::apply_popup(
            &own,
            handle,
            ctx.native().as_deref(),
            crate::pages::settings::backdrop(),
            crate::pages::settings::frosted_glass(),
        );
        changed |= own.get_backdrop() != was;
    }
    if changed {
        crate::repaint::all(mini.ui.window());
    }
}

/// The main window's cover colours moved (`follow::show`: a step of a song change's
/// crossfade, or the new colours at once), or a theme switch took a step: the open mini
/// player shows them in the same turn. Once they've `settled` (and at each step of a
/// switch), its border follows too.
pub fn follow_changed(main: &Theme, settled: bool) {
    let Some(mini) = MINI.with_borrow(Clone::clone) else {
        return;
    };
    let own = mini.ui.global::<Theme>();
    popup::sync_follow(main, &own);
    popup::sync_switch(main, &own);
    if settled && let Some(handle) = mini.handle.get() {
        let _ = chrome::popup_border(handle, popup::border(&own));
    }
}

fn sync_theme(mini: &Mini, main: &AppWindow) {
    popup::sync_theme(
        &main.global::<Theme>(),
        &mini.ui.global::<Theme>(),
        main.global::<SettingsData>().get_appearance(),
    );
}

/// Copies the main window's theme and player into the mini player's own globals, and loads
/// its cover when the track's changed.
fn sync(ctx: &Rc<Ctx>, mini: &Mini, main: &AppWindow) {
    sync_theme(mini, main);
    let (from, to) = (main.global::<Player>(), mini.ui.global::<Player>());
    popup::sync_player(&from, &to);

    let url = if from.get_has_track() {
        from.get_cover_url().to_string()
    } else {
        String::new()
    };
    if *mini.cover_url.borrow() == url {
        return;
    }
    mini.cover_url.replace(url.clone());
    if url.is_empty() {
        mini.ui.global::<MiniData>().set_cover(Default::default());
    } else {
        load_cover(ctx, mini, url);
    }
}

/// A new scale (`Ctx::set_scale`): the open mini player's cover is asked for at it, the one
/// shown kept until it comes.
pub fn cover_again(ctx: &Ctx) {
    if let Some(mini) = MINI.with_borrow(Clone::clone) {
        let url = mini.cover_url.borrow().clone();
        if !url.is_empty() {
            load_cover(ctx, &mini, url);
        }
    }
}

/// Loads the mini player's cover at `url`; set if it's still the song's when it comes.
fn load_cover(ctx: &Ctx, mini: &Mini, url: String) {
    let weak = mini.ui.as_weak();
    let wanted = url.clone();
    ctx.covers.try_load(&wanted, COVER, move |img| {
        let Some(ui) = weak.upgrade() else { return };
        let still = MINI.with_borrow(|m| m.as_ref().is_some_and(|m| *m.cover_url.borrow() == url));
        if still {
            ui.global::<MiniData>().set_cover(img.unwrap_or_default());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: u32 = 0x1;
    const APP: u32 = 0x40;

    /// Window `n` (`OWN`, `APP`, another), as the poll tells them apart.
    fn w(n: u32) -> Handle {
        crate::shell::stand_in_handle(n)
    }

    fn front(n: u32, class: &str) -> Foreground {
        Foreground {
            window: w(n),
            class: class.into(),
        }
    }

    #[test]
    fn only_another_window_coming_to_the_front_closes_it() {
        const CHROME: &str = "Chrome_WidgetWin_1";
        const ITSELF: &str = "Window Class";
        // (case, last, in front, its class, closes, last after)
        let mut cases = vec![
            ("in front at the start", APP, APP, CHROME, false, APP),
            ("another app", 0x10, APP, CHROME, true, APP),
            ("the desktop", 0x10, 0x30, "Progman", true, 0x30),
            ("the desktop", 0x10, 0x30, "WorkerW", true, 0x30),
            ("the mini player itself", 0x10, OWN, ITSELF, false, OWN),
        ];
        for class in NEUTRAL {
            cases.push(("shell or tray menu", APP, 0x20, class, false, 0x20));
        }
        for (case, last_seen, n, class, closes, after) in cases {
            let mut last = Some(w(last_seen));
            let away = moved_away(Some(&front(n, class)), Some(w(OWN)), &mut last);
            assert_eq!((away, last), (closes, Some(w(after))), "{case} ({class})");
        }

        // Winit makes the window after `show` returns: until its handle is known, the mini
        // player coming to the front (a press on its play button) looks like any other
        // window, so it isn't judged, or taken as seen.
        let mut last = Some(w(0x20));
        let away = moved_away(Some(&front(OWN, ITSELF)), None, &mut last);
        let want = (false, Some(w(0x20)));
        assert_eq!((away, last), want, "its own window not known yet");

        let mut last = Some(w(0x10));
        let away = moved_away(None, Some(w(OWN)), &mut last);
        let want = (false, Some(w(0x10)));
        assert_eq!((away, last), want, "no window in front");
    }

    #[test]
    fn the_first_app_coming_back_after_the_taskbar_closes_it() {
        let mut last = Some(w(APP));
        let taskbar = front(0x20, "Shell_TrayWnd");
        let app = front(APP, "Chrome_WidgetWin_1");
        assert!(!moved_away(Some(&taskbar), Some(w(OWN)), &mut last));
        assert!(moved_away(Some(&app), Some(w(OWN)), &mut last));
    }

    #[test]
    fn a_press_on_the_taskbar_closes_it_and_one_elsewhere_is_left_to_the_poll() {
        // (class, closes)
        let cases = [
            ("Shell_TrayWnd", true),
            ("Shell_SecondaryTrayWnd", true),
            ("TopLevelWindowForOverflowXamlIsland", false),
            ("NotifyIconOverflowWindow", false),
            ("ForegroundStaging", false),
            ("#32768", false),
            ("Window Class", false),
            ("Chrome_WidgetWin_1", false),
            ("Progman", false),
            ("", false),
        ];
        for (class, closes) in cases {
            assert_eq!(closes_on_press(class), closes, "{class:?}");
        }
    }
}
