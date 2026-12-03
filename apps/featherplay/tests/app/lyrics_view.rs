//! The full lyrics view is optional: Now playing shows the cover until the user turns lyrics
//! on, with the "Lyrics" pill on the stage or the microphone in the player bar. The bar's
//! button works from any page: it opens Now playing in lyrics mode. The choice lasts the
//! session (the next song keeps it, a restart doesn't), and no lyrics are looked up until a
//! lyrics view is on screen. On the offscreen platform with the fixtures; no window is shown.

use featherplay::offscreen;
use featherplay::router::Page;
use featherplay::snapshot::Scene;
use featherplay::ui::{LyricsData, LyricsState, NowPlayingData, Player, Theme};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};

use crate::support::{self, FRAME_60, frame, own_home};

const W: u32 = 1280;
const H: u32 = 800;

/// The bar's microphone, the first of its right-hand buttons (bottom_bar.slint): the bar is
/// `bar-inset` in from the window's edges, and the row ends `s3` in from the bar's right.
/// Its buttons, left to right: Lyrics 36, Not for me 32, Like 36, Mute 36, the volume 88, a
/// gap of 8, Up next 36, 4 apart.
fn bar_lyrics(scene: &Scene) -> LogicalPosition {
    let t = scene.ui.global::<Theme>();
    let bar_w = W as f32 - 2.0 * t.get_bar_inset();
    let row_w = 36.0 + 32.0 + 36.0 + 36.0 + 88.0 + 8.0 + 36.0 + 6.0 * 4.0;
    // The right-hand group sits as far in from the bar's end as from its top and bottom.
    let end_gap = (t.get_bar_h() - 36.0) / 2.0;
    let x = t.get_bar_inset() + bar_w - end_gap - row_w + 18.0;
    let y = H as f32 - t.get_bar_clear() + t.get_bar_h() / 2.0;
    LogicalPosition::new(x, y)
}

fn click(scene: &Scene, at: LogicalPosition) {
    support::click(scene, at);
    // Away again, so the next click is a fresh hover.
    scene.ui.window().dispatch_event(WindowEvent::PointerExited);
    scene.settle();
}

/// Nothing was looked up: the lyrics' state is where a fresh start leaves it.
fn untouched(scene: &Scene) -> bool {
    scene.ui.global::<LyricsData>().get_state() == LyricsState::Idle
}

/// One test: the platform can be installed once per process.
#[test]
fn lyrics_are_an_optional_view_that_lasts_the_session() {
    let scene = Scene::new(W, H, true, false).expect("scene");
    let data = scene.ui.global::<LyricsData>();
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();

    // A fresh start: the cover, not the lyrics, and nothing looked up.
    assert!(!data.get_full(), "lyrics on at startup");
    assert!(untouched(&scene), "lyrics looked up on Home");

    // Now playing on its cover, then with Related picked: still nothing looked up.
    scene.open("now-playing").expect("now playing");
    scene.settle();
    assert!(!data.get_full(), "Now playing opened on the lyrics");
    assert!(
        untouched(&scene),
        "lyrics looked up with only the cover shown"
    );
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(1);
    np.invoke_tab_selected(1);
    scene.settle();
    assert!(untouched(&scene), "lyrics looked up with Related shown");
    np.set_tab(0);
    np.invoke_tab_selected(0);
    scene.ctx.back();
    scene.settle();
    assert_eq!(scene.ctx.current_page(), Page::Home);

    // The bar's microphone, from Home: Now playing opens in lyrics mode, and they load.
    click(&scene, bar_lyrics(&scene));
    assert_eq!(
        scene.ctx.current_page(),
        Page::NowPlaying,
        "the bar's Lyrics didn't open Now playing"
    );
    assert!(data.get_full(), "Now playing didn't open on the lyrics");
    assert_eq!(
        data.get_state(),
        LyricsState::Synced,
        "the lyrics didn't load"
    );

    // The next song keeps the lyrics on.
    scene.play_track(false, 1).expect("next track");
    scene.settle();
    assert!(data.get_full(), "a new song turned the lyrics off");

    // Leaving Now playing and coming back by the bar's cover: still on.
    scene.ctx.back();
    scene.settle();
    assert!(data.get_full(), "leaving Now playing turned the lyrics off");
    // Off screen, a new song isn't looked up.
    data.set_state(LyricsState::Idle);
    scene.play_track(false, 2).expect("another track");
    assert!(
        untouched(&scene),
        "lyrics looked up while no lyrics view is shown"
    );
    scene.settle();
    scene.open("now-playing").expect("now playing");
    scene.settle();
    assert!(data.get_full(), "Now playing came back without the lyrics");
    assert_eq!(data.get_state(), LyricsState::Synced);

    // On Now playing, the bar's microphone turns them off again: the cover is back.
    click(&scene, bar_lyrics(&scene));
    assert_eq!(scene.ctx.current_page(), Page::NowPlaying);
    assert!(
        !data.get_full(),
        "the bar's Lyrics didn't turn the lyrics off"
    );
}

