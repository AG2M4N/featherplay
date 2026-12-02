//! The tray's mini player on the offscreen platform (no window is shown): it mirrors the main
//! window's track and theme, its play button goes through the main window's player, Escape
//! and a lost activation close it, and while it shows nothing in it animates or keeps a
//! timer but the foreground poll. Pinned, it stays open without the activation, closes on
//! its ×, and a press off its controls drags it; the pin lasts for that opening only, and
//! unpinned from behind another window, it closes. Unpinned, it closes once another app
//! comes to the front, but not while the taskbar or the hidden icons' flyout it was opened
//! from is in front (the poll reads an injected foreground). A click or a drag on its
//! progress line seeks, and never drags the window.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use featherplay::controller::{AccountAction, Action};
use featherplay::mini::{self, Foreground};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{MiniData, MiniPlayer, Player, Theme, Toast};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Rgba8Pixel, SharedPixelBuffer};

use crate::support::click;

fn rgba(c: slint::Color) -> Rgba8Pixel {
    Rgba8Pixel::new(c.red(), c.green(), c.blue(), c.alpha())
}

fn pixel(shot: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> Rgba8Pixel {
    shot.as_slice()[(y * shot.width() + x) as usize]
}

fn open(scene: &Scene) -> MiniPlayer {
    let mini = mini::create(&scene.ctx).expect("mini player");
    mini.show().expect("show");
    // The offscreen platform has no window handles: a stand-in, as Windows gives one later.
    mini::own_window_for_tests(featherplay::shell::stand_in_handle(0x1));
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    mini
}

/// The pin, just left of the top-right corner (32 px buttons, 8 px from the edge).
const PIN: (f32, f32) = (284.0, 21.0);
/// The corner: "Open featherplay" unpinned, the × pinned.
const CORNER: (f32, f32) = (316.0, 21.0);

/// How many settings the window saved since the last call.
fn settings_saved(scene: &Scene) -> usize {
    scene
        .take_actions()
        .into_iter()
        .filter(|a| matches!(a, Action::Account(AccountAction::Set(_))))
        .count()
}

thread_local! {
    /// The window the injected foreground reader reports.
    static FRONT: RefCell<Option<Foreground>> = const { RefCell::new(None) };
}

/// Puts window `n`, of `class`, in front, as the mini player's poll reads it.
fn in_front((n, class): (u32, &str)) {
    FRONT.set(Some(Foreground {
        window: featherplay::shell::stand_in_handle(n),
        class: class.into(),
    }));
}

fn read_front() -> Option<Foreground> {
    FRONT.with_borrow(Clone::clone)
}

/// The hidden icons' flyout (^) on Windows 11 and another app.
const FLYOUT: (u32, &str) = (0x10, "TopLevelWindowForOverflowXamlIsland");
const OTHER_APP: (u32, &str) = (0x40, "Chrome_WidgetWin_1");

/// Lets one round of the foreground poll run on the frozen clock.
fn poll(scene: &Scene) {
    offscreen::advance(mini::POLL + Duration::from_millis(30));
    scene.settle_once();
    scene.settle();
}

fn lose_activation(mini: &MiniPlayer, scene: &Scene) {
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    scene.settle();
}

fn playing_scene() -> Scene {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    scene.take_actions();
    scene
}

/// The progress line: 316 px from x = 12, its middle 90 px down.
const LINE: (f32, f32, f32) = (12.0, 316.0, 90.0);

/// The seeks the window asked for since the last call, oldest first.
fn seeks(scene: &Scene) -> Vec<Duration> {
    scene
        .take_actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::SeekTo(at) => Some(at),
            _ => None,
        })
        .collect()
}

fn assert_near(at: Duration, fraction: f32, duration: f32) {
    let want = fraction * duration;
    assert!(
        (at.as_secs_f32() - want).abs() <= duration * 0.01,
        "sought {at:?}, not {want} s"
    );
}

