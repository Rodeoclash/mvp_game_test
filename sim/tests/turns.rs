//! Every frame takes a tick, and no turn is faster than the cap, whatever else the
//! player does.

mod common;

use common::{
    BACK, BURST_TURN_CAP, FORWARD, IDLE, JUMP, NORTH, Plan, THROW, TICKS, TURN_CAP, decode_trace,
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
fn turning_leaves_less_time_to_walk() {
    // A quarter turn takes 15 ticks at 6 degrees each. Only 45 are left to walk.
    let quarter = idle().turn(9000, 0);
    assert_eq!(quarter.frames.len(), 15);
    let (end, _) = play(&sim(), &alone(0), &[quarter.clone().hold(FORWARD, 45)]);
    let expected = [-7.0 * 45.0 / 60.0, 0.0, 0.0];
    assert!(distance(end.players[0].pos, expected) < 0.05);
    let too_long = quarter.hold(FORWARD, 46).encode();
    assert_eq!(
        sim().validate_plan(&alone(0).encode(), 0, &too_long),
        Err(SimError::PlanTooLong)
    );
}

#[test]
fn a_frame_that_only_throws_takes_a_tick() {
    let sim = sim();
    let state = alone(0).encode();
    let check = |plan: Plan| sim.validate_plan(&state, 0, &plan.encode());
    let zone = [0.0, 0.9, -5.0];
    assert_eq!(check(forward(TICKS - 1).turn(9000, 0)), Ok(()));
    assert_eq!(check(forward(12).turn(9000, 0).watch(zone, 4.0)), Ok(()));
    let full = forward(TICKS).turn(9000, 0);
    assert_eq!(check(full.clone()), Err(SimError::PlanTooLong));
    assert_eq!(
        sim.validate_plan(&state.encode(), 0, &full),
        Err(SimError::PlanTooLong)
    );
}

#[test]
fn whatever_a_player_does_it_turns_no_faster_than_the_cap() {
    let sim = sim();
    let check = |banked, frame| {
        let plan = idle().hold(frame, 1).encode();
        sim.validate_plan(&alone(banked).encode(), 0, &plan)
    };
    for other in [IDLE, FORWARD, BACK, JUMP, THROW] {
        let with = |yaw_delta| Frame { yaw_delta, ..other };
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
fn a_player_turns_in_the_air_like_on_the_ground() {
    let sim = sim();
    let plan = idle().hold(JUMP, 1).hold(turn(TURN_CAP, 0), 10);
    let (_, ticks) = play(&sim, &alone(0), std::slice::from_ref(&plan));
    assert!(ticks[..11].iter().all(|tick| !tick.players[0].grounded));
    assert_eq!(ticks[10].players[0].yaw, 6000);
    // The ghost does the same.
    let preview = sim.preview(&alone(0).encode(), 0, &plan.encode()).unwrap();
    assert_eq!(decode_trace(&preview.trace), ticks[..11]);
}

#[test]
fn turning_and_throwing_on_the_spot_spend_banked_time() {
    let fast: Plan = idle()
        .hold(turn(BURST_TURN_CAP, 0), 3)
        .hold(IDLE, 10)
        .throw()
        .hold(turn(1, 0), 3);
    let (end, ticks) = play(&sim(), &alone(5), &[fast]);
    let burst: Vec<_> = (0..TICKS)
        .filter(|tick| ticks[*tick].players[0].burst)
        .collect();
    assert_eq!(burst, [0, 1, 2, 13, 14]);
    assert_eq!(end.players[0].banked, 60 - 7);
}