/// Counts pixels in `area` (`x0, y0, x1, y1`) that differ between two rendered frames.
fn diff_pixels(
    a: &image::RgbaImage,
    b: &image::RgbaImage,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get_pixel(x, y) != b.get_pixel(x, y))
        .count()
}

/// Advances the frozen clock by `total_ms` in 16 ms frames (presenting each frame so timers
/// and Slint animations step deterministically).
fn advance_ms(scene: &Scene, total_ms: u64) {
    let w = scene.ui.window();
    for _ in 0..total_ms.div_ceil(16) {
        offscreen::advance(FRAME_60);
        scene.run_queued();
        offscreen::present(w).expect("present");
    }
}

/// Writes a fixture LRCLIB record with a 16 s instrumental gap spanning the fixture's start
/// position (`2:41` = 161 s): gap from 159 s to 175 s (lead-in at 173.8 s).
fn instrumental_fixture_lyrics() {
    let mut synced = String::from(
        "\
[02:35.00] Before the instrumental break begins\n\
[02:39.00]\n\
[02:55.00] Vocals return right on the beat\n\
[02:59.00] Another sung line right after\n\
[03:03.00] Carrying the chorus forward\n",
    );
    let mut plain = String::from(
        "\
Before the instrumental break begins\n\
\n\
Vocals return right on the beat\n\
Another sung line right after\n\
Carrying the chorus forward\n",
    );
    for i in 0..16u32 {
        let secs = 187 + i * 4;
        let text = format!("Verse line {} keeping the list scrollable", i + 1);
        synced.push_str(&format!("[{:02}:{:02}.00] {text}\n", secs / 60, secs % 60));
        plain.push_str(&text);
        plain.push('\n');
    }
    let record = serde_json::json!({
        "id": 99, "name": "Solo", "trackName": "Solo", "artistName": "Fixture",
        "albumName": "Fixture", "duration": 367.0, "instrumental": false,
        "plainLyrics": plain, "syncedLyrics": synced,
    });
    let file = own_home().join("lyrics-instrumental.json");
    std::fs::write(&file, record.to_string()).expect("lyrics file");
    // SAFETY: set before the scene starts any other thread.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_LYRICS", file) };
}

