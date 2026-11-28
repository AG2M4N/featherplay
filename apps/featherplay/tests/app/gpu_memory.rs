//! On the GPU (a `gpu` build), private memory, the counter the app logs, at 2560x1600 at
//! 150 % on Home with art on every cover, playing:
//! - a frame of several dirty rectangles draws without a stencil buffer the size of the
//!   window (the renderer's change 43);
//! - a window that shows nothing lets go of its kept frame and of what Skia holds unused
//!   (change 42);
//! - after a run of resizes, once the spare textures they left go, Skia's heaps go with them
//!   (change 44);
//! - a window that drew nothing for 2 s lets go of its kept frame (change 45).
//!
//! The D3D12 driver gives freed memory back to Windows a few seconds late, so a drop is
//! waited for. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::support::{FRAME_60, fixture_covers, frames, private_mb, resize, scene_at};
use featherplay::memory;
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use slint::ComponentHandle;

const W: u32 = 2560;
const H: u32 = 1600;
/// A BGRA texture the size of the window, MB.
const WINDOW_MB: f64 = (W * H * 4) as f64 / 1048576.0;

fn scene() -> Option<Scene> {
    if !offscreen::draw_on_gpu() {
        eprintln!("skipped: no GPU adapter");
        return None;
    }
    fixture_covers();
    i_slint_renderer_skia::keep_covers_once(true);
    let scene = scene_at(W, H, 1.5, "home", true);
    frames(scene.ui.window(), 30, |_| {});
    Some(scene)
}

/// Private MB once it has fallen to `at_most`, or after 10 s.
fn falls_to(at_most: f64) -> f64 {
    let since = Instant::now();
    loop {
        let mb = private_mb();
        if mb <= at_most || since.elapsed() > Duration::from_secs(10) {
            return mb;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[test]
fn frames_of_several_rectangles_draw_without_a_stencil_the_size_of_the_window() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    frames(w, 120, |_| offscreen::advance(FRAME_60));
    let split = i_slint_renderer_skia::GPU_SPLIT_FRAMES.load(Ordering::Relaxed);
    assert!(split > 0, "no frame of several rectangles");
    // What Skia holds besides the covers: the glyphs, layers and uploads of this Home, 22 MB;
    // a stencil of the window's size took it to 38 (2026-11-28).
    let mb = |b: usize| b as f64 / 1048576.0;
    let held = mb(offscreen::gpu_cache_bytes(w).expect("on the GPU"))
        - mb(i_slint_renderer_skia::covers_on_gpu_bytes());
    assert!(
        held < 1.75 * WINDOW_MB,
        "Skia holds {held:.1} MB besides the covers (a window's texture is {WINDOW_MB:.1})"
    );
}

#[test]
fn a_window_that_shows_nothing_lets_go_of_its_kept_frame_and_spare_textures() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    // A page and back: Skia keeps the layers they drew with for reuse.
    scene.open("playlist").expect("playlist");
    scene.settle();
    frames(w, 30, |_| {});
    scene.open("home").expect("home");
    scene.settle();
    frames(w, 30, |_| {});
    let shown = private_mb();
    w.set_minimized(true);
    memory::hidden(&scene.ctx, true);
    scene.settle();
    let hidden = falls_to(shown - WINDOW_MB);
    memory::hidden(&scene.ctx, false);
    w.set_minimized(false);
    // Before change 42: 2 MB.
    assert!(
        shown - hidden >= WINDOW_MB,
        "hidden: {shown:.0} MB to {hidden:.0}, under the kept frame's {WINDOW_MB:.1} MB"
    );
}

#[test]
fn after_a_run_of_resizes_skias_heaps_go_with_its_spare_textures() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    let start = private_mb();
    let compactions =
        || i_slint_renderer_skia::wgpu_30_surface::GPU_COMPACTIONS.load(Ordering::Relaxed);
    let live = &i_slint_renderer_skia::software_surface::LIVE_RESIZE;
    for _ in 0..3 {
        for (from, to) in [(W, W / 2), (W / 2, W)] {
            live.store(true, Ordering::Relaxed);
            frames(w, 16, |i| {
                let x = from as i64 + (to as i64 - from as i64) * i64::from(i + 1) / 16;
                resize(w, x as u32, H);
            });
            live.store(false, Ordering::Relaxed);
            scene.settle();
            frames(w, 4, |_| {});
        }
    }
    let resized = private_mb();
    let before = compactions();
    // The spares go once unused for 15 s; none here.
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::ZERO);
    frames(w, 2, |_| {});
    i_slint_renderer_skia::wgpu_30_surface::keep_spare_textures_for(Duration::from_secs(15));
    // Skia's allocator keeps one empty heap of its own (64 MB) for reuse. Before change 44:
    // 197 MB at first, 293 once the spares went.
    let settled = falls_to(start + 4.5 * WINDOW_MB);
    assert!(
        settled <= start + 4.5 * WINDOW_MB,
        "{start:.0} MB at first, {resized:.0} after the resizes, {settled:.0} once the spares went"
    );
    assert!(
        compactions() > before,
        "no compaction after the spares went"
    );
}

#[test]
fn an_idle_window_lets_go_of_its_kept_frame() {
    let Some(scene) = scene() else { return };
    let w = scene.ui.window();
    scene.sound(false).expect("paused");
    scene.settle();
    frames(w, 10, |_| {});
    let shown = private_mb();
    for _ in 0..12 {
        offscreen::advance(Duration::from_millis(500));
    }
    let idle = falls_to(shown - WINDOW_MB);
    assert!(
        shown - idle >= WINDOW_MB,
        "idle: {shown:.0} MB to {idle:.0}, under the kept frame's {WINDOW_MB:.1} MB"
    );
}