#[test]
fn a_click_on_the_mini_players_line_seeks_there() {
    let scene = playing_scene();
    let mini = open(&scene);
    let duration = mini.global::<Player>().get_duration_s();
    assert!(duration > 0.0);

    click(
        mini.window(),
        LogicalPosition::new(LINE.0 + LINE.1 * 0.25, LINE.2),
    );
    scene.settle();
    let sought = seeks(&scene);
    assert_eq!(sought.len(), 1, "{sought:?}");
    assert_near(sought[0], 0.25, duration);
    // The mini player shows the new place at once, as the bar does.
    let own = mini.global::<Player>().get_position_s();
    assert!(
        (own - 0.25 * duration).abs() <= duration * 0.01,
        "at {own} s"
    );
}

#[test]
fn pinned_a_drag_on_the_line_seeks_on_release_and_does_not_move_the_window() {
    let scene = playing_scene();
    let mini = open(&scene);
    let duration = mini.global::<Player>().get_duration_s();
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    scene.take_actions();
    let drags = Rc::new(Cell::new(0));
    let count = drags.clone();
    mini.global::<MiniData>()
        .on_drag(move || count.set(count.get() + 1));

    let w = mini.window();
    let from = LogicalPosition::new(LINE.0 + LINE.1 * 0.3, LINE.2);
    let to = LogicalPosition::new(LINE.0 + LINE.1 * 0.6, LINE.2 + 3.0);
    w.dispatch_event(WindowEvent::PointerMoved { position: from });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerMoved { position: to });
    scene.settle();
    assert!(seeks(&scene).is_empty(), "it sought before the release");
    w.dispatch_event(WindowEvent::PointerReleased {
        position: to,
        button: PointerEventButton::Left,
    });
    scene.settle();
    let sought = seeks(&scene);
    assert_eq!(sought.len(), 1, "{sought:?}");
    assert_near(sought[0], 0.6, duration);
    assert_eq!(drags.get(), 0, "a drag on the line moved the window");
}

#[test]
fn pinned_mini_player_stays_open_without_the_activation_and_closes_on_its_cross() {
    let scene = playing_scene();
    let mini = open(&scene);
    assert!(!mini.global::<MiniData>().get_pinned());

    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(
        mini.global::<MiniData>().get_pinned(),
        "the pin didn't pin it"
    );
    assert_eq!(settings_saved(&scene), 0, "the pin was saved");

    lose_activation(&mini, &scene);
    assert!(mini::is_open(), "pinned, losing the activation closed it");

    // The tray menu and showing the main window leave a pinned one open too.
    mini::close_unpinned();
    assert!(mini::is_open(), "pinned, the tray menu closed it");

    // The × in the corner closes it.
    click(mini.window(), LogicalPosition::new(CORNER.0, CORNER.1));
    scene.settle();
    assert!(!mini::is_open(), "the × didn't close it");
}

#[test]
fn every_mini_player_opens_unpinned_even_when_the_settings_file_says_pinned() {
    // A home of this process's own, with the pin an older version saved.
    let home =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mini-pinned-{}", std::process::id()));
    std::fs::create_dir_all(home.join("config")).expect("config dir");
    std::fs::write(home.join("config/settings.toml"), "mini_pinned = true\n").expect("settings");
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_HOME", &home) };

    let scene = playing_scene();
    let mini = open(&scene);
    assert!(
        !mini.global::<MiniData>().get_pinned(),
        "it opened pinned from the settings file"
    );

    // Pinned, closed and opened again, it's unpinned.
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(mini.global::<MiniData>().get_pinned());
    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open(), "Escape didn't close it");
    drop(mini);
    let mini = open(&scene);
    assert!(
        !mini.global::<MiniData>().get_pinned(),
        "the pin outlived its opening"
    );
}