/// A >= 10 s instrumental break fades synced lyrics out while playing, reveals them cleanly
/// (unblurred, no glow) on mouse movement, fades them back out after 2.5 s of rest, fades them
/// back in during lead-in before vocals return, and clears immediately with zero timers left
/// armed when paused. Verified in both the full Now Playing view and the side-panel Lyrics tab.
#[test]
fn instrumental_break_fades_out_reveals_on_mouse_move_and_clears_on_pause() {
    instrumental_fixture_lyrics();
    let scene = Scene::new(W, H, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.sound(true).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.theme(true);
    scene.ui.show().expect("show");
    scene.settle();

    let data = scene.ui.global::<LyricsData>();
    let np = scene.ui.global::<NowPlayingData>();
    let w = scene.ui.window();

    // Freeze the clock right after opening the full lyrics view at 161 s (inside the 159..175 s
    // instrumental break), with glow & DoF effects enabled.
    data.set_effects(true);
    data.invoke_toggle_view();
    scene.settle();
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(
        data.get_instrumental(),
        "16 s instrumental gap did not set LyricsData.instrumental"
    );
    offscreen::freeze_clock();
    // Let the lyrics toggle and 500 ms instrumental fade-out settle.
    advance_ms(&scene, 700);
    assert!(
        !w.has_active_animations(),
        "animations still running after instrumental fade-out settled"
    );

    // Full view lyrics column (x ~ 420..820, y ~ 120..620 at 1280x800).
    let full_area = (420, 120, 820, 620);
    let faded_out = frame(&scene);

    // Move the pointer inside the lyrics column: lyrics smoothly fade back in.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(560.0, 220.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(566.0, 220.0),
    });
    advance_ms(&scene, 300);
    let revealed_effects_on = frame(&scene);
    let shown_px = diff_pixels(&faded_out, &revealed_effects_on, full_area);
    assert!(
        shown_px > 500,
        "moving pointer during instrumental break did not reveal lyrics ({shown_px} px)"
    );

    // While revealed during an instrumental break, no DoF blur or glow should be applied:
    // toggling `effects` off and back on must produce pixel-identical lyrics.
    data.set_effects(false);
    advance_ms(&scene, 300);
    let revealed_effects_off = frame(&scene);
    assert_eq!(
        diff_pixels(&revealed_effects_on, &revealed_effects_off, full_area),
        0,
        "lyrics were blurred or glowing while revealed during an instrumental break"
    );
    data.set_effects(true);
    advance_ms(&scene, 300);

    // Rest the pointer for > 2.5 s + 500 ms fade-out: lyrics fade back out cleanly.
    advance_ms(&scene, 3200);
    let faded_again = frame(&scene);
    assert_eq!(
        diff_pixels(&faded_out, &faded_again, full_area),
        0,
        "lyrics did not fade back out after pointer rested for 2.5 s"
    );
    assert!(
        !w.has_active_animations(),
        "animations still running after peek-hide fade-out"
    );

    // Advance into the 1.2 s lead-in before 175 s. The position ran in real time until the
    // clock froze, so on a busy machine it starts later than 161 s: step until the fade lifts
    // (at 173.8 s) instead of counting from an assumed start, then let the lines fade in.
    let mut waited = 0;
    while data.get_instrumental() && waited < 14_000 {
        advance_ms(&scene, 100);
        waited += 100;
    }
    advance_ms(&scene, 500);
    assert!(
        !data.get_instrumental(),
        "lyrics did not leave instrumental fade during lead-in before vocals"
    );
    assert!(
        data.get_instrumental_gap(),
        "lead-in did not keep instrumental_gap active before next line"
    );
    let lead_in = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &lead_in, full_area) > 500,
        "lyrics did not fade back in before vocals resumed"
    );

    // Advance past 175 s so line 2 ("Vocals return right on the beat") begins.
    advance_ms(&scene, 1400);
    assert_eq!(data.get_current(), 2, "vocals did not advance to line 2");
    assert!(!data.get_instrumental());
    assert!(!data.get_instrumental_gap());

    // Active line with effects enabled should render glow / DoF cleanly in both dark and light
    // themes (differing from `effects = false`), while `current < 0` (pre-first-line intro even
    // when < 10 s) must have zero blur and zero glow.
    w.dispatch_event(WindowEvent::PointerExited);
    advance_ms(&scene, 350);
    let active_dark_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let active_dark_off = frame(&scene);
    assert!(
        diff_pixels(&active_dark_on, &active_dark_off, full_area) > 200,
        "effects had no visible glow/DoF on active line in dark theme"
    );
    scene.theme(false);
    data.set_effects(true);
    advance_ms(&scene, 400);
    let active_light_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let active_light_off = frame(&scene);
    assert!(
        diff_pixels(&active_light_on, &active_light_off, full_area) > 200,
        "effects had no visible glow/DoF on active line in light theme"
    );
    scene.theme(true);
    data.set_effects(true);
    advance_ms(&scene, 400);

    // Pre-first-line (`current = -1`, non-instrumental) must have zero blur or glow.
    data.set_current(-1);
    advance_ms(&scene, 600);
    assert!(
        !w.has_active_animations(),
        "animations still running after settling pre-first-line state"
    );
    let intro_on = frame(&scene);
    data.set_effects(false);
    advance_ms(&scene, 350);
    let intro_off = frame(&scene);
    assert_eq!(
        diff_pixels(&intro_on, &intro_off, full_area),
        0,
        "pre-first-line lyrics (current < 0) were blurred or glowing"
    );
    data.set_effects(true);
    advance_ms(&scene, 350);

    // Pause during the instrumental break (`sound(false)` resets position to 161 s, paused):
    // `instrumental` clears immediately, lyrics stay visible, and zero timers remain armed.
    scene.sound(true).expect("resume inside solo");
    advance_ms(&scene, 700);
    assert!(
        data.get_instrumental(),
        "expected instrumental break at 161 s"
    );
    // Mouse wheel scroll while faded out must pass through to `Flickable` and reveal lyrics.
    w.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(560.0, 220.0),
        delta_x: 0.0,
        delta_y: -40.0,
    });
    advance_ms(&scene, 550);
    let scrolled_frame = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &scrolled_frame, full_area) > 500,
        "mouse wheel scrolling while faded out did not reveal lyrics"
    );
    // Let the 5 s manual-scroll hold expire so auto-follow hides lyrics again, then test click
    // to seek while peeking (pointer handling must not block clicking a lyric line).
    // The line is found by its label: the column sits higher or lower with each system's top row.
    advance_ms(&scene, 5600);
    let vocals = support::label::centre(&scene, "Vocals return right on the beat");
    w.dispatch_event(WindowEvent::PointerMoved { position: vocals });
    advance_ms(&scene, 250);
    support::click(&scene, vocals);
    advance_ms(&scene, 100);
    assert!(
        !data.get_instrumental(),
        "clicking a lyric line while peeking did not seek out of the instrumental break"
    );

    // Return to the solo, move pointer to start peek-hide, then pause: `instrumental` clears
    // immediately and stops the peek-hide timer so zero timers remain armed while paused.
    scene
        .sound(true)
        .expect("resume inside solo for pause check");
    advance_ms(&scene, 700);
    assert!(
        data.get_instrumental(),
        "expected instrumental break at 161 s"
    );
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(580.0, 240.0),
    });
    advance_ms(&scene, 100);
    w.dispatch_event(WindowEvent::PointerExited);
    scene.sound(false).expect("pause");
    assert!(
        !data.get_instrumental(),
        "pausing during an instrumental break did not clear instrumental"
    );
    advance_ms(&scene, 700);
    let paused_frame = frame(&scene);
    assert!(
        diff_pixels(&faded_out, &paused_frame, full_area) > 500,
        "lyrics stayed hidden after pausing"
    );
    assert!(
        !w.has_active_animations(),
        "animations still running while paused"
    );
    // Let any transient UI timers settle, then assert zero timers are left armed while paused.
    advance_ms(&scene, 100);
    assert_eq!(
        slint::platform::duration_until_next_timer_update(),
        None,
        "timers stayed armed while paused during an instrumental break"
    );

    // Side-panel Lyrics tab consistency: close full view, switch to Lyrics tab, play in solo.
    data.invoke_toggle_view();
    advance_ms(&scene, 400);
    np.set_tab(2);
    np.invoke_tab_selected(2);
    scene.sound(true).expect("play in solo on side tab");
    advance_ms(&scene, 700);
    assert!(data.get_instrumental());
    let side_area = (920, 140, 1240, 620);
    let side_faded = frame(&scene);
    // Pointer move inside the side tab reveals its lyrics, then resting hides them again.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(1050.0, 220.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(1058.0, 220.0),
    });
    advance_ms(&scene, 300);
    let side_revealed = frame(&scene);
    assert!(
        diff_pixels(&side_faded, &side_revealed, side_area) > 200,
        "side-panel Lyrics tab did not reveal on pointer move"
    );
    advance_ms(&scene, 3200);
    let side_faded_again = frame(&scene);
    assert_eq!(
        diff_pixels(&side_faded, &side_faded_again, side_area),
        0,
        "side-panel Lyrics tab did not fade back out after pointer rest"
    );
}

