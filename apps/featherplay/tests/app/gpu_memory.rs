//! On the GPU (a `gpu` build), private memory, the counter the app logs, at 2560x1600 at
//! 150 % on Home with art on every cover, playing:
//! - a window that shows nothing lets go of its kept frame and of what Skia holds unused (the
//!   renderer's change 42).
//!
//! The D3D12 driver gives freed memory back to Windows a few seconds late, so a drop is
//! waited for. Skipped with no GPU adapter.

#![cfg(feature = "gpu")]

use std::time::{Duration, Instant};

use crate::support::{fixture_covers, frames, private_mb, scene_at};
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
