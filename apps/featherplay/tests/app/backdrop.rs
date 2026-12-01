//! Settings › Window › Background, on the offscreen platform: there's no window of its own, so
//! the row isn't offered (as on Windows 10, before 22H2 and on Linux) and the window stays
//! Solid; offered, a chip's pick is saved, and the window still shows Solid without one. With
//! a stand-in for the window's Win32 side, the start puts the saved one under the window in
//! the order a pick does, and the caption's mode, which picks the material's dark or light
//! variant, follows the app's theme.

use std::cell::RefCell;
use std::rc::Rc;

use featherplay::app::NativeWindow;
use featherplay::snapshot::Scene;
use featherplay::ui::{SettingsData, Theme};
use featherplay_platform::window::Backdrop as Material;
use featherplay_store::Backdrop;
use i_slint_core::accessibility::AccessibilityAction;
use i_slint_core::items::AccessibleRole;
use slint::ComponentHandle;

use crate::support::{self, label};

/// The window's Win32 side on Windows 11 22H2 with Transparency effects on: what it's asked,
/// in order.
#[derive(Default)]
struct Dwm(RefCell<Vec<String>>);

impl NativeWindow for Dwm {
    fn minimise(&self) {}
    fn is_minimised(&self) -> bool {
        false
    }
    fn bring_forward(&self) {}
    fn animations_enabled(&self) -> bool {
        true
    }
    fn opaque(&self) -> Result<(), String> {
        self.0.borrow_mut().push("opaque".into());
        Ok(())
    }
    fn title_bar(&self, dark: bool, _: Option<(slint::Color, slint::Color)>) -> Result<(), String> {
        self.0
            .borrow_mut()
            .push(if dark { "dark" } else { "light" }.into());
        Ok(())
    }
    fn backdrop_conditions(&self) -> (bool, bool, bool) {
        (true, true, false)
    }
    fn backdrop(&self, material: Option<Material>) -> Result<(), String> {
        self.0.borrow_mut().push(format!("{material:?}"));
        Ok(())
    }
}

#[test]
fn the_saved_background_goes_under_the_window_at_start_after_blur_behind_goes() {
    let scene = Scene::new(1100, 800, true, false).expect("scene");
    scene.theme(true);
    scene.settle();
    let dwm = Dwm::default();
    featherplay::backdrop::install(&scene.ui, &dwm, Backdrop::Mica);
    // Blur-behind off before the backdrop goes in, as when it's picked: turned off after, it
    // left the window on the frame's plain colour. The caption dark before the material and
    // after the ground turns see-through.
    assert_eq!(*dwm.0.borrow(), ["opaque", "dark", "Some(Mica)", "dark"]);
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 1);
    assert!(scene.ui.global::<SettingsData>().get_offer_backdrop());
}

#[test]
fn on_a_backdrop_the_caption_and_the_material_follow_the_apps_theme() {
    let scene = Scene::new(1100, 800, true, false).expect("scene");
    scene.theme(true);
    scene.settle();
    let dwm = Rc::new(Dwm::default());
    scene.ctx.set_native(dwm.clone());
    featherplay::backdrop::install(&scene.ui, &*dwm, Backdrop::MicaAlt);
    assert_eq!(dwm.0.borrow().last().map(String::as_str), Some("dark"));
    // Light in the app (whatever Windows' app mode is): light Mica Alt, and dark again.
    for (dark, want) in [(false, "light"), (true, "dark")] {
        dwm.0.borrow_mut().clear();
        scene.theme(dark);
        scene.settle();
        assert_eq!(dwm.0.borrow().last().map(String::as_str), Some(want));
    }
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 2);
}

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
    support::settle_settings(&scene);
    let data = scene.ui.global::<SettingsData>();
    let theme = scene.ui.global::<Theme>();
    assert!(!data.get_offer_backdrop());
    assert!(label::any_where(&scene, |_, l| l == "Background").is_empty());
    assert!(!theme.get_see_through());

    // Offered (the real window on Windows 11 22H2 and later): Mica is picked and kept.
    data.set_offer_backdrop(true);
    support::settle_settings(&scene);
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

