//! Properties of slice resolution over random plans.

mod common;

use common::{Plan, TICKS, TURN_CAP, decode_trace, encode_plans, sim};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::State;
use proptest::collection::vec;
use proptest::prelude::*;

/// A frame whose view delta is within the cap on both axes at once.
fn valid_frame() -> impl Strategy<Value = Frame> {
    // 424^2 * 2 <= 600^2
    (
        -1i8..=1,
        -1i8..=1,
        prop::bool::weighted(0.2),
        -424i16..=424,
        -424i16..=424,
    )
        .prop_map(|(forward, strafe, jump, yaw_delta, pitch_delta)| Frame {
            forward,
            strafe,
            jump,
            yaw_delta,
            pitch_delta,
        })
}

/// Holds each input for a while, so that players travel far enough to meet the
/// level instead of jittering around their spawn.
fn valid_plan() -> impl Strategy<Value = Plan> {
    let turning = (valid_frame(), 1usize..=10);
    let straight = (valid_frame(), 1usize..=40).prop_map(|(frame, ticks)| {
        let frame = Frame {
            yaw_delta: 0,
            ..frame
        };
        (frame, ticks)
    });
    vec(prop_oneof![turning, straight], 0..6).prop_map(|segments| {
        let mut plan = segments
            .into_iter()
            .fold(Plan::default(), |plan, (frame, ticks)| {
                plan.hold(frame, ticks)
            });
        plan.0.truncate(TICKS);
        plan
    })
}

/// Per slice, one plan per player.
fn valid_match() -> impl Strategy<Value = Vec<Vec<Plan>>> {
    (1usize..=6, 1usize..=4)
        .prop_flat_map(|(players, slices)| vec(vec(valid_plan(), players), slices))
}

fn frame_over_the_turn_cap() -> impl Strategy<Value = Frame> {
    (valid_frame(), any::<i16>(), any::<i16>())
        .prop_map(|(frame, yaw_delta, pitch_delta)| Frame {
            yaw_delta,
            pitch_delta,
            ..frame
        })
        .prop_filter("within the turn cap", |frame| {
            let square = |value: i16| i64::from(value) * i64::from(value);
            square(frame.yaw_delta) + square(frame.pitch_delta) > square(TURN_CAP)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn players_stay_in_the_arena_and_do_not_affect_each_other(slices in valid_match()) {
        let sim = sim();
        let mut state = sim.initial_state(slices[0].len() as u32).unwrap();
        for plans in &slices {
            let before = State::decode(&state).unwrap();
            state = sim.resolve(&state, &encode_plans(plans)).unwrap().state;
            let after = State::decode(&state).unwrap();

            for (index, plan) in plans.iter().enumerate() {
                let player = after.players[index];
                let [x, y, z] = player.pos;
                prop_assert!(player.pos.iter().all(|value| value.is_finite()));
                prop_assert!(x.abs() <= 20.0 && z.abs() <= 20.0, "{:?}", player.pos);
                prop_assert!((-0.1..=8.0).contains(&y), "{:?}", player.pos);

                let alone = State {
                    slice_index: before.slice_index,
                    players: vec![before.players[index]],
                };
                let resolved = sim.resolve(&alone.encode(), &plan.encode()).unwrap();
                let alone = State::decode(&resolved.state).unwrap();
                prop_assert_eq!(alone.players[0], player);
            }
        }
    }

    #[test]
    fn chained_previews_equal_one_preview_of_both_plans(
        before in valid_plan(),
        plan in valid_plan(),
        split in any::<prop::sample::Index>(),
    ) {
        let sim = sim();
        let start = sim.initial_state(1).unwrap();
        let start = sim.preview(&start, 0, &before.encode()).unwrap().state;
        let whole = sim.preview(&start, 0, &plan.encode()).unwrap();

        let (first, second) = plan.0.split_at(split.index(plan.0.len() + 1));
        let first = sim.preview(&start, 0, &Plan(first.to_vec()).encode()).unwrap();
        let second = sim
            .preview(&first.state, 0, &Plan(second.to_vec()).encode())
            .unwrap();
        prop_assert_eq!(second.state, whole.state);
        let mut points = decode_trace(&first.trace);
        points.extend(decode_trace(&second.trace));
        prop_assert_eq!(points, decode_trace(&whole.trace));
    }

    #[test]
    fn turning_faster_than_the_cap_is_rejected(
        plan in valid_plan(),
        frame in frame_over_the_turn_cap(),
        position in any::<prop::sample::Index>(),
    ) {
        let sim = sim();
        let mut plan = plan;
        plan.0.truncate(TICKS - 1);
        plan.0.insert(position.index(plan.0.len() + 1), frame);
        let plan = plan.encode();
        prop_assert_eq!(sim.validate_plan(&plan), Err(SimError::PlanTurnRate));
        let state = sim.initial_state(1).unwrap();
        prop_assert_eq!(sim.resolve(&state, &plan), Err(SimError::PlanTurnRate));
    }
}
