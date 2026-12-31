//! Properties of slice resolution over random plans.

mod common;

use common::{
    Plan, TICKS, TURN_CAP, Tick, decode_trace, distance, encode_plans, match_of, player,
    separation, sim,
};
use fps_sim::SimError;
use fps_sim::plan::{Frame, Zone};
use fps_sim::state::{Player, State};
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
            throw: false,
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

/// A plan that at any time places a zone in the middle of the arena and then does nothing
/// else, or now and then drops the one that is up.
fn valid_plan_with_zone() -> impl Strategy<Value = Plan> {
    let anchor = (-5f32..5.0, 0f32..2.0, -9f32..3.0);
    let zone = (anchor, 0.5f32..=4.0).prop_map(|((x, y, z), radius)| Zone {
        anchor: [x, y, z],
        radius,
    });
    let zone = prop::option::weighted(0.8, zone);
    (valid_plan(), 0..TICKS as u16, zone).prop_map(|(mut plan, tick, zone)| {
        if zone.is_some() {
            plan.frames.truncate(tick.into());
        }
        plan.event = Some((tick, zone));
        plan
    })
}

/// Such a plan that throws a grenade at any time before the zone.
fn valid_plan_with_throw() -> impl Strategy<Value = Plan> {
    let position = any::<prop::sample::Index>();
    (valid_plan_with_zone(), position).prop_map(|(mut plan, position)| {
        if !plan.frames.is_empty() {
            let index = position.index(plan.frames.len());
            plan.frames[index].throw = true;
        }
        plan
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
        let plan = prop_oneof![
            4 => valid_plan_with_zone(),
            2 => valid_plan_with_throw(),
            1 => valid_plan(),
        ];
        let slices = vec(vec(plan, players), slices);
        (any::<u64>(), vec(place, players), slices).prop_map(|(seed, places, slices)| Brawl {
            seed,
            places,
            slices,
        })
    })
}

/// Up to six players in a space of 4 x 4 m, some of them in the air, with a plan
/// each. Some overlap from the start.
fn valid_crowd() -> impl Strategy<Value = Vec<(Player, Plan)>> {
    let height = prop_oneof![Just(0f32), 0f32..4.0];
    let place = (-2f32..2.0, height, -8f32..-4.0);
    let member =
        (place, 0i32..36000, -6f32..6.0, valid_plan()).prop_map(|((x, y, z), yaw, vel_y, plan)| {
            let grounded = y == 0.0;
            let member = Player {
                grounded,
                vel_y: if grounded { 0.0 } else { vel_y },
                ..player([x, y, z], yaw)
            };
            (member, plan)
        });
    vec(member, 2..=6)
}

/// Farther apart than this, centre to centre, two players cannot influence each
/// other's next tick.
const FAR: f32 = 4.5;

