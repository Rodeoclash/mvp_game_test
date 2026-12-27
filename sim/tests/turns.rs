//! Turns that take no tick: whoever stands looks around for free.

mod common;

use common::{
    BACK, BURST_TURN_CAP, FORWARD, IDLE, JUMP, NORTH, Plan, TICKS, TURN_CAP, decode_trace,
    distance, forward, idle, match_of, play, player, sim, turn,
};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::{Player, State};

fn alone(banked: u16) -> State {
    match_of(&[Player {
        banked,
        ..player([0.0; 3], NORTH)
    }])
}

/// The yaw after each tick, and that in the state after the slice.
fn yaws(plan: Plan) -> (Vec<i32>, i32) {
    let (end, ticks) = play(&sim(), &alone(0), &[plan]);
    let yaws = ticks.iter().map(|tick| tick.players[0].yaw).collect();
    (yaws, end.players[0].yaw)
}

#[test]
fn a_standing_turn_has_no_cap_and_takes_no_tick() {
    let turned = idle().turn(17000, 0).turn(9000, -8000).hold(FORWARD, TICKS);
    let (end, ticks) = play(&sim(), &alone(0), &[turned]);
    // All of it comes before the first of the 60 timed frames, which then walk the
    // whole 7 m that way: 260 degrees to the left are 100 to the right.
    assert_eq!(
        (ticks[0].players[0].yaw, ticks[0].players[0].pitch),
        (26000, -8000)
    );
    let angle = 100f32.to_radians();
    let expected = [7.0 * angle.sin(), 0.0, -7.0 * angle.cos()];
    let walked = end.players[0].pos;
    assert!(distance(walked, expected) < 0.05, "{walked:?}");
}

#[test]
fn turns_come_before_the_timed_frame_that_follows_them() {
    let (yaws, end) = yaws(
        forward(3)
            .turn(9000, 0)
            .hold(IDLE, 2)
            .turn(1000, 0)
            .hold(BACK, 1),
    );
    assert_eq!(yaws[..7], [0, 0, 0, 9000, 9000, 10000, 10000]);
    assert_eq!(end, 10000);
}

#[test]
fn a_turn_at_the_end_is_made_in_the_tick_after_the_last_timed_frame() {
    let (yaws, end) = yaws(forward(10).turn(9000, 0));
    assert!(yaws[..10].iter().all(|yaw| *yaw == 0));
    assert!(yaws[10..].iter().all(|yaw| *yaw == 9000));
    assert_eq!(end, 9000);

    // So there has to be one left, which may be one that a zone reserves.
    let sim = sim();
    let state = alone(0).encode();
    let check = |plan: Plan| sim.validate_plan(&state, 0, &plan.encode());
    let zone = [0.0, 0.9, -5.0];
    assert_eq!(check(forward(TICKS - 1).turn(9000, 0)), Ok(()));
    assert_eq!(check(forward(12).turn(9000, 0).watch(zone, 4.0)), Ok(()));
    let full = forward(TICKS).turn(9000, 0);
    assert_eq!(check(full.clone()), Err(SimError::PlanTooLong));
    assert_eq!(
        sim.resolve(&state, &full.encode()).map(drop),
        Err(SimError::PlanTooLong)
    );
    // Before the last timed frame it is fine.
    let earlier = forward(TICKS - 1).turn(9000, 0).hold(FORWARD, 1);
    assert_eq!(check(earlier), Ok(()));
}

#[test]
fn whoever_walks_or_jumps_turns_no_faster_than_before() {
    let sim = sim();
    let check = |banked, frame| {
        let plan = idle().hold(frame, 1).encode();
        sim.validate_plan(&alone(banked).encode(), 0, &plan)
    };
    for moving in [FORWARD, BACK, JUMP] {
        let with = |yaw_delta| Frame {
            yaw_delta,
            ..moving
        };
        assert_eq!(check(0, with(TURN_CAP)), Ok(()));
        assert_eq!(check(0, with(TURN_CAP + 1)), Err(SimError::PlanTurnRate));
        assert_eq!(check(1, with(BURST_TURN_CAP)), Ok(()));
        assert_eq!(
            check(1, with(BURST_TURN_CAP + 1)),
            Err(SimError::PlanTurnRate)
        );
    }
}

#[test]
fn in_the_air_a_tick_turns_by_the_cap_at_most() {
    // Off the ground from the second tick on, and for more than 30.
    let half = Frame {
        yaw_delta: TURN_CAP / 2,
        ..FORWARD
    };
    let plan = idle()
        .turn(2000, 0)
        .hold(JUMP, 1)
        .turn(9000, 0)
        .hold(IDLE, 1)
        .turn(-9000, 0)
        .turn(9000, 0)
        .turn(100, 0)
        .hold(IDLE, 1)
        // Together with the turn of the frame that walks.
        .turn(TURN_CAP - 100, 0)
        .hold(half, 1)
        .turn(3000, 4000)
        .hold(IDLE, 1);
    let sim = sim();
    let (_, ticks) = play(&sim, &alone(0), std::slice::from_ref(&plan));
    let views: Vec<_> = ticks[..5]
        .iter()
        .map(|tick| (tick.players[0].yaw, tick.players[0].pitch))
        .collect();
    // The last is 5000 long and keeps its direction.
    let expected = [
        (2000, 0),
        (2600, 0),
        (2700, 0),
        (3300, 0),
        (3300 + 360, 480),
    ];
    assert_eq!(views, expected);
    assert!(ticks[..5].iter().all(|tick| !tick.players[0].grounded));
    // The ghost does the same.
    let preview = sim.preview(&alone(0).encode(), 0, &plan.encode()).unwrap();
    assert_eq!(decode_trace(&preview.trace), ticks[..5]);
}

#[test]
fn turns_neither_spend_banked_time_nor_keep_a_tick_from_being_banked() {
    let plan = idle()
        .turn(9000, 0)
        .hold(IDLE, 10)
        .turn(-9000, 0)
        .hold(FORWARD, 10)
        .turn(9000, 0);
    let (end, ticks) = play(&sim(), &alone(5), std::slice::from_ref(&plan));
    assert_eq!(end.players[0].banked, 50);
    let burst: Vec<_> = (0..TICKS)
        .filter(|tick| ticks[*tick].players[0].burst)
        .collect();
    assert_eq!(burst, [10, 11, 12, 13, 14]);
}

#[test]
fn a_preview_shows_a_turn_at_the_end_in_its_state_only() {
    let sim = sim();
    let state = alone(3).encode();
    let preview = |plan: Plan| {
        let preview = sim.preview(&state, 0, &plan.encode()).unwrap();
        let end = State::decode(&preview.state).unwrap().players[0];
        (decode_trace(&preview.trace), end)
    };
    let (ticks, end) = preview(forward(2));
    let (same_ticks, turned) = preview(forward(2).turn(9000, 100));
    assert_eq!(ticks, same_ticks);
    assert_eq!(ticks.len(), 2);
    let expected = Player {
        yaw: 9000,
        pitch: 100,
        ..end
    };
    assert_eq!(turned, expected);

    let (ticks, end) = preview(idle().turn(9000, 0));
    assert_eq!((ticks, end.yaw, end.banked), (vec![], 9000, 3));
    assert!(!turn(1, 0).is_timed());
}
