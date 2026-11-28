//! On a system backdrop the page's content, scrolled up under the row at the window's top,
//! fades into the page's layer over a strip below the layer's top edge, rather than being cut
//! on that edge; the edge itself stays drawn over it.
//!
//! The window's pixels are composed over the material's plain colour (`Theme.material`), as
//! Windows shows it when it drops the material; with `FEATHERPLAY_TEST_SHOTS` they're also
//! saved over a tinted stand-in for the material.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::Theme;
use slint::{ComponentHandle, LogicalPosition, Rgba8Pixel, SharedPixelBuffer};

use crate::support::{frames, pixels, wheel_run};

/// The row at the window's top: the layer's top edge.
const EDGE: u32 = 48;
/// The layer's corner, kept clear of the fade.
const R: f32 = 8.0;

/// The material's plain colours (`Theme.material`): Mica, Mica Alt; dark, light.
fn plain(backdrop: i32, dark: bool) -> [u8; 3] {
    match (backdrop, dark) {
        (1, true) => [0x20; 3],
        (1, false) => [0xF3; 3],
        (_, true) => [0x0A; 3],
        (_, false) => [0xDA; 3],
    }
}

/// A tinted stand-in for the real material, for the saved pictures only.
fn tinted(backdrop: i32, dark: bool) -> [u8; 3] {
    match (backdrop, dark) {
        (1, true) => [26, 33, 45],
        (1, false) => [238, 244, 249],
        (_, true) => [0, 11, 32],
        (_, false) => [205, 221, 237],
    }
}

/// `shot` over a flat `ground`, opaque.
fn over(shot: &SharedPixelBuffer<Rgba8Pixel>, ground: [u8; 3]) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut out = shot.clone();
    for p in out.make_mut_slice() {
        let a = u16::from(p.a);
        let mix = |c: u8, g: u8| ((u16::from(c) * a + u16::from(g) * (255 - a) + 127) / 255) as u8;
        *p = Rgba8Pixel {
            r: mix(p.r, ground[0]),
            g: mix(p.g, ground[1]),
            b: mix(p.b, ground[2]),
            a: 255,
        };
    }
    out
}

fn scene(width: u32, height: u32) -> Scene {
    let scene = Scene::new(width, height, true, true).expect("scene");
    scene.play(false).expect("player");
    scene.open("home").expect("home");
    scene.settle();
    offscreen::freeze_clock();
    scene
}

/// On every page that scrolls under the row, on Mica and Mica Alt, dark and light: at rest the
/// layer shows no band under its edge; scrolled, nothing of the page is cut on that edge. The
/// edge row is the edge over the layer all along it, and the row under it at most a trace of
/// the content.
#[test]
fn on_a_backdrop_content_fades_under_the_layers_top_edge() {
    let scene = scene(1280, 800);
    let ui = &scene.ui;
    let theme = ui.global::<Theme>();
    let w = ui.window();
    let mut cut = Vec::new();
    for page in [
        "home", "settings", "library", "stats", "search", "album", "playlist", "artist",
    ] {
        for (backdrop, material) in [(1, "mica"), (2, "mica-alt")] {
            for dark in [true, false] {
                scene.theme(dark);
                theme.set_backdrop(backdrop);
                scene.open(page).expect("page");
                scene.settle();
                frames(w, 60, |_| {});
                let (x0, x1) = (ui.get_page_x(), ui.get_page_x() + ui.get_page_width());
                let at = LogicalPosition::new((x0 + x1) / 2.0, 500.0);
                // At its top (a page opened again keeps where it was).
                wheel_run(w, at, 12, 2.0);
                let what = format!("{page}-{material}-{}", if dark { "dark" } else { "light" });
                let rest = over(
                    &w.take_snapshot().expect("snapshot"),
                    tinted(backdrop, dark),
                );
                pixels::save(&format!("{what}-rest"), &rest);
                // At rest the strip under the edge is the layer, as below it, even where the
                // material is tinted (the fade's colour is the plain one).
                let banded = ((x0 + R + 2.0) as u32..(x1 - R - 2.0) as u32)
                    .filter(|&x| {
                        let p = |y: u32| rest.as_slice()[(y * rest.width() + x) as usize];
                        let (a, b) = (p(EDGE + 1), p(EDGE + 14));
                        a.r.abs_diff(b.r)
                            .max(a.g.abs_diff(b.g))
                            .max(a.b.abs_diff(b.b))
                            > 1
                    })
                    .count();
                if banded > 0 {
                    cut.push(format!(
                        "{what}: at rest, {banded} columns banded under the edge"
                    ));
                }
                wheel_run(w, at, 3, -1.0);
                let shot = w.take_snapshot().expect("snapshot");
                pixels::save(&what, &over(&shot, tinted(backdrop, dark)));
                let flat = over(&shot, plain(backdrop, dark));
                let (px, width) = (flat.as_slice(), flat.width());
                let row = |y: u32| {
                    ((x0 + R + 2.0) as u32..(x1 - R - 2.0) as u32)
                        .map(move |x| px[(y * width + x) as usize])
                };
                // The edge row's colour, from where nothing of the page lies at its left. Album,
                // playlist and artist pages keep their own scrim, a trace of content through it.
                let edge = row(EDGE).next().expect("the edge");
                let off = |a: &Rgba8Pixel, b: &Rgba8Pixel| {
                    [a.r.abs_diff(b.r), a.g.abs_diff(b.g), a.b.abs_diff(b.b)]
                        .into_iter()
                        .max()
                        .unwrap_or(0)
                };
                let on = row(EDGE).map(|p| off(&p, &edge)).max().unwrap_or(0);
                let under = row(EDGE + 1).map(|p| off(&p, &edge)).max().unwrap_or(0);
                if on > 10 || under > 28 {
                    cut.push(format!(
                        "{what}: {on} levels off on the edge, {under} under it"
                    ));
                }
            }
        }
    }
    assert!(cut.is_empty(), "content cut on the layer's edge: {cut:#?}");
}
