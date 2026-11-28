//! The Stats page (`pages::stats`) over a record of the test's own: its period chips, and
//! the line it shows with nothing played.

use featherplay::snapshot::Scene;
use featherplay_controller::stats::Now;
use featherplay_store::Paths;
use featherplay_store::stats::{self, Artist, PlayRecord};

use crate::support::label;

/// A play of `id` this long ago, in local time (the offset 0, so the start is the wall
/// clock's).
fn play(id: &str, ago: i64) -> PlayRecord {
    PlayRecord {
        v: stats::VERSION,
        start: Now::current().0 - ago,
        id: id.into(),
        title: id.into(),
        artists: vec![Artist {
            name: "Artist".into(),
            id: None,
        }],
        duration: Some(200),
        heard: 200,
        ..PlayRecord::default()
    }
}

fn stats_page() -> Scene {
    let scene = Scene::new(1100, 900, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("stats").expect("stats");
    scene.settle();
    scene
}

/// It opens on Month, with this month's play; All time counts last year's too.
#[test]
fn the_period_chips_change_what_is_counted() {
    let dir = stats::dir(&Paths::resolve());
    stats::append(&dir, &play("old", 400 * 86_400)).expect("a play last year");
    stats::append(&dir, &play("new", 60)).expect("a play now");
    let scene = stats_page();
    assert!(label::shows(&scene, "Plays: 1"), "this month's play");
    label::press(&scene, "All time");
    assert!(label::shows(&scene, "Plays: 2"), "every play");
    assert!(!label::shows(&scene, "Earlier"), "all time has no stepper");
    label::press(&scene, "Month");
    label::press(&scene, "Earlier");
    assert!(
        label::shows(&scene, "Nothing played in this period."),
        "last month had none"
    );
}

/// With nothing recorded, the page is its title and a line: no chips.
#[test]
fn nothing_played_is_a_line_of_text() {
    let scene = stats_page();
    assert!(label::shows(&scene, "Nothing played yet"));
    assert!(!label::shows(&scene, "Month"), "no chips");
}
