//! Now playing opened on a song that started while another page showed has that song's
//! cover, not the one it showed last. The page used to keep the last song's cover in its
//! slot: opened again, the slot's art came back from memory at once and was held for its
//! colours, and the half second's wait then landed it over the new song's, which had come
//! in the meantime (2026-12-03: Paparazzi shown with the cover of the song before it).
//! On the offscreen platform with the fixtures' art, the clock frozen; no window is shown.

use featherplay::snapshot::Scene;
use featherplay::ui::NowPlayingData;
use slint::{ComponentHandle, Image};

use crate::support::{idle, scene_at, settle_in_frames, show};

/// The playing song's cover at the size Now playing asks for (`now_playing::COVER` and
/// `COVER_WIDE`), from the in-memory cache.
fn playing_cover(scene: &Scene) -> (String, Image) {
    let url = scene
        .ctx
        .with_player(|s| s.and_then(|s| s.current.as_ref()?.thumbnail.clone()))
        .expect("a cover");
    let px = if scene.ui.global::<NowPlayingData>().get_cover_wide() {
        560
    } else {
        440
    };
    let got = std::rc::Rc::new(std::cell::RefCell::new(None));
    let into = got.clone();
    scene
        .ctx
        .covers
        .load(&url, px, move |img| *into.borrow_mut() = Some(img));
    settle_in_frames(scene);
    let img = got.borrow_mut().take().expect("the cover loaded");
    (url, img)
}

#[test]
fn now_playing_opens_on_the_cover_of_the_song_that_started_elsewhere() {
    let scene = scene_at(1600, 1000, 1.0, "now-playing", false);
    // A song on the page: its cover is the page's and stays in memory.
    scene.play_track(false, 1).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    let (before_url, before) = playing_cover(&scene);
    assert!(
        scene.ui.global::<NowPlayingData>().get_cover() == before,
        "the first song's cover isn't on the page"
    );

    // Another song starts while Home shows.
    show(&scene, "home");
    scene.play_track(false, 3).expect("track");
    settle_in_frames(&scene);
    idle(&scene, 240);
    let (after_url, after) = playing_cover(&scene);
    assert_ne!(before_url, after_url, "the two songs share a cover");

    // Back on Now playing, well past the half second a cover waits for its colours.
    scene.open("now-playing").expect("now playing");
    settle_in_frames(&scene);
    idle(&scene, 360);
    let shown = scene.ui.global::<NowPlayingData>().get_cover();
    assert!(
        shown != before,
        "Now playing shows the last song's cover again"
    );
    assert!(
        shown == after,
        "Now playing doesn't show the playing song's cover"
    );
}
