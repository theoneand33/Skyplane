use cg_core::models::{Point2D, Rect2D};
use cg_ui::placement::{Position, RESTING, bar_screen, drag, frame, nearest_screen, opens_down};

const AREA: (f32, f32) = (1280.0, 676.0);

#[test]
fn every_preset_is_found_again_after_a_drag_to_it() {
    for position in [Position::BottomLeft, Position::BottomCenter, Position::BottomRight, Position::TopCenter] {
        let [x, y] = position.corner(AREA);
        assert_eq!(Position::at([x + 2.0, y - 3.0], AREA), position);
    }
}

#[test]
fn a_free_position_fits_another_screen() {
    let position = Position::at([10.0 + 0.25 * 1020.0, 300.0], AREA);
    let Position::Custom { x, .. } = position else { panic!("{position:?}") };
    assert!((x - 0.25).abs() < 0.001);
    let [x, y] = position.corner((800.0, 500.0));
    assert!((x - (10.0 + 0.25 * 540.0)).abs() < 0.01 && y > 10.0 && y < 450.0);
}

#[test]
fn a_dragged_bar_snaps_to_the_middle_and_the_edges_and_stays_on_the_screen() {
    let [middle, rail] = Position::BottomCenter.corner(AREA);
    assert_eq!(drag([middle + 17.0, 300.0], AREA), ([middle, 300.0], true));
    assert_eq!(drag([100.0, rail - 13.0], AREA), ([100.0, rail], false));
    assert_eq!(drag([-500.0, 5_000.0], AREA).0, [10.0, AREA.1 - RESTING.1 - 10.0]);
}

#[test]
fn it_opens_towards_the_middle_of_the_screen() {
    let bottom = Position::BottomCenter.corner(AREA);
    let top = Position::TopCenter.corner(AREA);
    assert!(!opens_down(bottom, AREA) && opens_down(top, AREA));

    let open = frame(bottom, (544.0, 328.0), AREA);
    assert_eq!((open.bottom(), open.middle()[0]), (bottom[1] + RESTING.1, AREA.0 / 2.0));
    assert_eq!(frame(top, (544.0, 328.0), AREA).y, top[1]);
}

#[test]
fn an_open_bar_in_a_corner_stays_on_the_screen() {
    let open = frame(Position::BottomLeft.corner(AREA), (544.0, 328.0), AREA);
    assert_eq!(open.x, 10.0);
    let open = frame(Position::BottomRight.corner(AREA), (544.0, 328.0), AREA);
    assert_eq!(open.right(), AREA.0 - 10.0);
}

#[test]
fn a_bar_larger_than_the_screen_gets_what_there_is() {
    let small = (400.0, 260.0);
    let open = frame(Position::BottomCenter.corner(small), (544.0, 328.0), small);
    assert_eq!((open.x, open.y, open.right(), open.bottom()), (10.0, 10.0, 390.0, 250.0));
}

#[test]
fn the_active_bar_stays_centred_on_the_resting_one() {
    let corner = Position::BottomCenter.corner(AREA);
    let active = frame(corner, (146.0, 44.0), AREA);
    assert_eq!(active.middle(), [corner[0] + RESTING.0 / 2.0, corner[1] + RESTING.1 / 2.0]);
}

#[test]
fn the_bar_is_on_the_wanted_screen_while_it_is_there() {
    let screens = [(Some("eDP-1"), false), (Some("DP-2"), true), (Some("HDMI-A-1"), false)];
    assert_eq!(bar_screen(&screens, Some("HDMI-A-1")), 2);
    assert_eq!((bar_screen(&screens, None), bar_screen(&screens, Some("DP-9"))), (1, 1));
    assert_eq!((bar_screen(&[(None, false)], None), bar_screen(&[], Some("DP-2"))), (0, 0));
}

#[test]
fn a_place_between_the_screens_belongs_to_the_nearest_one() {
    let screens = [Rect2D::new(0.0, 0.0, 1920.0, 1080.0), Rect2D::new(1920.0, 200.0, 1280.0, 720.0)];
    let on = |x: f64, y: f64| nearest_screen(&screens, Point2D::new(x, y));
    assert_eq!((on(10.0, 10.0), on(2000.0, 300.0)), (0, 1));
    assert_eq!((on(2500.0, 100.0), on(-5.0, 2000.0)), (1, 0));
    assert_eq!(nearest_screen(&[], Point2D::new(1.0, 1.0)), 0);
}