#[test]
fn unpinned_from_behind_another_window_the_mini_player_closes() {
    let scene = playing_scene();
    let mini = open(&scene);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    lose_activation(&mini, &scene);
    assert!(mini::is_open());

    // The press on the pin is what brings it to the front.
    mini::pressed(true);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(!mini::is_open(), "unpinned from behind, it stayed open");
}

#[test]
fn unpinned_in_front_the_mini_player_stays_open_until_it_loses_the_activation() {
    let scene = playing_scene();
    let mini = open(&scene);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();

    mini::pressed(false);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(!mini.global::<MiniData>().get_pinned());
    assert!(mini::is_open(), "unpinned in front, it closed");

    lose_activation(&mini, &scene);
    assert!(
        !mini::is_open(),
        "unpinned, losing the activation didn't close it"
    );
}

#[test]
fn opened_from_the_flyout_the_poll_closes_it_when_another_app_comes_to_the_front() {
    let scene = playing_scene();
    mini::read_foreground_with(read_front);
    in_front(FLYOUT);
    let _mini = open(&scene);
    offscreen::freeze_clock();
    poll(&scene);
    assert!(mini::is_open());

    in_front(OTHER_APP);
    poll(&scene);
    assert!(!mini::is_open(), "another app in front left it open");

    // The click on the tray icon that follows doesn't open it again at once.
    mini::toggle(200, 200);
    assert!(!mini::is_open(), "the tray click reopened it");
}

#[test]
fn the_poll_never_closes_a_pinned_mini_player_and_runs_only_while_unpinned() {
    let scene = playing_scene();
    mini::read_foreground_with(read_front);
    in_front(FLYOUT);
    let mini = open(&scene);
    offscreen::freeze_clock();
    assert!(mini::polls());

    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(!mini::polls(), "pinned, the poll still runs");
    in_front(OTHER_APP);
    poll(&scene);
    assert!(mini::is_open(), "pinned, another app in front closed it");

    // Unpinned in front, the poll runs again, from the window in front now.
    mini::pressed(false);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(mini::polls(), "unpinned, the poll didn't restart");
    poll(&scene);
    assert!(mini::is_open(), "the window already in front closed it");

    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open());
}

#[test]
fn pinned_a_press_off_the_controls_drags_the_mini_player() {
    let scene = playing_scene();
    let mini = open(&scene);
    let drags = Rc::new(Cell::new(0));
    let count = drags.clone();
    mini.global::<MiniData>()
        .on_drag(move || count.set(count.get() + 1));

    // Unpinned, nothing drags.
    click(mini.window(), LogicalPosition::new(44.0, 44.0));
    assert_eq!(drags.get(), 0, "unpinned, a press on the cover dragged it");

    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert_eq!(drags.get(), 0, "the pin's own click dragged it");
    // The cover, and the ground beside the progress line's times.
    click(mini.window(), LogicalPosition::new(44.0, 44.0));
    click(mini.window(), LogicalPosition::new(170.0, 104.0));
    assert_eq!(drags.get(), 2, "a press off the controls didn't drag it");
    // A control is still a control.
    click(mini.window(), LogicalPosition::new(170.0, 136.0));
    assert_eq!(drags.get(), 2, "the play button dragged it");
}

