//! Opening or closing a fold-out on Settings (an expander: Sleep timer, Start when you sign
//! in, Global hotkeys, Quick search from anywhere, the API server) moves nothing sideways:
//! every frame of the unfold and the fold, the switches stay where they were and the page
//! doesn't scroll across (its content as wide as the view, its scroll indicator drawn over
//! it). On the offscreen platform with the fixtures, motion on; no window is shown.

use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, QuickKeyData, SettingsData};
use i_slint_core::accessibility::AccessibleStringProperty;
use i_slint_core::item_tree::{ItemRc, ParentItemTraversalMode};
use i_slint_core::items::{AccessibleRole, Flickable};
use i_slint_core::lengths::LogicalLength;
use slint::{ComponentHandle, LogicalPosition};

use crate::support::{self, label};

/// The expanders on the page (not the bar's) whose label passes `keep`.
fn expanders(scene: &Scene, mut keep: impl FnMut(&str) -> bool) -> Vec<ItemRc> {
    label::any_where(scene, |item, l| {
        keep(l)
            && item.accessible_role() == AccessibleRole::Button
            && item.accessible_string_property(AccessibleStringProperty::Expandable)
                == Some("true".into())
            && flickable_over(item).is_some()
    })
}

pub fn flickable_over(item: &ItemRc) -> Option<ItemRc> {
    let mut up = item.parent_item(ParentItemTraversalMode::StopAtPopups);
    while let Some(p) = up {
        if p.downcast::<Flickable>().is_some() {
            return Some(p);
        }
        up = p.parent_item(ParentItemTraversalMode::StopAtPopups);
    }
    None
}

fn page_flickable(item: &ItemRc) -> ItemRc {
    flickable_over(item).expect("the expander isn't on a scrolling page")
}

/// What a sideways move would change: the page's scroll across, and the left edge of every
/// switch on it. The page's content is never wider than its view.
fn across(scene: &Scene, flick: &ItemRc) -> (f32, Vec<f32>) {
    let f = flick.downcast::<Flickable>().expect("flickable");
    let f = f.as_pin_ref();
    let content_w = Flickable::FIELD_OFFSETS
        .content_width()
        .apply_pin(f)
        .get()
        .0;
    assert_eq!(
        content_w,
        flick.geometry().width(),
        "the page's content is wider than its view: it scrolls across"
    );
    let switches = label::any_where(scene, |item, _| {
        item.accessible_role() == AccessibleRole::Switch
    })
    .iter()
    .map(|s| label::rect(s).origin.x)
    .collect();
    (
        Flickable::FIELD_OFFSETS.content_x().apply_pin(f).get().0,
        switches,
    )
}

/// Scrolls the page so `item` is a third of the way down its view, as far as it scrolls.
pub fn bring_up(item: &ItemRc) {
    let flick = page_flickable(item);
    let f = flick.downcast::<Flickable>().expect("flickable");
    let f = f.as_pin_ref();
    let view = label::rect(&flick);
    let y = Flickable::FIELD_OFFSETS.content_y().apply_pin(f);
    let h = Flickable::FIELD_OFFSETS
        .content_height()
        .apply_pin(f)
        .get()
        .0;
    let off = label::rect(item).origin.y - (view.origin.y + view.height() / 3.0);
    let to = (y.get().0 - off).clamp(view.height() - h, 0.0);
    y.set(LogicalLength::new(to));
}

/// Settings at `width`×`height` physical pixels at `scale`, every fold-out's switch on;
/// each one closed and opened by a click, as the user does, checked every frame.
fn nothing_moves_across(width: u32, height: u32, scale: f32) {
    let scene = support::scene_at(width, height, scale, "settings", false);
    scene.ui.global::<Frame>().set_queue_open(false);
    let data = scene.ui.global::<SettingsData>();
    // Global hotkeys and Quick search from anywhere show where the system has them (not on
    // Linux): shown here on every system, so each fold-out is checked.
    data.set_has_hotkeys(true);
    data.set_sleep_timer(true);
    data.set_start_with_system(true);
    data.set_hotkeys(true);
    data.set_local_api(true);
    scene.ui.global::<QuickKeyData>().set_on(true);
    support::idle(&scene, 120);
    let mut names: Vec<String> = expanders(&scene, |_| true)
        .iter()
        .filter_map(|b| b.accessible_string_property(AccessibleStringProperty::Label))
        .map(|l| l.to_string())
        .collect();
    names.dedup();
    assert!(
        names.iter().any(|n| n == "Quick search from anywhere") && names.len() >= 4,
        "only {names:?} to open"
    );
    for name in &names {
        let find = || expanders(&scene, |l| l == name).remove(0);
        bring_up(&find());
        support::idle(&scene, 60);
        let flick = page_flickable(&find());
        let before = across(&scene, &flick);
        let open = || find().accessible_string_property(AccessibleStringProperty::Expanded);
        for click in 0..2 {
            let was = open();
            let c = label::rect(&find()).center();
            support::click(&scene, LogicalPosition::new(c.x, c.y));
            for frame in 0..120 {
                support::step(&scene);
                assert_eq!(
                    across(&scene, &flick),
                    before,
                    "click {click} on {name:?} moved the page across, frame {frame}"
                );
            }
            assert_ne!(open(), was, "click {click} missed {name:?}");
        }
    }
}

#[test]
fn opening_a_fold_out_moves_nothing_across_at_1100() {
    nothing_moves_across(1100, 800, 1.0);
}

#[test]
fn opening_a_fold_out_moves_nothing_across_wide_at_150_percent() {
    nothing_moves_across(2560, 1440, 1.5);
}