/// The window on Mica, as it reaches DWM (the PNG's alpha is what the material shows through):
/// the sidebar and the row at the top are the raw material, the page sits on one layer from
/// the sidebar's edge; folding, the sidebar stays raw and nothing of the page shows under it,
/// the layer's edge following the sidebar's.
#[test]
fn the_frame_is_the_raw_material_and_the_page_on_a_layer_that_follows_the_fold() {
    use std::time::Duration;

    use featherplay::offscreen;

    let scene = Scene::new(1100, 800, false, false).expect("scene");
    let theme = scene.ui.global::<Theme>();
    theme.set_motion(true);
    scene.open("home").expect("home");
    scene.theme(true);
    theme.set_backdrop(1);
    scene.settle();
    offscreen::freeze_clock();
    let alpha = |x: u32, y: u32| {
        let shot = scene.ui.window().take_snapshot().expect("snapshot");
        shot.as_slice()[(y * shot.width() + x) as usize].a
    };
    // At rest: the sidebar and the row raw, the layer (dark: #3A3A3A at 15 % on Mica) beside them.
    assert_eq!(alpha(200, 640), 0, "the sidebar");
    assert_eq!(alpha(250, 30), 0, "the row at the top");
    assert!((30..=46).contains(&alpha(250, 70)), "the page's layer");

    // Folding, 100 ms in: the labels gone, the sidebar part-way to the rail.
    label::act(&scene, "Sidebar");
    for _ in 0..25 {
        offscreen::advance(Duration::from_millis(4));
        scene.run_queued();
    }
    let shot = scene.ui.window().take_snapshot().expect("snapshot");
    let w = shot.width();
    let px = shot.as_slice();
    let a = |x: u32, y: u32| px[(y * w + x) as usize].a;
    // The layer's left edge, on a row below the sidebar's list (its covers are on the rail).
    let edge = (72..w).find(|&x| a(x, 650) > 0).expect("the layer");
    assert!(edge > 100 && edge < 230, "the sidebar's edge at {edge}");
    // The list's rows (their labels gone, the covers on the rail), above the hairline over the
    // account.
    for y in (360..600).step_by(5) {
        for x in 76..edge - 2 {
            assert_eq!(a(x, y), 0, "under the sliding sidebar at {x},{y}");
        }
    }
}

/// On Mica with Up next open, the frame runs round the page: the panel beside it and the strip
/// the bar floats in are the raw material, the page's layer ends 10 px above the bar, and the
/// bar is a layer too (see-through, no shadow, an 8 px corner). On Solid they're opaque.
#[test]
fn up_next_and_the_bars_strip_are_the_frame_and_the_bar_floats_as_a_layer() {
    use featherplay::ui::Frame;

    let scene = Scene::new(1568, 980, true, false).expect("scene");
    scene.play(true).expect("play");
    scene.open("home").expect("home");
    scene.theme(true);
    scene.ui.global::<Frame>().set_queue_open(true);
    scene.settle();
    let alpha = |x: u32, y: u32| {
        let shot = scene.ui.window().take_snapshot().expect("snapshot");
        shot.as_slice()[(y * shot.width() + x) as usize].a
    };
    // The bar: 10 px in from the window's edges, its top at 980 - 98.
    assert_eq!(alpha(1300, 700), 255, "Solid: the panel");
    assert_eq!(alpha(400, 895), 255, "Solid: the bar");

    scene.ui.global::<Theme>().set_backdrop(1);
    scene.settle();
    assert_eq!(alpha(1300, 700), 0, "the panel, below its rows");
    assert_eq!(alpha(1300, 976), 0, "under the bar");
    assert_eq!(alpha(700, 877), 0, "between the page's layer and the bar");
    assert!((30..=46).contains(&alpha(700, 860)), "the page's layer");
    let bar = alpha(400, 895);
    assert!(bar > 30 && bar < 255, "the bar's layer: {bar}");
    // Its corner: 8 px, so the pixel just inside the corner of its box is outside it.
    assert!(alpha(10, 969) < 40, "the bar's corner");
}

