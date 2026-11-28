//! On the GPU (a `gpu` build), a frame draws only what changed, into a frame the window's
//! surface keeps, which is then copied whole into the swapchain image (the renderer's change
//! 39). Offscreen, a texture stands in for the swapchain image (`offscreen::draw_on_gpu`).
//! After a first frame, a hover, a page change, the playing mark and the bar's clock stepping,
//! a scroll, resizes, a change of scale and a restore after the window was hidden, it shows
//! what a whole frame of the scene draws, but for a level of rounding here and there; and a
//! frame of the playing mark draws a sliver of the window. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::support::{FRAME_60, fixture_covers, frames, quantile, resize, wheel_run};
use featherplay::memory::{self, KEEP_FOR_RESTORE};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, Theme};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, Rgba8Pixel, Window};

/// What the window shows is what a whole frame of the scene draws (`take_snapshot`, on the
/// GPU, past the partial renderer). A pixel may be a level or two off where a gradient or a
/// scaled image is cut by the frame's dirty rectangle (Skia crops the draw to the clip, which
/// moves the coordinates it interpolates; each rectangle of a frame is its own clip, the
/// renderer's change 43); stale or missing paint is far off.
fn shows_a_whole_frame(w: &Window, what: &str) {
    let shown = offscreen::shown(w).expect("shown");
    let whole = w.take_snapshot().expect("snapshot");
    assert_eq!(
        (shown.width(), shown.height()),
        (whole.width(), whole.height())
    );
    let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
        let channels = [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)];
        channels
            .iter()
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0)
    };
    let pairs = || shown.as_slice().iter().zip(whole.as_slice());
    let rounded = pairs()
        .filter(|(a, b)| (1..=2).contains(&off(a, b)))
        .count();
    let far = pairs().position(|(a, b)| off(a, b) > 2);
    if let Some(i) = far {
        let count = pairs().filter(|(a, b)| off(a, b) > 2).count();
        let (x, y) = (i as u32 % shown.width(), i as u32 / shown.width());
        let (a, b) = (shown.as_slice()[i], whole.as_slice()[i]);
        panic!(
            "{what}: {count} pixels differ from a whole frame, the first at {x},{y}: {a:?} against {b:?}"
        );
    }
    if rounded > 0 {
        println!("{what}: {rounded} pixels a level or two off a whole frame");
    }
}

