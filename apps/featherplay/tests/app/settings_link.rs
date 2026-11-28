//! Settings' text links ease as the app's other controls do: "Reset lyrics settings" (a
//! `TextLink`, as are the others) brightens its underline over `Theme.t-hover` under the
//! pointer and dims its text as long when pressed, never at once; and after a reset the
//! controls it changed (Text size's chips) ease to their new state, labels with their fills,
//! rather than snapping. On the offscreen platform with the fixtures, motion on; no window
//! is shown.

use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LyricsData, SettingsData};
use i_slint_core::items::{AccessibleRole, ComplexText, SimpleText};
use slint::{Color, ComponentHandle, LogicalPosition};

use crate::settings_shift::{bring_up, flickable_over};
use crate::support::{self, label};

const LINK: &str = "Reset lyrics settings";

/// How bright the link's box is, all of it: its text and its underline.
fn brightness(scene: &Scene, at: &label::LogicalRect) -> u64 {
    let shot = support::frame(scene);
    let mut sum = 0;
    for y in at.min_y() as u32..at.max_y() as u32 {
        for x in at.min_x() as u32..at.max_x() as u32 {
            let p = shot.get_pixel(x, y).0;
            sum += u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]);
        }
    }
    sum
}

/// What `look` reads before `act`, then each frame for `n` frames (4 ms each) after it.
fn over_frames<T>(
    scene: &Scene,
    n: usize,
    act: impl FnOnce(),
    mut look: impl FnMut() -> T,
) -> Vec<T> {
    let mut seen = vec![look()];
    act();
    for _ in 0..n {
        support::step(scene);
        seen.push(look());
    }
    seen
}

/// Whether `seen` goes from its first value to its last through one in between.
fn eases<T: PartialOrd + Copy + std::fmt::Debug>(seen: &[T]) -> bool {
    let (a, b) = (seen[0], seen[seen.len() - 1]);
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    a != b && seen.iter().any(|&v| lo < v && v < hi)
}

/// The colour of the shown text labelled `text` on the page.
fn text_colour(scene: &Scene, text: &str) -> Color {
    let item = label::any_where(scene, |item, l| {
        l == text
            && item.accessible_role() == AccessibleRole::Text
            && flickable_over(item).is_some()
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no {text:?} on the page"));
    if let Some(t) = item.downcast::<ComplexText>() {
        ComplexText::FIELD_OFFSETS
            .color()
            .apply_pin(t.as_pin_ref())
            .get()
            .color()
    } else if let Some(t) = item.downcast::<SimpleText>() {
        SimpleText::FIELD_OFFSETS
            .color()
            .apply_pin(t.as_pin_ref())
            .get()
            .color()
    } else {
        panic!("{text:?} isn't a text");
    }
}

fn level(c: Color) -> u32 {
    u32::from(c.red()) + u32::from(c.green()) + u32::from(c.blue())
}

#[test]
fn the_reset_link_eases_and_so_do_the_chips_it_resets() {
    let scene = support::scene_at(1100, 800, 1.0, "settings", false);
    scene.ui.global::<Frame>().set_queue_open(false);
    scene.ui.global::<SettingsData>().set_lyrics(true);
    let lyrics = scene.ui.global::<LyricsData>();
    lyrics.invoke_pick_size(2);
    support::idle(&scene, 120);
    assert!(lyrics.get_resettable(), "Large isn't a change to reset");
    let link = || label::find(&scene, LINK).unwrap_or_else(|| panic!("no {LINK:?}"));
    let found = label::any_where(&scene, |_, l| l == LINK);
    bring_up(&found[0]);
    support::idle(&scene, 60);
    let at = label::rect(&link());
    let c = at.center();
    let centre = LogicalPosition::new(c.x, c.y);

    // Under the pointer, the underline brightens through the shades between.
    let hover = over_frames(
        &scene,
        40,
        || support::point(&scene, centre),
        || brightness(&scene, &at),
    );
    assert!(eases(&hover), "the hover didn't ease: {hover:?}");
    // Pressed, the text dims as gradually.
    let press = over_frames(
        &scene,
        40,
        || support::press(&scene, centre),
        || brightness(&scene, &at),
    );
    assert!(eases(&press), "the press didn't ease: {press:?}");
    support::release(&scene, support::away(&scene));
    support::idle(&scene, 60);
    assert!(
        !lyrics.get_reset_asked(),
        "a press let go off the link asked for the reset"
    );

    // Reset: Large lets go of the fill and Medium takes it, each label easing with it.
    let reset = over_frames(
        &scene,
        40,
        || lyrics.invoke_reset(),
        || {
            (
                level(text_colour(&scene, "Medium")),
                level(text_colour(&scene, "Large")),
            )
        },
    );
    assert_eq!(lyrics.get_size(), 1, "not back to Medium");
    let medium: Vec<u32> = reset.iter().map(|r| r.0).collect();
    let large: Vec<u32> = reset.iter().map(|r| r.1).collect();
    assert!(eases(&medium), "Medium's label snapped: {medium:?}");
    assert!(eases(&large), "Large's label snapped: {large:?}");
}
