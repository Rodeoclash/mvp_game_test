//! Movement expectations on `arena01` with the fixture constants: 60 ticks per
//! slice, 7 m/s, so 7 m per slice.

mod common;

use common::{
    FORWARD, IDLE, JUMP, Plan, RIGHT, TICKS, TURN_CAP, encode_plans, forward, idle, run, sim,
    turn_left,
};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::State;

#[track_caller]
fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}

#[test]
fn idle_player_stays_put() {
    let run = run(0, &[idle()]);
    let [x, y, z] = run.end.pos;
    assert_near(x, -16.0, 0.05);
    assert_near(y, 0.0, 0.05);
    assert_near(z, 16.0, 0.05);
    assert!(run.end.grounded);
}

#[test]
fn forward_at_yaw_zero_moves_towards_negative_z() {
    let [x, y, z] = run(0, &[forward(60)]).end.pos;
    assert_near(z, 16.0 - 7.0, 0.1);
    assert_near(x, -16.0, 0.01);
    assert_near(y, 0.0, 0.05);
}

#[test]
fn strafing_right_at_yaw_zero_moves_towards_positive_x() {
    let [x, _, z] = run(0, &[idle().hold(RIGHT, 60)]).end.pos;
    assert_near(x, -16.0 + 7.0, 0.1);
    assert_near(z, 16.0, 0.01);
}

#[test]
fn diagonal_movement_is_not_faster() {
    let diagonal = Frame {
        strafe: 1,
        ..FORWARD
    };
    let [x, _, z] = run(0, &[idle().hold(diagonal, 60)]).end.pos;
    assert_near((x + 16.0).hypot(z - 16.0), 7.0, 0.1);
}

#[test]
fn positive_yaw_turns_left() {
    // 45 ticks would be 5.25 m, but the wall is 3.6 m away; only the direction
    // matters here.
    let end = run(0, &[turn_left(15).hold(FORWARD, 45)]).end;
    assert_eq!(end.yaw, 9000);
    assert!(end.pos[0] < -17.0, "x = {}", end.pos[0]);
    assert_near(end.pos[2], 16.0, 0.05);
}

#[test]
fn jump_rises_and_lands() {
    // Apex: sum of (6 - k / 3) / 60 for k in 1..=18 = 0.85.
    let run = run(0, &[idle().hold(JUMP, 1)]);
    assert_near(run.max_y(), 0.9, 0.1);
    assert!(!run.trace[0].grounded);
    assert!(run.trace[45].grounded);
    assert_near(run.end.pos[1], 0.0, 0.05);
}

#[test]
fn walls_stop_the_player() {
    // The wall face is at x = -20 and the player's radius is 0.4.
    let x = run(0, &[turn_left(15).hold(FORWARD, 45)]).end.pos[0];
    assert!(-19.7 < x && x < -19.5, "x = {x}");
}

#[test]
fn walls_are_slid_along() {
    // Only the 7 / sqrt(2) m per slice along the wall are left.
    let into_wall = Frame {
        strafe: -1,
        ..FORWARD
    };
    let plans = [idle().hold(into_wall, 60), idle().hold(into_wall, 60)];
    let end = run(0, &plans).end;
    assert_near(end.pos[0], -19.6, 0.05);
    assert_near(end.pos[2], 16.0 - 2.0 * 7.0 / 2f32.sqrt(), 0.1);
}

#[test]
fn ramp_leads_onto_the_deck() {
    let end = run(2, &[forward(60), forward(60), forward(60)]).end;
    assert_near(end.pos[1], 3.0, 0.1);
    assert!(end.pos[2] < -12.0, "z = {}", end.pos[2]);
    assert!(end.grounded);
}

#[test]
fn low_step_is_climbed_and_descended() {
    let run = run(7, &[forward(60)]);
    let max_y = run.max_y();
    assert!(0.2 < max_y && max_y < 0.35, "max y = {max_y}");
    assert_near(run.end.pos[1], 0.0, 0.05);
    assert_near(run.end.pos[2], 11.0, 0.3);
}

#[test]
fn crate_blocks_walking_but_not_jumping() {
    let walked = run(7, &[forward(60), forward(60)]).end.pos[2];
    assert!(walked > 7.8, "z = {walked}");

    let jump = Frame {
        jump: true,
        ..FORWARD
    };
    let hop = forward(9).hold(jump, 1).hold(FORWARD, 50);
    let jumped = run(7, &[forward(60), hop]).end.pos[2];
    assert!(jumped < 7.0, "z = {jumped}");
}

#[test]
fn deck_holds_players_above_and_stops_jumps_below() {
    for point in run(4, &[idle()]).trace {
        assert_near(point.pos[1], 3.0, 0.05);
    }
    // The underside is at 2.5 and the player is 1.8 tall.
    let max_y = run(6, &[idle().hold(JUMP, 1)]).max_y();
    assert!(0.5 < max_y && max_y < 0.75, "max y = {max_y}");
}

#[test]
fn pitch_clamps_and_yaw_wraps() {
    let look_up = Frame {
        pitch_delta: TURN_CAP,
        ..IDLE
    };
    assert_eq!(run(0, &[idle().hold(look_up, 20)]).end.pitch, 8900);
    let turn_right = Frame {
        yaw_delta: -TURN_CAP,
        ..IDLE
    };
    assert_eq!(run(0, &[idle().hold(turn_right, 1)]).end.yaw, 35400);
}

#[test]
fn resolving_is_repeatable_and_counts_slices() {
    let sim = sim();
    let state = sim.initial_state(2).unwrap();
    let plans = encode_plans(&[turn_left(15).hold(FORWARD, 45), idle().hold(JUMP, 1)]);
    let first = sim.resolve(&state, &plans).unwrap();
    assert_eq!(first, sim.resolve(&state, &plans).unwrap());
    assert_eq!(State::decode(&first.state).unwrap().slice_index, 1);
    let second = sim.resolve(&first.state, &plans).unwrap();
    assert_eq!(State::decode(&second.state).unwrap().slice_index, 2);
}

#[test]
fn bad_input_is_rejected() {
    let sim = sim();
    let state = sim.initial_state(2).unwrap();
    let resolve = |plans: &[Plan]| sim.resolve(&state, &encode_plans(plans)).map(drop);

    let bad_move = idle().hold(Frame { forward: 2, ..IDLE }, 1);
    assert_eq!(resolve(&[idle(), bad_move]), Err(SimError::PlanBadMove));
    assert_eq!(
        resolve(&[forward(TICKS + 1), idle()]),
        Err(SimError::PlanTooLong)
    );
    for count in [0, 1, 3] {
        assert_eq!(
            resolve(&vec![forward(3); count]),
            Err(SimError::BadPlanEncoding)
        );
    }
    assert_eq!(
        sim.resolve(&state[1..], &encode_plans(&[idle(), idle()])),
        Err(SimError::BadState)
    );
}