/// Switching between Solid, Mica and Mica Alt commits the new setting before `backdrop::apply`
/// runs, so open popups (the mini player, quick search, sign-in) read the new material instead
/// of falling back on the stale one.
#[test]
fn switching_background_saves_before_applying_so_popups_see_the_new_material() {
    struct CheckingDwm(RefCell<Vec<(Option<Material>, Backdrop)>>);

    impl NativeWindow for CheckingDwm {
        fn minimise(&self) {}
        fn is_minimised(&self) -> bool {
            false
        }
        fn bring_forward(&self) {}
        fn animations_enabled(&self) -> bool {
            true
        }
        fn opaque(&self) -> Result<(), String> {
            Ok(())
        }
        fn title_bar(
            &self,
            _: bool,
            _: Option<(slint::Color, slint::Color)>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn backdrop_conditions(&self) -> (bool, bool, bool) {
            (true, true, false)
        }
        fn backdrop(&self, material: Option<Material>) -> Result<(), String> {
            self.0
                .borrow_mut()
                .push((material, featherplay::pages::settings::backdrop()));
            Ok(())
        }
    }

    let scene = Scene::new(1280, 800, true, false).expect("scene");
    let dwm = Rc::new(CheckingDwm(RefCell::new(Vec::new())));
    scene.ctx.set_native(dwm.clone());
    scene.open("settings").expect("settings");
    scene.settle();
    support::settle_settings(&scene);
    scene.ui.global::<SettingsData>().set_offer_backdrop(true);
    support::settle_settings(&scene);

    pick(&scene, "Mica");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 1);
    pick(&scene, "Mica Alt");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 2);
    pick(&scene, "Solid");
    assert_eq!(scene.ui.global::<Theme>().get_backdrop(), 0);

    assert_eq!(
        *dwm.0.borrow(),
        [
            (Some(Material::Mica), Backdrop::Mica),
            (Some(Material::MicaAlt), Backdrop::MicaAlt),
            (None, Backdrop::Solid),
        ]
    );
}

/// Dark and Light combine cleanly with Solid, Mica and Mica Alt whether Frosted glass is on or
/// off: the frame stays raw on Mica/Mica Alt and opaque on Solid, and the frosted bar layer
/// stays translucent across both themes.
#[test]
fn frosted_glass_combines_cleanly_with_dark_light_solid_mica_and_mica_alt() {
    let scene = Scene::new(1280, 800, true, false).expect("scene");
    scene.play(true).expect("play");
    scene.open("home").expect("home");
    let theme = scene.ui.global::<Theme>();

    for dark in [true, false] {
        scene.theme(dark);
        for frosted in [false, true] {
            theme.set_frosted(frosted);
            for backdrop in [0, 1, 2] {
                theme.set_backdrop(backdrop);
                scene.settle();
                assert_eq!(theme.get_dark(), dark);
                assert_eq!(theme.get_frosted(), frosted);
                assert_eq!(theme.get_see_through(), backdrop > 0);
                let shot = scene.ui.window().take_snapshot().expect("snapshot");
                let w = shot.width();
                let a = |x: u32, y: u32| shot.as_slice()[(y * w + x) as usize].a;
                let tag = format!("dark={dark} frosted={frosted} backdrop={backdrop}");
                if backdrop == 0 {
                    assert_eq!(a(200, 640), 255, "sidebar on {tag}");
                    assert_eq!(a(250, 30), 255, "top bar on {tag}");
                } else {
                    assert_eq!(a(200, 640), 0, "raw sidebar on {tag}");
                    assert_eq!(a(250, 30), 0, "raw top bar on {tag}");
                    let bar = a(400, 740);
                    assert!(bar > 20 && bar < 255, "translucent bar ({bar}) on {tag}");
                }
            }
        }
    }
}
