//! The lists' scroll bars move as the app's own motion does, on the offscreen platform with
//! fixture data (no window is shown): in a snapshot (`Theme.still`) a hover that crosses a
//! playlist and its scroll bar starts no animation, so the bar can't be caught half grown.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{PlaylistData, TrackRow};
use slint::{ComponentHandle, LogicalPosition, Model};

use crate::support::{self, long_rows};

#[test]
fn hovering_across_a_list_and_its_scroll_bar_animates_nothing_when_still() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("playlist").expect("playlist");
    scene.settle();
    // Long enough to scroll, so the bar shows.
    let data = scene.ui.global::<PlaylistData>();
    let rows: Vec<TrackRow> = data.get_tracks().iter().collect();
    data.set_tracks(long_rows(&rows, 92));
    scene.settle();
    let w = scene.ui.window();
    support::run_for(w, 100);
    let width = w.size().to_logical(w.scale_factor()).width;
    let mut x = 0.0;
    while x < width {
        support::point(w, LogicalPosition::new(x, 420.0));
        offscreen::advance(support::FRAME_240);
        w.take_snapshot().expect("snapshot");
        assert!(
            !w.has_active_animations(),
            "an animation ran with the pointer at x {x}"
        );
        x += 4.0;
    }
}
