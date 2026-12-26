//! Properties of slice resolution over random plans.

mod common;

use common::{Plan, TICKS, TURN_CAP, decode_trace, encode_plans, sim};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::State;
use fps_sim::trace::EventKind;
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
        plan.frames.truncate(TICKS);
        plan
    })
}

/// A plan that also watches a place in the middle of the arena, cut down to what the zone
/// leaves of the budget.
fn valid_plan_with_zone() -> impl Strategy<Value = Plan> {
    let anchor = (-5f32..5.0, 0f32..2.0, -9f32..3.0);
    (valid_plan(), anchor, 0.5f32..=4.0).prop_map(|(mut plan, (x, y, z), radius)| {
        let reserved = sim().zone_reserved_ticks(radius).unwrap();
        plan.frames.truncate(TICKS - reserved as usize);
        plan.watch([x, y, z], radius)
    })
}

/// Players in the middle of the arena, by x, z and yaw. From their spawns,
/// random zones would hardly see anyone.
#[derive(Clone, Debug)]
struct Brawl {
    seed: u64,
    places: Vec<(f32, f32, i32)>,
    slices: Vec<Vec<Plan>>,
}

fn valid_brawl() -> impl Strategy<Value = Brawl> {
    (2usize..=6, 1usize..=4).prop_flat_map(|(players, slices)| {
        let place = (-5f32..5.0, -9f32..3.0, 0i32..36000);
        let plan = prop_oneof![4 => valid_plan_with_zone(), 1 => valid_plan()];
        let slices = vec(vec(plan, players), slices);
        (any::<u64>(), vec(place, players), slices).prop_map(|(seed, places, slices)| Brawl {
            seed,
            places,
            slices,
        })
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
        let mut state = sim.initial_state(slices[0].len() as u32, 0).unwrap();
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
                    players: vec![before.players[index]],
                    ..before.clone()
                };
                let resolved = sim.resolve(&alone.encode(), &plan.encode()).unwrap();
                let alone = State::decode(&resolved.state).unwrap();
                prop_assert_eq!(alone.players[0], player);
            }
        }
    }

    #[test]
    fn combat_keeps_the_state_valid_and_adds_up(brawl in valid_brawl()) {
        let sim = sim();
        let start = sim.initial_state(brawl.places.len() as u32, brawl.seed).unwrap();
        let mut state = State::decode(&start).unwrap();
        for (player, (x, z, yaw)) in state.players.iter_mut().zip(brawl.places) {
            player.pos = [x, 0.0, z];
            player.yaw = yaw;
        }
        for plans in &brawl.slices {
            let start = state.encode();
            let resolved = sim.resolve(&start, &encode_plans(plans)).unwrap();
            prop_assert_eq!(&resolved, &sim.resolve(&start, &encode_plans(plans)).unwrap());
            let after = State::decode(&resolved.state).unwrap();
            let ticks = decode_trace(&resolved.trace);

            let mut health: Vec<_> = state.players.iter().map(|player| player.health).collect();
            let mut frags: Vec<_> = state.players.iter().map(|player| player.frags).collect();
            let mut in_flight: Vec<_> = state.bullets.iter().map(|bullet| bullet.id).collect();
            for tick in &ticks {
                for event in &tick.events {
                    match event.kind {
                        EventKind::Shot { .. } => in_flight.push(event.bullet),
                        EventKind::Hit { victim, killed } => {
                            in_flight.retain(|id| *id != event.bullet);
                            let health = &mut health[usize::from(victim)];
                            prop_assert_eq!(killed, (1..=25).contains(health));
                            *health = health.saturating_sub(25);
                            frags[usize::from(event.owner)] += i32::from(killed);
                            prop_assert_ne!(event.owner, victim);
                        }
                        EventKind::Impact => in_flight.retain(|id| *id != event.bullet),
                    }
                }
                let shown: Vec<_> = tick.players.iter().map(|player| player.health).collect();
                prop_assert_eq!(&shown, &health);
                // Bullets that leave over the walls do so without an event.
                let listed: Vec<_> = tick.bullets.iter().map(|bullet| bullet.id).collect();
                in_flight.retain(|id| listed.contains(id));
                prop_assert_eq!(&listed, &in_flight);
            }

            for (index, player) in after.players.iter().enumerate() {
                let expected = if health[index] == 0 { 100 } else { health[index] };
                prop_assert_eq!(player.health, expected);
                prop_assert_eq!(player.frags, frags[index]);
            }

            // Until its death, a player walks and sees as if it were alone.
            for (index, plan) in plans.iter().enumerate() {
                let preview = sim.preview(&start, index as u32, &plan.encode()).unwrap();
                for (alone, tick) in decode_trace(&preview.trace).iter().zip(&ticks) {
                    let (alone, together) = (alone.players[0], tick.players[index]);
                    if !together.alive {
                        break;
                    }
                    prop_assert_eq!(alone.pos, together.pos);
                    prop_assert_eq!(alone.zone_live, together.zone_live);
                }
            }
            state = after;
        }
    }

    #[test]
    fn chained_previews_equal_one_preview_of_both_plans(
        before in valid_plan(),
        plan in valid_plan_with_zone(),
        split in any::<prop::sample::Index>(),
    ) {
        let sim = sim();
        let start = sim.initial_state(1, 0).unwrap();
        let start = sim.preview(&start, 0, &before.encode()).unwrap().state;
        let whole = sim.preview(&start, 0, &plan.encode()).unwrap();

        // Each part names the zone again.
        let part = |frames: &[Frame]| Plan { frames: frames.to_vec(), zone: plan.zone }.encode();
        let (first, second) = plan.frames.split_at(split.index(plan.frames.len() + 1));
        let first = sim.preview(&start, 0, &part(first)).unwrap();
        let second = sim.preview(&first.state, 0, &part(second)).unwrap();
        prop_assert_eq!(second.state, whole.state);
        prop_assert_eq!(second.zone_live, whole.zone_live);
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
        plan.frames.truncate(TICKS - 1);
        plan.frames.insert(position.index(plan.frames.len() + 1), frame);
        let plan = plan.encode();
        prop_assert_eq!(sim.validate_plan(&plan), Err(SimError::PlanTurnRate));
        let state = sim.initial_state(1, 0).unwrap();
        prop_assert_eq!(sim.resolve(&state, &plan), Err(SimError::PlanTurnRate));
    }
}
