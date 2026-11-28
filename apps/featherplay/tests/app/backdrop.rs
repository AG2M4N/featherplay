//! Settings › Window › Background, on the offscreen platform: there's no window of its own, so
//! the row isn't offered (as on Windows 10, before 22H2 and on Linux) and the window stays
//! Solid; offered, a chip's pick is saved, and the window still shows Solid without one.

use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, Theme};
use featherplay_store::Backdrop;
use i_slint_core::accessibility::AccessibilityAction;
use i_slint_core::items::AccessibleRole;
use slint::ComponentHandle;

use crate::support::label;

/// A press on the chip labelled `name`, as a screen reader makes it (it may lie below the
/// page's fold).
fn pick(scene: &Scene, name: &str) {
    let chips = label::any_where(scene, |i, l| {
        l == name && i.accessible_role() == AccessibleRole::Tab
    });
    assert_eq!(chips.len(), 1, "{name}");
    chips[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
}

#[test]
fn background_is_offered_only_with_a_window_of_its_own_and_a_pick_is_saved() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.open("settings").expect("settings");
    scene.settle();
    // The Window section's rows are made a tick each after the page's first frame.
    let made = || {
        for _ in 0..8 {
            scene.ui.window().take_snapshot().expect("snapshot");
            std::thread::sleep(std::time::Duration::from_millis(2));
            scene.settle_once();
        }
    };
    made();
    let data = scene.ui.global::<SettingsData>();
    let theme = scene.ui.global::<Theme>();
    assert!(!data.get_offer_backdrop());
    assert!(label::any_where(&scene, |_, l| l == "Background").is_empty());
    assert!(!theme.get_see_through());

    // Offered (the real window on Windows 11 22H2 and later): Mica is picked and kept.
    data.set_offer_backdrop(true);
    made();
    assert!(!label::any_where(&scene, |_, l| l == "Background").is_empty());
    pick(&scene, "Mica");
    assert_eq!(data.get_backdrop(), 1);
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Mica);
    // Without a window for DWM to draw under, the ground stays solid.
    assert_eq!(theme.get_backdrop(), 0);
    assert!(!data.get_transparency_off());
    pick(&scene, "Solid");
    assert_eq!(featherplay::pages::settings::backdrop(), Backdrop::Solid);
}