/// One test: the platform can be installed once per process.
#[test]
fn mini_player_mirrors_the_player_and_closes_on_escape_or_lost_activation() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.settle();

    let mini = mini::create(&scene.ctx).expect("mini player");
    mini.show().expect("show");
    mini.window().take_snapshot().expect("first frame");
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    scene.settle();
    assert!(mini::is_open());

    // The main window's track and state.
    let (main, own) = (scene.ui.global::<Player>(), mini.global::<Player>());
    assert!(own.get_has_track());
    assert_eq!(own.get_title(), main.get_title());
    assert_eq!(own.get_artist(), main.get_artist());
    assert_eq!(own.get_playing(), main.get_playing());
    assert_eq!(own.get_duration_s(), main.get_duration_s());
    assert!(own.get_position_s() > 0.0);

    // Its own theme, the main window's: the ground is the bar's colour, the progress line
    // the accent up to the time played. The line runs across the 12 px padding, 316 px,
    // its middle 90 px down.
    let theme = mini.global::<Theme>();
    assert!(theme.get_dark());
    let shot = mini.window().take_snapshot().expect("snapshot");
    assert_eq!((shot.width(), shot.height()), (340, 170));
    assert_eq!(pixel(&shot, 6, 140), rgba(theme.get_bar()));
    let accent = rgba(theme.get_accent());
    let played = (12..328).filter(|&x| pixel(&shot, x, 90) == accent).count() as f32;
    let expected = 316.0 * own.get_position_s() / own.get_duration_s();
    assert!((played - expected).abs() <= 2.0, "{played} of {expected}");
    // The times either side of it.
    assert!(!own.get_elapsed().is_empty());
    assert_eq!(own.get_total(), main.get_total());

    // Nothing animates or waits on a timer while it rests.
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        mini.window().take_snapshot().expect("snapshot");
    }
    assert!(!mini.window().has_active_animations());

    // Play/pause goes to the main window's player, as the bar's button does.
    let toggled = Rc::new(Cell::new(0));
    let count = toggled.clone();
    main.on_toggle(move || count.set(count.get() + 1));
    // The play button: in the middle of the window, on the controls' row (114 px down, 44
    // px tall).
    click(mini.window(), LogicalPosition::new(170.0, 136.0));
    assert_eq!(toggled.get(), 1);

    // "Not for me", the row's right end, goes the tray's way (the window is on screen: the
    // toast with Undo).
    click(mini.window(), LogicalPosition::new(256.0 + 18.0, 136.0));
    scene.settle();
    assert!(
        scene.ui.global::<Toast>().get_open(),
        "not for me didn't reach the player"
    );

    // Escape closes it.
    mini.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    scene.settle();
    assert!(!mini::is_open(), "Escape didn't close it");
    drop(mini);

    // So does another window taking the activation.
    let mini = open(&scene);
    assert!(mini::is_open());
    mini.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    scene.settle();
    assert!(!mini::is_open(), "losing the activation didn't close it");
    drop(mini);

    // Closed, nothing of it is left to wake the loop (the toast's timer aside, which ends:
    // the clock steps past it).
    offscreen::advance(Duration::from_secs(6));
    scene.settle();
    let toast = scene.ui.global::<Toast>();
    assert!(!toast.get_open(), "the toast never closed");
    assert!(
        slint::platform::duration_until_next_timer_update().is_none(),
        "a timer is still armed"
    );
}

/// Steps the frozen event-loop clock forward by `ms` in 10 ms ticks (matching `HANDLE_POLL`).
fn run_timers_for(ms: u64) {
    const STEP: u64 = 10;
    for _ in 0..ms / STEP {
        offscreen::advance(Duration::from_millis(STEP));
    }
    let rem = ms % STEP;
    if rem > 0 {
        offscreen::advance(Duration::from_millis(rem));
    }
}

#[test]
fn waiting_for_a_window_handle_gives_up_and_stays_quiet_once_the_window_is_gone() {
    let scene = playing_scene();
    offscreen::freeze_clock();
    // The offscreen platform never makes a window handle: the wait ends with `gave_up`.
    let mini = mini::create(&scene.ctx).expect("mini player");
    let said = Rc::new(RefCell::new(Vec::new()));
    let (r, g) = (said.clone(), said.clone());
    featherplay::shell::when_handle(
        &mini,
        move |_, _| r.borrow_mut().push("ready"),
        move |_| g.borrow_mut().push("gave up"),
    );
    run_timers_for(500);
    assert!(said.borrow().is_empty(), "it stopped waiting too soon");
    run_timers_for(2000);
    assert_eq!(*said.borrow(), ["gave up"]);

    // A window dropped while its handle is awaited: neither runs.
    let gone = Rc::new(RefCell::new(0));
    let (r, g) = (gone.clone(), gone.clone());
    featherplay::shell::when_handle(
        &mini,
        move |_, _| *r.borrow_mut() += 1,
        move |_| *g.borrow_mut() += 1,
    );
    mini::close();
    drop(mini);
    run_timers_for(2600);
    assert_eq!(*gone.borrow(), 0, "it ran for a window that's gone");
}

