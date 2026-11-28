//! Explore's and the artist page's shelves make the cards a page shows in the frame they come
//! in, and the rest, past the shelf's edge, two a tick in the frames after (`Shelf.made`,
//! `ExploreShelf.made`), as Home's do (`home_cards_made`). On the offscreen platform at
//! 1568x900, presenting, the clock frozen.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{ArtistData, CardItem, ExploreData, HomeShelfRow, ItemKind, ShelfShape};
use i_slint_core::items::AccessibleRole;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::support::{self, label};

const WIDTH: f32 = 1568.0;
const CARDS: usize = 30;

fn cards() -> ModelRc<CardItem> {
    let items: Vec<CardItem> = (0..CARDS)
        .map(|i| CardItem {
            id: format!("MPREb_card{i}").into(),
            kind: ItemKind::Album,
            title: format!("Card {i}").into(),
            subtitle: "Album".into(),
            ..Default::default()
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// The shelf's cards made, and those of them on screen.
fn made(scene: &Scene) -> (usize, Vec<String>) {
    let mut made = 0;
    let mut shown = Vec::new();
    label::any_where(scene, |item, l| {
        if l.starts_with("Card ") && item.accessible_role() == AccessibleRole::Button {
            made += 1;
            let r = label::rect(item);
            if r.min_x() < WIDTH && r.max_x() > 0.0 {
                shown.push(l.to_owned());
            }
        }
        false
    });
    shown.sort();
    (made, shown)
}

/// What shows comes in the first frame, not every card; all of them 240 ms on.
fn check(scene: &Scene, page: &str) {
    let w = scene.ui.window();
    let _ = support::frames(w, 1, |_| {});
    let (first, shown) = made(scene);
    assert!(!shown.is_empty(), "{page}: no card shows");
    assert!(
        first < CARDS,
        "{page}: the shelf's first frame made all {CARDS} cards, the ones past its edge too"
    );
    let _ = support::frames(w, 60, |_| {});
    let (all, later) = made(scene);
    assert_eq!(all, CARDS, "{page}: 240 ms on, not every card is made");
    assert_eq!(
        shown, later,
        "{page}: a card on screen came after the first frame"
    );
}

/// A scene on `page`, settled, then the clock frozen.
fn scene(page: &str) -> Scene {
    let scene = Scene::new(WIDTH as u32, 900, false, true).expect("scene");
    scene.open(page).expect(page);
    scene.settle();
    support::no_shortcuts(&scene);
    offscreen::freeze_clock();
    scene
}

#[test]
fn an_explore_shelf_makes_what_shows_first_and_the_rest_soon_after() {
    let scene = scene("explore");
    let shelf = HomeShelfRow {
        title: "A long shelf".into(),
        items: cards(),
        shape: ShelfShape::Cards,
        ..Default::default()
    };
    scene
        .ui
        .global::<ExploreData>()
        .set_shelves(ModelRc::new(VecModel::from(vec![shelf])));
    check(&scene, "Explore");
}

#[test]
fn an_artist_shelf_makes_what_shows_first_and_the_rest_soon_after() {
    let scene = scene("artist");
    let data = scene.ui.global::<ArtistData>();
    data.set_singles(Default::default());
    data.set_featured(Default::default());
    data.set_related(Default::default());
    data.set_albums(cards());
    check(&scene, "artist");
}
