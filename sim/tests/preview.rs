//! Previewing one player's plan against resolving the whole slice.

mod common;

use common::{
    FORWARD, IDLE, JUMP, Plan, TICKS, TURN_CAP, encode_plans, forward, idle, scenarios, sim,
};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::{HEADER_LEN, PLAYER_LEN, State};

/// Adds the idle frames that resolving plays after a short plan.
fn pad(plan: &Plan) -> Plan {
    plan.clone().hold(IDLE, TICKS - plan.0.len())
}

#[test]
fn preview_equals_resolve_for_a_lone_player() {
    let sim = sim();
    for scenario in scenarios() {
        let mut state = sim.initial_state(scenario.slices[0].len() as u32).unwrap();
        for plans in &scenario.slices {
            let start = State::decode(&state).unwrap();
            for (player, plan) in start.players.iter().zip(plans) {
                let alone = State {
                    slice_index: start.slice_index,
                    players: vec![*player],
                }
                .encode();
                let resolved = sim.resolve(&alone, &plan.encode()).unwrap();
                let preview = sim.preview(&alone, 0, &pad(plan).encode()).unwrap();
                assert_eq!(preview.state[..HEADER_LEN], alone[..HEADER_LEN]);
                assert_eq!(preview.state[HEADER_LEN..], resolved.state[HEADER_LEN..]);
                assert_eq!(preview.trace, resolved.trace, "{}", scenario.name);
            }
            state = sim.resolve(&state, &encode_plans(plans)).unwrap().state;
        }
    }
}

#[test]
fn only_the_previewed_player_changes() {
    let sim = sim();
    let state = sim.initial_state(3).unwrap();
    let plan = forward(10);
    let moved = sim.preview(&state, 1, &plan.encode()).unwrap().state;

    let player = HEADER_LEN + PLAYER_LEN..HEADER_LEN + 2 * PLAYER_LEN;
    assert_ne!(moved[player.clone()], state[player.clone()]);
    // Everything before the player includes the slice index.
    assert_eq!(moved[..player.start], state[..player.start]);
    assert_eq!(moved[player.end..], state[player.end..]);
}

#[test]
fn chained_previews_may_exceed_a_slice() {
    let sim = sim();
    let start = sim.initial_state(1).unwrap();
    let plan = forward(TICKS).encode();
    let (mut previewed, mut resolved) = (start.clone(), start);
    for _ in 0..3 {
        previewed = sim.preview(&previewed, 0, &plan).unwrap().state;
        resolved = sim.resolve(&resolved, &plan).unwrap().state;
    }
    assert_eq!(previewed[HEADER_LEN..], resolved[HEADER_LEN..]);
    assert_eq!(State::decode(&previewed).unwrap().slice_index, 0);
}

#[test]
fn a_plan_without_frames_changes_nothing() {
    let sim = sim();
    let state = sim.initial_state(2).unwrap();
    // Mid-jump, where an extra tick would show.
    let jump = idle().hold(JUMP, 1).hold(FORWARD, 5).encode();
    let state = sim.preview(&state, 1, &jump).unwrap().state;

    let preview = sim.preview(&state, 1, &idle().encode()).unwrap();
    assert_eq!(preview.state, state);
    assert_eq!(preview.trace, [1, 0, 0]);
}

#[test]
fn bad_input_is_rejected() {
    let sim = sim();
    let state = sim.initial_state(2).unwrap();
    let valid = forward(2).encode();
    for player in [2, u32::MAX] {
        assert_eq!(
            sim.preview(&state, player, &valid),
            Err(SimError::BadPlayerIndex)
        );
    }
    assert_eq!(sim.preview(&state[1..], 0, &valid), Err(SimError::BadState));

    let ending_in = |frame| forward(1).hold(frame, 1).encode();
    let mut bad_flags = valid.clone();
    bad_flags[4] = 2;
    let bad_move = ending_in(Frame { forward: 2, ..IDLE });
    let fast_turn = ending_in(Frame {
        yaw_delta: TURN_CAP + 1,
        ..IDLE
    });
    for (plan, error) in [
        (valid[..valid.len() - 1].to_vec(), SimError::BadPlanEncoding),
        ([valid, vec![0]].concat(), SimError::BadPlanEncoding),
        (forward(TICKS + 1).encode(), SimError::PlanTooLong),
        (bad_move, SimError::PlanBadMove),
        (bad_flags, SimError::PlanBadFlags),
        (fast_turn, SimError::PlanTurnRate),
    ] {
        assert_eq!(sim.preview(&state, 0, &plan), Err(error));
    }
}