/// Alpha-composites `top` over an opaque `base`, as the software renderer blends `Theme.bar-tint`
/// over `Theme.bar`.
fn over_opaque(base: slint::Color, top: slint::Color) -> Rgba8Pixel {
    let a = u16::from(top.alpha());
    let inv = 255 - a;
    let blend = |b: u8, t: u8| ((u16::from(b) * inv + u16::from(t) * a + 127) / 255) as u8;
    Rgba8Pixel::new(
        blend(base.red(), top.red()),
        blend(base.green(), top.green()),
        blend(base.blue(), top.blue()),
        255,
    )
}

#[test]
fn pinned_mini_player_uses_an_opaque_backing_when_unfocused_on_mica_and_mica_alt() {
    let scene = playing_scene();
    let mini = open(&scene);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    assert!(mini.global::<MiniData>().get_pinned());
    assert!(mini.global::<MiniData>().get_active());

    for (dark, backdrop, name) in [
        (true, 1, "dark Mica"),
        (true, 2, "dark Mica Alt"),
        (false, 1, "light Mica"),
        (false, 2, "light Mica Alt"),
    ] {
        scene.theme(dark);
        scene.settle();
        let theme = mini.global::<Theme>();
        theme.set_backdrop(backdrop);
        assert!(theme.get_follow(), "{name}: cover follow should be active");

        // Focused: translucent over the system backdrop.
        mini.global::<MiniData>().set_active(true);
        scene.settle();
        let active_px = pixel(&mini.window().take_snapshot().expect("active"), 6, 140);
        assert!(
            active_px.a < 255,
            "{name}: focused pixel should be translucent, got {active_px:?}"
        );

        // Unfocused while pinned: settles to the quiet material-matched neutral glass backing
        // with the faint cover tint (not the heavy solid `Theme.bar` / `follow-bar`).
        mini.global::<MiniData>().set_active(false);
        scene.settle();
        let inactive_px = pixel(&mini.window().take_snapshot().expect("inactive"), 6, 140);
        let want = over_opaque(theme.get_popup_inactive(), theme.get_bar_tint());
        assert_eq!(
            inactive_px.a, 255,
            "{name}: unfocused pixel should be opaque, got {inactive_px:?}"
        );
        for (got, exp, ch) in [
            (inactive_px.r, want.r, "r"),
            (inactive_px.g, want.g, "g"),
            (inactive_px.b, want.b, "b"),
        ] {
            assert!(
                got.abs_diff(exp) <= 2,
                "{name}: unfocused {ch} was {got}, expected ~{exp} ({inactive_px:?} vs {want:?})"
            );
        }

        // Focused again: returns to the translucent DWM surface.
        mini.global::<MiniData>().set_active(true);
        scene.settle();
        let back_px = pixel(&mini.window().take_snapshot().expect("refocused"), 6, 140);
        assert!(
            back_px.a < 255,
            "{name}: refocused pixel should be translucent again, got {back_px:?}"
        );
    }
}

/// Steps the frozen clock past `ms` and pumps a few frames so Slint retires finished animations.
fn settle_animations(mini: &MiniPlayer, ms: u64) -> SharedPixelBuffer<Rgba8Pixel> {
    run_timers_for(ms);
    let mut shot = None;
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        shot = Some(mini.window().take_snapshot().expect("snapshot"));
    }
    shot.expect("at least one snapshot")
}

