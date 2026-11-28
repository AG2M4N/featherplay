//! A Home shelf makes the cards a page shows in the frame it comes in, and the rest, past the
//! page's edge, a few a tick in the frames after (`TileShelf.made`): a Home opening made every
//! card of every shelf it showed in one frame. Nothing that shows comes late, and the rest are
//! all there soon after. On the offscreen platform at 1568x900, presenting, the clock frozen.

use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{CardItem, HomeData, HomeShelfRow, ItemKind, ShelfShape};
use i_slint_core::items::AccessibleRole;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::support::{self, label};

const WIDTH: f32 = 1568.0;
const TILES: usize = 30;

/// The shelf's tiles made, and those of them on screen.
fn tiles(scene: &Scene) -> (usize, Vec<String>) {
    let mut made = 0;
    let mut shown = Vec::new();
    label::any_where(scene, |item, l| {
        if l.starts_with("Tile ") && item.accessible_role() == AccessibleRole::Button {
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

#[test]
fn a_shelf_makes_what_shows_first_and_the_rest_soon_after() {
    let scene = Scene::new(WIDTH as u32, 900, false, true).expect("scene");
    scene.open("home").expect("home");
    scene.settle();
    support::no_shortcuts(&scene);
    offscreen::freeze_clock();
    let items: Vec<CardItem> = (0..TILES)
        .map(|i| CardItem {
            id: format!("MPREb_tile{i}").into(),
            kind: ItemKind::Album,
            title: format!("Tile {i}").into(),
            subtitle: "Album".into(),
            ..Default::default()
        })
        .collect();
    let shelf = HomeShelfRow {
        title: "A long shelf".into(),
        items: ModelRc::new(VecModel::from(items)),
        shape: ShelfShape::Cards,
        ..Default::default()
    };
    let data = scene.ui.global::<HomeData>();
    data.set_shelves(ModelRc::new(VecModel::from(vec![shelf])));
    let w = scene.ui.window();
    let _ = support::frames(w, 1, |_| {});
    let (first, shown) = tiles(&scene);
    assert!(!shown.is_empty(), "no tile shows");
    assert!(
        first < TILES,
        "the shelf's first frame made all {TILES} tiles, the ones past the page's edge too"
    );
    let _ = support::frames(w, 60, |_| {});
    let (made, later) = tiles(&scene);
    assert_eq!(made, TILES, "240 ms on, not every tile is made");
    assert_eq!(
        shown, later,
        "a tile on screen came after the shelf's first frame"
    );
}