/// The full view open and playing at 4K 150 %, frosted glass and Lyrics glow and depth on, the
/// lines moved on a few times: a frame repaints what moves (the seek line, the playing mark in
/// Up next's current row), never more than 1 % of the window. Two leaks (2026-12-03): the Up
/// next card's glass kept a blur element at radius 0 on Now playing, and Slint repaints all of
/// a blur element when anything under it changes, so each step of the playing mark repainted
/// the whole card (13.6 % of the window); and a line that had been the one playing and was
/// then blurred kept repainting every frame (vendored renderer, change 66), 2.8 % for two.
#[test]
fn the_playing_full_view_repaints_only_what_moves() {
    let scene = crate::lyrics_frames::scene();
    scene.ui.global::<Theme>().set_frosted(true);
    let data = scene.ui.global::<LyricsData>();
    data.set_effects(true);
    data.invoke_toggle_view();
    support::idle(&scene, 400);
    assert!(data.get_shown(), "the full view didn't open");
    for line in 20..23 {
        data.set_current(line);
        support::idle(&scene, 200);
    }
    let player = scene.ui.global::<Player>();
    let window = 3840.0 * 2160.0;
    // A second of frames, the seek line moved on in each (the bar's clock does ~30 a second).
    let shares: Vec<f64> = (0..240)
        .map(|_| {
            let at = player.get_position_s() + 0.03;
            player.set_position_s(at);
            player.set_line_s(at);
            support::step(&scene).damaged as f64 / window * 100.0
        })
        .collect();
    let worst = shares.iter().copied().fold(0.0, f64::max);
    println!(
        "playing full view: median {:.3} %, worst {worst:.3} % of the window repainted a frame",
        support::quantile(&shares, 0.5)
    );
    assert!(
        worst < 1.0,
        "a frame of the playing full view repainted {worst:.2} % of the window"
    );
}