#[test]
fn focus_surface_crossfade_settles_without_leaving_active_animations() {
    let scene = Scene::new(1280, 800, false, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.settle();

    let mini = open(&scene);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();
    mini.global::<Theme>().set_backdrop(1);
    offscreen::freeze_clock();
    mini.window().take_snapshot().expect("start");
    let active_px = pixel(&settle_animations(&mini, 800), 6, 140);
    assert!(active_px.a < 255, "active pixel was {active_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active at rest"
    );

    mini.global::<MiniData>().set_active(false);
    mini.window().take_snapshot().expect("fade to opaque");
    assert!(
        mini.window().has_active_animations(),
        "losing focus did not animate the backing"
    );
    let inactive_px = pixel(&settle_animations(&mini, 300), 6, 140);
    assert_eq!(inactive_px.a, 255, "inactive pixel was {inactive_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling unfocused"
    );

    mini.global::<MiniData>().set_active(true);
    mini.window().take_snapshot().expect("fade to translucent");
    assert!(
        mini.window().has_active_animations(),
        "regaining focus did not animate the backing"
    );
    let back_px = pixel(&settle_animations(&mini, 300), 6, 140);
    assert!(back_px.a < 255, "refocused pixel was {back_px:?}");
    assert!(
        !mini.window().has_active_animations(),
        "animations remained active after settling refocused"
    );
}

#[test]
fn frosted_mini_player_tints_with_manual_accent_on_system_backdrop() {
    use featherplay::follow;
    use featherplay_store::Accent;

    let scene = playing_scene();
    let mini = open(&scene);
    click(mini.window(), LogicalPosition::new(PIN.0, PIN.1));
    scene.settle();

    let (teal_dark, teal_light) = follow::preset(Accent::Teal);
    let to_color = |rgb: u32| {
        slint::Color::from_rgb_u8(
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
        )
    };

    for (dark, backdrop, name) in [
        (true, 1, "dark Mica"),
        (false, 1, "light Mica"),
        (true, 3, "dark Acrylic"),
        (false, 3, "light Acrylic"),
    ] {
        scene.theme(dark);
        scene.settle();
        let theme = mini.global::<Theme>();
        theme.set_frosted(true);
        theme.set_backdrop(backdrop);
        theme.set_follow(false);
        theme.set_preset_dark(to_color(teal_dark));
        theme.set_preset_light(to_color(teal_light));
        mini.global::<MiniData>().set_active(true);
        scene.settle();

        let tint = theme.get_bar_tint();
        assert!(
            tint.alpha() >= 30,
            "{name}: frosted manual accent bar-tint alpha was {}",
            tint.alpha()
        );
        let active_px = pixel(&mini.window().take_snapshot().expect("active"), 6, 140);
        assert!(
            active_px.a < 255,
            "{name}: focused frosted mini player should stay translucent, got {active_px:?}"
        );
        assert!(
            active_px.g > active_px.r && active_px.b > active_px.r,
            "{name}: expected manual Teal tint in focused pixel, got {active_px:?}"
        );

        // Pinned & unfocused: settles to opaque backing tinted with the manual accent.
        mini.global::<MiniData>().set_active(false);
        scene.settle();
        let inactive_px = pixel(&mini.window().take_snapshot().expect("inactive"), 6, 140);
        let want = over_opaque(theme.get_popup_inactive(), tint);
        assert_eq!(
            inactive_px.a, 255,
            "{name}: unfocused pixel should be opaque, got {inactive_px:?}"
        );
        for (got, exp, ch) in [
            (inactive_px.r, want.r, "r"),
            (inactive_px.g, want.g, "g"),
            (inactive_px.b, want.b, "b"),
        ] {
            assert!(
                got.abs_diff(exp) <= 2,
                "{name}: unfocused {ch} was {got}, expected ~{exp} ({inactive_px:?} vs {want:?})"
            );
        }
    }
}