#[test]
fn gpu_frames_draw_what_changed_and_show_what_a_whole_frame_does() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    // Art on every cover, kept once as textures, as the app's window on the GPU keeps them
    // (the renderer's change 40).
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.sound(true).expect("sound");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window = |w: &Window| u64::from(w.size().width) * u64::from(w.size().height);

    let first = frames(w, 1, |_| {});
    assert_eq!(
        first[0].damaged,
        window(w),
        "the first frame draws the window"
    );
    shows_a_whole_frame(w, "the first frame");

    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(700.0, 400.0),
    });
    frames(w, 60, |_| {});
    shows_a_whole_frame(w, "a card hovered");

    scene.open("playlist").expect("playlist");
    scene.settle();
    scene.ui.global::<Frame>().set_queue_open(true);
    frames(w, 60, |_| {});
    shows_a_whole_frame(w, "the playlist and Up next opened");

    // Two seconds of play: Up next's playing mark steps, the bar's clock ticks.
    let playing = frames(w, 120, |_| offscreen::advance(FRAME_60));
    let drawn: Vec<u64> = playing
        .iter()
        .map(|f| f.damaged)
        .filter(|&d| d > 0)
        .collect();
    assert!(
        drawn.len() > 10,
        "the playing mark didn't step: the test lost its point"
    );
    let most = drawn.iter().max().copied().unwrap_or(0);
    assert!(
        most * 50 < window(w),
        "a frame of play drew {most} px, over 2 % of the window"
    );
    let cpu: Vec<f64> = playing
        .iter()
        .filter(|f| f.damaged > 0)
        .map(|f| f.cpu)
        .collect();
    println!(
        "GPU, 1280x800: a frame of play {:.2} ms of CPU (median of {}), {most} px at most",
        quantile(&cpu, 0.5),
        cpu.len()
    );
    shows_a_whole_frame(w, "two seconds of play");

    let scrolled = wheel_run(w, LogicalPosition::new(800.0, 500.0), 6, -2.0);
    let moved: Vec<_> = scrolled.iter().filter(|f| f.damaged > 0).collect();
    let shares: Vec<f64> = moved
        .iter()
        .map(|f| f.damaged as f64 / window(w) as f64)
        .collect();
    let cpu: Vec<f64> = moved.iter().map(|f| f.cpu).collect();
    println!(
        "a wheel scroll's frame draws {:.0} % of the window, {:.2} ms of CPU (medians of {})",
        100.0 * quantile(&shares, 0.5),
        quantile(&cpu, 0.5),
        moved.len()
    );
    shows_a_whole_frame(w, "the playlist scrolled");

    scene.open("now-playing").expect("now playing");
    scene.settle();
    frames(w, 120, |_| offscreen::advance(FRAME_60));
    shows_a_whole_frame(w, "Now playing");

    // Dark: the rest runs in the other theme.
    scene.theme(true);
    frames(w, 60, |_| {});
    shows_a_whole_frame(w, "dark");

    resize(w, 1600, 1000);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "resized");

    // Sized a step a frame (a maximise's steps, not a drag), every frame repaints the window:
    // from the second such frame on they go straight into the image, and at rest the kept
    // frame is repainted whole and drawn partially again.
    frames(w, 6, |i| resize(w, 1600 - 40 * i, 1000 - 25 * i));
    shows_a_whole_frame(w, "sized step by step");
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "at rest after the steps");

    // Moved to a display at 150 %.
    w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    resize(w, 2400, 1500);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "at 150 %");

    // Skia's spare textures (the layers of the sizes and scale left behind) go once unused for
    // a while (15 s; none here): their bytes go, and a frame after still draws as before.
    let freed =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_SCRATCH_FREED.load(Ordering::Relaxed);
    let before = freed();
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(600.0, 300.0),
    });
    frames(w, 30, |_| {});
    assert!(freed() > before, "no spare texture let go of");
    shows_a_whole_frame(w, "spare textures let go of");
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(15));

    // Hidden past the time a restore's surface is kept for, then shown again.
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    offscreen::advance(KEEP_FOR_RESTORE + Duration::from_secs(1));
    w.set_minimized(false);
    memory::hidden(&scene.ctx, false);
    frames(w, 30, |_| {});
    shows_a_whole_frame(w, "shown again");
}

/// A window that draws nothing for 2 s lets go of its kept frame (the renderer's change 45):
/// the next frame draws the window whole, into a new one, and shows what a whole frame does;
/// the frames after draw only what changed again.
#[test]
fn an_idle_gpu_window_lets_go_of_its_kept_frame_and_draws_whole_after() {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.ui.global::<Theme>().set_motion(true);
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.ui.show().expect("show");
    scene.settle();
    offscreen::freeze_clock();
    let w = scene.ui.window();
    let window = u64::from(w.size().width) * u64::from(w.size().height);
    frames(w, 10, |_| {});
    let idle = || i_slint_renderer_skia::wgpu_30_surface::GPU_KEPT_IDLE.load(Ordering::Relaxed);
    let before = idle();
    offscreen::advance(Duration::from_millis(1500));
    assert_eq!(idle(), before, "let go of before the window was idle 2 s");
    for _ in 0..10 {
        offscreen::advance(Duration::from_millis(500));
    }
    assert_eq!(idle(), before + 1, "kept after 6.5 s idle");

    let hover = |x: f32| {
        w.dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, 300.0),
        })
    };
    hover(600.0);
    let first = frames(w, 1, |_| {});
    assert_eq!(
        first[0].damaged, window,
        "the first frame after idle isn't whole"
    );
    shows_a_whole_frame(w, "after idle");
    hover(700.0);
    let next = frames(w, 1, |_| {});
    assert!(
        next[0].damaged < window,
        "the frame after that drew the window whole"
    );
    shows_a_whole_frame(w, "after idle, partial again");
}