/// The ticks before the player at `index` first comes near anyone, given where
/// everyone started.
fn ticks_alone(start: &State, ticks: &[Tick], index: usize) -> usize {
    let near = |positions: Vec<[f32; 3]>| {
        let own = positions[index];
        let mut others = positions.iter().enumerate();
        others.any(|(other, pos)| other != index && distance(own, *pos) < FAR)
    };
    if near(start.players.iter().map(|player| player.pos).collect()) {
        return 0;
    }
    ticks
        .iter()
        .position(|tick| near(tick.players.iter().map(|player| player.pos).collect()))
        .unwrap_or(ticks.len())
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
    fn players_stay_in_the_arena_and_do_not_affect_each_other_from_afar(slices in valid_match()) {
        let sim = sim();
        let mut state = sim.initial_state(slices[0].len() as u32, 0).unwrap();
        for plans in &slices {
            let before = State::decode(&state).unwrap();
            let resolved = sim.resolve(&state, &encode_plans(plans)).unwrap();
            state = resolved.state;
            let after = State::decode(&state).unwrap();
            let ticks = decode_trace(&resolved.trace);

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
                let alone = decode_trace(&resolved.trace);
                for tick in 0..ticks_alone(&before, &ticks, index) {
                    prop_assert_eq!(alone[tick].players[0], ticks[tick].players[index]);
                }
            }
        }
    }

    #[test]
    fn blocking_does_not_depend_on_the_order_of_the_players(
        (crowd, shuffled) in valid_crowd().prop_flat_map(|crowd| {
            let order: Vec<_> = (0..crowd.len()).collect();
            (Just(crowd), Just(order).prop_shuffle())
        }),
    ) {
        let sim = sim();
        let play = |crowd: &[(Player, Plan)]| {
            let (players, plans): (Vec<_>, Vec<_>) = crowd.iter().cloned().unzip();
            let resolved = sim.resolve(&match_of(&players).encode(), &encode_plans(&plans)).unwrap();
            (State::decode(&resolved.state).unwrap().players, decode_trace(&resolved.trace))
        };
        let (end, ticks) = play(&crowd);
        let reordered: Vec<_> = shuffled.iter().map(|index| crowd[*index].clone()).collect();
        let (reordered_end, reordered_ticks) = play(&reordered);
        for (new, old) in shuffled.into_iter().enumerate() {
            prop_assert_eq!(reordered_end[new], end[old]);
            for (reordered, tick) in reordered_ticks.iter().zip(&ticks) {
                prop_assert_eq!(reordered.players[new], tick.players[old]);
            }
        }
    }

    #[test]
    fn players_never_move_into_each_other(crowd in valid_crowd()) {
        let (players, plans): (Vec<_>, Vec<_>) = crowd.into_iter().unzip();
        let state = match_of(&players);
        let resolved = sim().resolve(&state.encode(), &encode_plans(&plans)).unwrap();
        let mut before: Vec<_> = players.iter().map(|player| player.pos).collect();
        for tick in decode_trace(&resolved.trace) {
            let after: Vec<_> = tick.players.iter().map(|player| player.pos).collect();
            for a in 0..after.len() {
                for b in 0..a {
                    let (old, new) = (separation(before[a], before[b]), separation(after[a], after[b]));
                    // Touching is within 1 mm, and who overlaps comes no closer.
                    prop_assert!(new >= old.min(-1e-3) - 1e-5, "{} to {}", old, new);
                }
            }
            before = after;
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
                let alive = |health: &[u32]| health.iter().filter(|health| **health > 0).count();
                let alive_before = alive(&health);
                let mut kills = 0;
                for event in &tick.events {
                    match event.kind {
                        EventKind::Shot { bullet, .. } => in_flight.push(bullet),
                        EventKind::Hit { bullet, victim, killed } => {
                            in_flight.retain(|id| *id != bullet);
                            let health = &mut health[usize::from(victim)];
                            prop_assert_eq!(killed, (1..=25).contains(health));
                            *health = health.saturating_sub(25);
                            frags[usize::from(event.owner)] += i32::from(killed);
                            kills += usize::from(killed);
                            prop_assert_ne!(event.owner, victim);
                        }
                        EventKind::Impact { bullet } => in_flight.retain(|id| *id != bullet),
                        EventKind::Blast => {}
                        EventKind::BlastHit { victim, damage, killed } => {
                            prop_assert!((1..=100).contains(&damage));
                            let health = &mut health[usize::from(victim)];
                            *health = health.saturating_sub(damage);
                            let suicide = event.owner == victim;
                            let frag = if suicide { -1 } else { 1 };
                            frags[usize::from(event.owner)] += if killed { frag } else { 0 };
                            kills += usize::from(killed);
                        }
                    }
                }
                // Every death counts once.
                prop_assert_eq!(alive_before - alive(&health), kills);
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

            // Until its death, a player walks and sees as if it were alone, if
            // nobody comes near.
            for (index, plan) in plans.iter().enumerate() {
                let alone = State { players: vec![state.players[index]], ..state.clone() };
                let alone = State { bullets: vec![], grenades: vec![], ..alone };
                let preview = sim.preview(&alone.encode(), 0, &plan.encode()).unwrap();
                let undisturbed = ticks_alone(&state, &ticks, index);
                for (alone, tick) in decode_trace(&preview.trace).iter().zip(&ticks[..undisturbed]) {
                    let (alone, together) = (alone.players[0], tick.players[index]);
                    if !together.alive {
                        break;
                    }
                    prop_assert_eq!(alone.pos, together.pos);
                    prop_assert_eq!(alone.zone_live, together.zone_live);
                    prop_assert_eq!(alone.zone_up, together.zone_up);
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
        banked in 0u16..=60,
    ) {
        let sim = sim();
        // With someone in the way right in front of the spawn.
        let mut start = State::decode(&sim.initial_state(2, 0).unwrap()).unwrap();
        start.players[1].pos = [-16.0, 0.0, 14.0];
        start.players[0].banked = banked;
        let start = sim.preview(&start.encode(), 0, &before.encode()).unwrap().state;
        let whole = sim.preview(&start, 0, &plan.encode()).unwrap();

        // What happens to the zone is in the first part, and in the state from then on.
        let part =
            |frames: &[Frame], event| Plan { frames: frames.to_vec(), event }.encode();
        let count = plan.frames.len();
        let tick = plan.event.map_or(0, |(tick, _)| usize::from(tick)).min(count);
        let (first, second) = plan.frames.split_at(tick + split.index(count - tick + 1));
        let first = sim.preview(&start, 0, &part(first, plan.event)).unwrap();
        let second = sim.preview(&first.state, 0, &part(second, None)).unwrap();
        prop_assert_eq!(second.state, whole.state);
        prop_assert_eq!(second.zone_live, whole.zone_live);
        let mut points = decode_trace(&first.trace);
        points.extend(decode_trace(&second.trace));
        prop_assert_eq!(points, decode_trace(&whole.trace));
    }

    #[test]
    fn whoever_acts_after_placing_a_zone_is_rejected(
        plan in valid_plan(),
        tick in 0..TICKS as u16,
    ) {
        let sim = sim();
        let state = sim.initial_state(1, 0).unwrap();
        let acts = plan.frames.iter().skip(tick.into()).any(|frame| !frame.is_idle());
        let zone = Zone { anchor: [0.0; 3], radius: 1.0 };
        let plan = Plan { event: Some((tick, Some(zone))), ..plan }.encode();
        let expected = if acts { Err(SimError::PlanActsAfterZone) } else { Ok(()) };
        prop_assert_eq!(sim.validate_plan(&state, 0, &plan), expected);
        prop_assert_eq!(sim.resolve(&state, &plan).map(drop), expected);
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
        let state = sim.initial_state(1, 0).unwrap();
        prop_assert_eq!(sim.validate_plan(&state, 0, &plan), Err(SimError::PlanTurnRate));
        prop_assert_eq!(sim.resolve(&state, &plan), Err(SimError::PlanTurnRate));
    }
}
