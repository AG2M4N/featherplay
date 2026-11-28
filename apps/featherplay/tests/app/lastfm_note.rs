//! Last.fm refused featherplay's built-in key (`UiEvent::LastfmKeyRefused`), on Home
//! offscreen with no controller: the test plays its part. The note shows once, says how many
//! scrobbles wait, tells the controller it showed, and its primary button opens Settings with
//! the ListenBrainz token dialog; in the tray it waits for the window. Each test is its own
//! run (nextest).

use featherplay::app;
use featherplay::controller::{AccountAction, AccountEvent, Action, UiEvent};
use featherplay::router::Page;
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LastfmNote, SettingsData, SettingsDialog};
use slint::ComponentHandle;

use crate::support::{click, label};

const TITLE: &str = "Last.fm needs your own key now";

fn home() -> Scene {
    let scene = Scene::new(1100, 760, true, false).expect("scene");
    scene.ui.show().expect("show");
    scene.open("home").expect("home");
    scene.settle();
    scene
}

/// The controller's two events at a refusal of the built-in key, 23 scrobbles waiting.
fn refused(scene: &Scene) {
    app::on_event(UiEvent::AccountNotice(AccountEvent::LastfmRefused {
        builtin: true,
        waiting: Some(23),
    }));
    app::on_event(UiEvent::LastfmKeyRefused);
    scene.settle();
}

/// How many times the window told the controller it showed the note.
fn acks(scene: &Scene) -> usize {
    scene
        .take_actions()
        .iter()
        .filter(|a| matches!(a, Action::Account(AccountAction::LastfmRefusalShown)))
        .count()
}

#[test]
fn the_note_shows_once_and_use_listenbrainz_opens_the_token_dialog() {
    let scene = home();
    scene.take_actions();
    refused(&scene);
    let note = scene.ui.global::<LastfmNote>();
    assert!(note.get_open(), "the refusal didn't open the note");
    for words in [TITLE, "Add my key", "Not now", "Use ListenBrainz"] {
        assert!(label::shows(&scene, words), "the note lacks {words:?}");
    }
    assert_eq!(acks(&scene), 1, "the note's showing wasn't told once");

    // Asked again while it's open: the same note, nothing more told.
    refused(&scene);
    assert!(note.get_open());
    assert_eq!(acks(&scene), 0);

    let r = *label::rects(&scene, "Use ListenBrainz")
        .last()
        .expect("button");
    let c = r.center();
    click(&scene, slint::LogicalPosition::new(c.x, c.y));
    scene.settle();
    assert!(!note.get_open(), "Use ListenBrainz didn't close the note");
    assert_eq!(scene.ctx.current_page(), Page::Settings);
    assert_eq!(
        scene.ui.global::<SettingsData>().get_dialog(),
        SettingsDialog::ListenbrainzToken
    );
}

#[test]
fn in_the_tray_the_note_waits_for_the_window() {
    let scene = home();
    scene.take_actions();
    scene.ui.global::<Frame>().set_hidden(true);
    scene.ui.hide().expect("hide");
    refused(&scene);
    let note = scene.ui.global::<LastfmNote>();
    assert!(
        !note.get_open(),
        "the note opened with the window in the tray"
    );
    assert_eq!(acks(&scene), 0, "an unseen note was told as shown");

    scene.ui.global::<Frame>().set_hidden(false);
    scene.ui.show().expect("show");
    featherplay::lastfm_note::window_shown(&scene.ctx);
    scene.settle();
    assert!(note.get_open(), "the note didn't show with the window");
    assert_eq!(acks(&scene), 1);
}
