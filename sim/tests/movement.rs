//! Movement expectations on `arena01` with the fixture constants: 60 ticks per
//! slice, 7 m/s, so 7 m per slice.

mod common;

use common::{
    BACK, FORWARD, IDLE, JUMP, Plan, RIGHT, TICKS, TURN_CAP, encode_plans, forward, idle, run, sim,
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

/// How far resting feet may be from the surface they stand on. The controller
/// nudges a character 1e-4 off whatever it touches, so y alternates between 0
/// and 1e-4 instead of being constant.
const RESTING: f32 = 1e-3;

#[test]
fn idle_player_stays_put() {
    // Spawns 0 and 4 stand on the floor at y = 0 and on the deck at y = 3.
    for (spawn, pos) in [(0, [-16.0, 0.0, 16.0]), (4, [-8.0, 3.0, -16.0])] {
        for point in run(spawn, &[idle(), idle(), idle(), idle()]).trace {
            assert_eq!([point.pos[0], point.pos[2]], [pos[0], pos[2]]);
            assert_near(point.pos[1], pos[1], RESTING);
            assert!(point.grounded);
        }
    }
}

#[test]
fn feet_return_to_the_floor_after_moving() {
    let back = || idle().hold(BACK, 60);
    let ramp_up_and_down = [
        forward(60),
        forward(60),
        forward(60),
        back(),
        back(),
        back(),
        idle(),
    ];
    for (spawn, slices) in [
        (0, &[idle().hold(JUMP, 1), idle()][..]),
        // Over the step.
        (7, &[forward(60), idle()]),
        (2, &ramp_up_and_down),
    ] {
        let run = run(spawn, slices);
        assert!(run.max_y() > 0.2, "spawn {spawn} never left the floor");
        for point in &run.trace[run.trace.len() - TICKS..] {
            assert_near(point.pos[1], 0.0, RESTING);
            assert!(point.grounded);
        }
    }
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
    let end = run(0, &[idle().turn(9000, 0).hold(FORWARD, 45)]).end;
    assert_eq!(end.yaw, 9000);
    assert!(end.pos[0] < -17.0, "x = {}", end.pos[0]);
    assert_near(end.pos[2], 16.0, 0.05);
}

#[test]
fn jump_rises_and_lands() {
    // Apex: sum of (6 - k / 3) / 60 for k in 1..=18 = 0.85, from feet at 0.
    let run = run(0, &[idle().hold(JUMP, 1)]);
    assert_near(run.max_y(), 0.85, 0.005);
    assert!(!run.trace[0].grounded);
    assert!(run.trace[45].grounded);
    assert_near(run.end.pos[1], 0.0, RESTING);
}

#[test]
fn walls_stop_the_player() {
    // The wall face is at x = -20 and the player's radius is 0.4, made up of a
    // 0.38 capsule and the 0.02 skin: -20 + 0.38 + 0.02 = -19.6.
    let x = run(0, &[idle().turn(9000, 0).hold(FORWARD, 45)]).end.pos[0];
    assert_near(x, -19.6, 0.005);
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
    assert_near(end.pos[0], -19.6, 0.005);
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
    // The crate's face is at z = 7.5, one player radius from the stop: 7.9.
    let walked = run(7, &[forward(60), forward(60)]).end.pos[2];
    assert_near(walked, 7.9, 0.005);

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
        assert_near(point.pos[1], 3.0, RESTING);
    }
    // The underside is at 2.5 and the player is 1.8 tall, so the feet stop at
    // 2.5 - 1.8 = 0.7, short of the 0.85 apex.
    let max_y = run(6, &[idle().hold(JUMP, 1)]).max_y();
    assert_near(max_y, 0.7, 0.005);
}

#[test]
fn pitch_clamps_and_yaw_wraps() {
    let look_up = Frame {
        pitch_delta: TURN_CAP,
        ..FORWARD
    };
    assert_eq!(run(0, &[idle().hold(look_up, 20)]).end.pitch, 8900);
    let turn_right = Frame {
        yaw_delta: -TURN_CAP,
        ..FORWARD
    };
    assert_eq!(run(0, &[idle().hold(turn_right, 1)]).end.yaw, 35400);
}

#[test]
fn resolving_is_repeatable_and_counts_slices() {
    let sim = sim();
    let state = sim.initial_state(2, 0).unwrap();
    let plans = encode_plans(&[idle().turn(9000, 0).hold(FORWARD, 45), idle().hold(JUMP, 1)]);
    let first = sim.resolve(&state, &plans).unwrap();
    assert_eq!(first, sim.resolve(&state, &plans).unwrap());
    assert_eq!(State::decode(&first.state).unwrap().slice_index, 1);
    let second = sim.resolve(&first.state, &plans).unwrap();
    assert_eq!(State::decode(&second.state).unwrap().slice_index, 2);
}

#[test]
fn bad_input_is_rejected() {
    let sim = sim();
    let state = sim.initial_state(2, 0).unwrap();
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
