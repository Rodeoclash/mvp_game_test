//! Grenades with the fixture constants: thrown from the eye, 1.6 m above the feet, at
//! up to 18 m/s, under a gravity of 20 m/s². They are balls of 5 cm in radius. They go off after 90 ticks, 1.5 s,
//! reach 6 m, and are back 240 ticks later.

mod common;

use common::{
    ARENA, EAST, FORWARD, NORTH, OFFICE, Plan, TICKS, Tick, bullet, distance, forward, idle,
    length, map, match_of, play, player, sim, sim_on, sim_on_with, sim_with,
};
use fps_sim::state::{Grenade, Player, State};
use fps_sim::trace::EventKind;
use fps_sim::{Sim, SimError};
use proptest::prelude::*;
use serde_json::Value;

const RADIUS: f32 = 0.05;
/// How far Rapier lets the ball sink into a surface.
const SINKING: f32 = 0.01;
/// What the numbers in the tests about contacts are worked out for.
const MATERIAL: [(&str, f64); 2] = [("grenade_restitution", 0.4), ("grenade_friction", 0.6)];
/// Of a slice that is one tick long, so that everything goes through the encoded
/// state after every tick.
const ONE_TICK: (&str, f64) = ("action_seconds", 1.0 / 60.0);

/// A grenade that lies still.
fn lying(owner: u8, pos: [f32; 3], fuse: i32) -> Grenade {
    Grenade {
        owner,
        pos,
        vel: [0.0; 3],
        angvel: [0.0; 3],
        fuse,
        at_rest: true,
    }
}

/// A grenade that moves, with a second to go.
fn moving(pos: [f32; 3], vel: [f32; 3]) -> Grenade {
    Grenade {
        vel,
        at_rest: false,
        ..lying(0, pos, 60)
    }
}

/// The grenade before and after each of `ticks` ticks, everyone far away.
fn follow(map: &str, constants: &[(&str, f64)], grenade: Grenade, ticks: usize) -> Vec<Grenade> {
    let sim = sim_on_with(map, &[&MATERIAL, constants, &[ONE_TICK]].concat());
    let mut state = match_of(&[player([19.0, 0.0, 19.0], NORTH)]);
    state.grenades = vec![Grenade {
        fuse: 1000,
        ..grenade
    }];
    let mut states = vec![state.grenades[0]];
    for _ in 0..ticks {
        state = play(&sim, &state, &[idle()]).0;
        states.push(state.grenades[0]);
    }
    states
}

fn path(sim: &Sim, thrower: Player, target: [f32; 3]) -> Vec<[f32; 3]> {
    let state = match_of(&[thrower]).encode();
    sim.grenade_path(&state, 0, target).unwrap()
}

/// Tick, owner, victim, damage and whether it killed, of everyone hurt by a
/// blast.
fn blast_hits(ticks: &[Tick]) -> Vec<(usize, u8, u8, u32, bool)> {
    let events = ticks.iter().enumerate();
    events
        .flat_map(|(tick, record)| record.events.iter().map(move |event| (tick, event)))
        .filter_map(|(tick, event)| match event.kind {
            EventKind::BlastHit {
                victim,
                damage,
                killed,
            } => Some((tick, event.owner, victim, damage, killed)),
            _ => None,
        })
        .collect()
}

fn blasts(ticks: &[Tick]) -> Vec<(usize, u8, [f32; 3])> {
    let events = ticks.iter().enumerate();
    events
        .flat_map(|(tick, record)| record.events.iter().map(move |event| (tick, event)))
        .filter(|(_, event)| event.kind == EventKind::Blast)
        .map(|(tick, event)| (tick, event.owner, event.point))
        .collect()
}

/// What a grenade at `pos` that goes off at once takes from players who stand at
/// `feet`. They have the lower indices, the owner stands far away.
fn damage(pos: [f32; 3], feet: &[[f32; 3]]) -> Vec<u32> {
    let far = [18.0, 0.0, 18.0];
    let mut players: Vec<_> = feet.iter().map(|feet| player(*feet, NORTH)).collect();
    players.push(player(far, NORTH));
    let mut state = match_of(&players);
    state.grenades = vec![lying(feet.len() as u8, pos, 1)];
    let (_, ticks) = play(&sim(), &state, &vec![idle(); players.len()]);
    let mut damage = vec![0; feet.len()];
    for (tick, _, victim, taken, _) in blast_hits(&ticks) {
        assert_eq!(tick, 0);
        damage[usize::from(victim)] = taken;
    }
    damage
}

#[test]
fn the_arc_passes_through_a_target_within_reach() {
    let sim = sim();
    // Along the open west lane and across the middle, on the floor and above it.
    for (from, target) in [
        ([-16.0, 0.0, 16.0], [-16.0, 0.0, 6.0]),
        ([-16.0, 0.0, 16.0], [-16.0, 0.0, 2.0]),
        ([-4.0, 0.0, 0.0], [5.0, 0.0, -4.0]),
        ([-4.0, 0.0, 0.0], [3.0, 5.0, -4.0]),
    ] {
        let path = path(&sim, player(from, NORTH), target);
        let nearest = path
            .windows(2)
            .map(|pair| {
                // Of a point to the line between two positions.
                let along = [0, 1, 2].map(|axis| pair[1][axis] - pair[0][axis]);
                let to = [0, 1, 2].map(|axis| target[axis] - pair[0][axis]);
                let dot: f32 = (0..3).map(|axis| along[axis] * to[axis]).sum();
                let share = (dot / length(along).powi(2).max(1e-9)).clamp(0.0, 1.0);
                distance(
                    target,
                    [0, 1, 2].map(|axis| pair[0][axis] + along[axis] * share),
                )
            })
            .fold(f32::MAX, f32::min);
        // On the floor, the ball touches before its centre gets there.
        let allowed = if target[1] == 0.0 { 0.2 } else { 0.01 };
        assert!(nearest <= allowed, "{target:?} missed by {nearest}");
    }
}

#[test]
fn a_target_out_of_reach_gets_the_45_degree_throw() {
    let path = path(
        &sim(),
        player([-16.0, 0.0, 18.0], NORTH),
        [-16.0, 0.0, -60.0],
    );
    // 18 * sin(45 degrees) = 12.728 m/s each way, for a sixtieth of a second.
    let step = 12.728 / 60.0;
    let fall = 20.0 / 2.0 / 3600.0;
    assert!((path[0][2] - (18.0 - step)).abs() < 1e-3, "{:?}", path[0]);
    assert!((path[0][1] - (1.6 + step - fall)).abs() < 1e-3);
    // The parabola after half a second.
    assert!((path[29][1] - (1.6 + 12.728 / 2.0 - 2.5)).abs() < 1e-3);
}

#[test]
fn a_drop_rebounds_to_restitution_squared_of_its_height() {
    for restitution in [0.4, 0.8] {
        let constants = [("grenade_restitution", restitution)];
        let drop = moving([0.0, 2.05, 0.0], [0.0; 3]);
        let fall = follow(ARENA, &constants, drop, 70);
        let floor = fall.iter().position(|ball| ball.vel[1] > 0.0).unwrap();
        // 2 m take sqrt(2 * 2 / 20) s = 27 ticks.
        assert!((26..=29).contains(&floor), "{floor}");
        let top = fall[floor..]
            .iter()
            .map(|ball| ball.pos[1])
            .fold(0.0, f32::max);
        let expected = 2.0 * (restitution * restitution) as f32;
        let height = top - RADIUS;
        assert!(
            (height / expected - 1.0).abs() < 0.12,
            "{height} {expected}"
        );
    }
}

#[test]
fn it_slides_then_rolls_and_friction_stops_it() {
    // Along the open west lane at 4 m/s, without spin.
    let start = moving([-12.0, RADIUS, 14.0], [0.0, 0.0, -4.0]);
    let slide = follow(ARENA, &[], start, 120);
    let speed = |ball: &Grenade| length(ball.vel);
    // Friction takes 0.6 * 20 m/s2 as long as the surface slips over the floor.
    let taken = speed(&slide[2]) - speed(&slide[7]);
    assert!((taken - 12.0 * 5.0 / 60.0).abs() < 0.15, "{taken}");
    assert!(
        slide
            .windows(2)
            .all(|pair| speed(&pair[1]) <= speed(&pair[0]) + 0.01)
    );
    let rest = slide.iter().position(|ball| ball.at_rest).unwrap();
    assert!(rest < 45, "{rest}");
    let end = slide[rest];
    assert_eq!((end.vel, end.angvel), ([0.0; 3], [0.0; 3]));
    assert!((end.pos[1] - RADIUS).abs() < SINKING, "{end:?}");
    assert!((12.0..13.7).contains(&end.pos[2]), "{end:?}");
    assert!(
        slide[rest..]
            .iter()
            .all(|ball| ball.pos == end.pos && ball.at_rest)
    );

    // Without damping it ends up rolling: the point at the bottom stands still.
    let roll = follow(ARENA, &[("grenade_roll_damping", 0.0)], start, 40)[40];
    let slip = roll.vel[2] - roll.angvel[0] * RADIUS;
    assert!(slip.abs() < 0.01, "{roll:?}");
    // A ball that starts to roll keeps 5/7 of its speed.
    assert!((speed(&roll) - 4.0 * 5.0 / 7.0).abs() < 0.1, "{roll:?}");
}

#[test]
fn a_thrown_grenade_goes_off_near_its_target_in_the_open() {
    let thrower = player([-12.0, 0.0, 17.0], NORTH);
    let long_fuse = sim_with(&[("grenade_fuse_ticks", 200.0)]);
    for (aim, farther) in [(2.0, 1.5), (5.0, 2.5), (10.0, 3.0)] {
        let target = [-12.0, 0.0, 17.0 - aim];
        let blast = path(&sim(), thrower, target)[89];
        let overshoot = target[2] - blast[2];
        assert!((0.0..farther).contains(&overshoot), "{aim}: {overshoot}");

        // It comes to rest on the floor, not in mid-air.
        let path = path(&long_fuse, thrower, target);
        let rest = path[199];
        assert!((rest[1] - RADIUS).abs() < SINKING, "{rest:?}");
        let still = path.iter().position(|pos| *pos == rest).unwrap();
        assert!(still < 130 && path[still..].iter().all(|pos| *pos == rest));
    }
}

#[test]
fn the_farthest_throw_lands_before_it_goes_off() {
    // From 1.6 m up, 18 m/s reach 17.7 m.
    let thrower = player([-12.0, 0.0, 19.0], NORTH);
    for aim in [17.7, 30.0] {
        let path = path(&sim(), thrower, [-12.0, 0.0, 19.0 - aim]);
        let landed = path.iter().position(|pos| pos[1] < RADIUS + 0.02).unwrap();
        assert!((75..86).contains(&landed), "{aim}: {landed}");
    }
}

#[test]
fn a_wall_takes_more_of_the_speed_into_it_than_of_that_along_it() {
    // At 45 degrees into the west wall, high up.
    let start = moving([-19.0, 5.0, 10.0], [-10.0, 0.0, -10.0]);
    let bounce = follow(ARENA, &[], start, 15)[15];
    // Restitution leaves 0.4 of the speed into the wall. Friction would take 0.6 *
    // 1.4 of it from the speed along the wall, but stops once the ball rolls on it
    // with 5/7 of its speed.
    assert!((bounce.vel[0] - 4.0).abs() < 0.2, "{bounce:?}");
    assert!((bounce.vel[2] + 10.0 * 5.0 / 7.0).abs() < 0.3, "{bounce:?}");
    let spin = follow(ARENA, &[("grenade_roll_damping", 0.0)], start, 15)[15].angvel;
    assert!(length(spin) > 100.0, "{spin:?}");

    let smooth = follow(ARENA, &[("grenade_friction", 0.0)], start, 15)[15];
    assert!((smooth.vel[2] + 10.0).abs() < 1e-3, "{smooth:?}");
    assert_eq!(smooth.angvel, [0.0; 3]);
}

#[test]
fn it_rests_on_walkable_slopes_only() {
    // The west ramp rises 3 m over 8 m, which is 20.6 degrees, and is 1.5 m high in
    // its middle. The ball comes down on it slowly.
    let start = moving([-16.0, 1.56, -8.0], [0.0; 3]);
    let walkable = follow(ARENA, &[], start, 60)[60];
    assert!(walkable.at_rest, "{walkable:?}");
    assert!((walkable.pos[2] + 8.0).abs() < 0.1, "{walkable:?}");
    let steep = follow(ARENA, &[("max_slope_deg", 15.0)], start, 60)[60];
    assert!(!steep.at_rest && steep.pos[2] > -7.7, "{steep:?}");
}

/// Throws that bounce off walls and furniture, or roll far.
fn eventful_throws() -> Vec<(&'static str, Player, [f32; 3])> {
    let mut throws = vec![
        (ARENA, player([-12.0, 0.0, 16.0], NORTH), [-12.0, 0.0, 6.0]),
        (ARENA, player([-12.0, 0.0, 4.0], NORTH), [-8.0, 2.0, 4.5]),
        (ARENA, player([-16.0, 0.0, 2.0], NORTH), [-15.5, 1.0, -7.0]),
        (OFFICE, player([-9.0, 0.0, 0.0], NORTH), [-7.0, 1.0, 0.3]),
        (
            OFFICE,
            player([-16.0, 0.0, 13.0], NORTH),
            [-20.0, 0.0, 16.0],
        ),
        (OFFICE, player([5.0, 0.0, 9.5], NORTH), [6.0, 0.5, 7.0]),
    ];
    for step in 0..12 {
        let angle = step as f32 * std::f32::consts::TAU / 12.0;
        let target = [angle.sin() * 6.0 - 4.0, 0.0, angle.cos() * 6.0 + 3.0];
        throws.push((OFFICE, player([-4.0, 0.0, 3.0], NORTH), target));
        throws.push((ARENA, player([-4.0, 0.0, 3.0], NORTH), target));
    }
    throws
}

#[test]
fn a_tick_depends_on_nothing_but_the_encoded_state() {
    for (map, thrower, target) in eventful_throws() {
        let throw = [idle().throw(target)];
        let start = match_of(&[thrower]);
        let path = sim_on(map)
            .grenade_path(&start.encode(), 0, target)
            .unwrap();
        // All ticks in slices of 60, and with the state encoded and decoded after
        // each one.
        for (constants, slices) in [(&[][..], 2), (&[ONE_TICK][..], 90)] {
            let sim = sim_on_with(map, constants);
            let mut state = start.clone();
            let mut positions = Vec::new();
            let mut ends = Vec::new();
            for slice in 0..slices {
                let plan = if slice == 0 { &throw } else { &[idle()] };
                let (next, ticks) = play(&sim, &state, plan);
                positions.extend(ticks.iter().flat_map(|tick| &tick.grenades).map(|g| g.pos));
                ends.extend(blasts(&ticks).iter().map(|(_, _, point)| *point));
                state = next;
            }
            assert_eq!(positions, path[..89], "{map} {target:?} {constants:?}");
            assert_eq!(ends, path[89..], "{map} {target:?} {constants:?}");
        }
    }
}

#[test]
fn the_path_is_what_resolving_does() {
    let sim = sim_on(OFFICE);
    let state = sim.initial_state(2, 0).unwrap();
    let state = State::decode(&state).unwrap();
    for target in [[-12.0, 1.0, -13.0], [-5.0, 4.0, -9.0], [0.0, 0.0, 0.0]] {
        let expected = sim.grenade_path(&state.encode(), 1, target).unwrap();
        assert_eq!(expected.len(), 90);
        let throw = [idle(), forward(20).throw(target)];
        let (middle, first) = play(&sim, &state, &throw);
        let (_, second) = play(&sim, &middle, &[idle(), idle()]);
        let ticks: Vec<_> = first.iter().chain(&second).cloned().collect();
        for (index, tick) in ticks[..89].iter().enumerate() {
            let [grenade] = tick.grenades[..] else {
                panic!("{:?}", tick.grenades);
            };
            assert_eq!(grenade.owner, 1);
            assert_eq!(grenade.pos, expected[index]);
            assert_eq!(grenade.fuse, 89 - index as i32);
        }
        assert_eq!(blasts(&ticks), [(89, 1, expected[89])]);
        assert!(ticks[89..].iter().all(|tick| tick.grenades.is_empty()));
        // Having no grenade makes no difference to the question.
        assert_eq!(
            sim.grenade_path(&middle.encode(), 0, target).unwrap().len(),
            90
        );
        let again = State {
            players: state.players.clone(),
            ..middle
        };
        let again = sim.grenade_path(&again.encode(), 1, target).unwrap();
        assert_eq!(again, expected);
    }
}

#[test]
fn bad_questions_about_paths_are_refused() {
    let state = match_of(&[player([0.0; 3], NORTH)]).encode();
    let sim = sim();
    let ask = |state: &[u8], player, x| sim.grenade_path(state, player, [x, 0.0, 0.0]);
    assert_eq!(ask(&state, 1, 0.0), Err(SimError::BadPlayerIndex));
    assert_eq!(ask(&state[1..], 0, 0.0), Err(SimError::BadState));
    assert_eq!(ask(&state, 0, f32::INFINITY), Err(SimError::PlanBadTarget));
    assert_eq!(ask(&state, 0, f32::MAX).unwrap().len(), 90);
}

/// Distance from a point to a box of the map, 0 inside.
fn distance_to_box(point: [f32; 3], cuboid: &Value) -> f32 {
    length([0, 1, 2].map(|axis| {
        let value = |key: &str| cuboid[key][axis].as_f64().unwrap() as f32;
        ((point[axis] - value("center")).abs() - value("half")).max(0.0)
    }))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn grenades_never_get_into_or_through_anything(
        spawn in 0u32..8,
        is_office in any::<bool>(),
        yaw in 0f32..std::f32::consts::TAU,
        slope in -3f32..3.0,
        speed in prop_oneof![Just(18.0), Just(200.0)],
        restitution in prop_oneof![Just(0.4), Just(1.0)],
    ) {
        let map_name = if is_office { OFFICE } else { ARENA };
        let sim = sim_on_with(
            map_name,
            &[("grenade_speed", speed), ("grenade_restitution", restitution)],
        );
        let state = sim.initial_state(8, 0).unwrap();
        let [x, y, z] = State::decode(&state).unwrap().players[spawn as usize].pos;
        let target = [x + yaw.sin(), y + 1.6 + slope, z + yaw.cos()];
        let level: Value = serde_json::from_slice(map(map_name)).unwrap();
        for pos in sim.grenade_path(&state, spawn, target).unwrap() {
            prop_assert!(pos.iter().all(|value| value.is_finite()));
            for cuboid in level["boxes"].as_array().unwrap() {
                let distance = distance_to_box(pos, cuboid);
                prop_assert!(distance > RADIUS - SINKING, "{:?} {:?} {}", pos, cuboid, distance);
            }
            for ramp in level["ramps"].as_array().unwrap() {
                // Both rise by 3 m over 8 m towards negative z.
                let value = |key: &str, axis: usize| ramp[key][axis].as_f64().unwrap() as f32;
                let inside = |axis| value("min", axis) < pos[axis] && pos[axis] < value("max", axis);
                let surface = (value("max", 2) - pos[2]) * 3.0 / 8.0;
                prop_assert!(!(inside(0) && inside(2)) || pos[1] > surface, "{:?}", pos);
            }
            // The outer walls are 8 m high and have no roof.
            prop_assert!(pos[1] > 8.0 || (pos[0].abs() < 20.0 && pos[2].abs() < 20.0), "{:?}", pos);
            if pos[1] > 8.0 {
                break;
            }
        }
    }
}

#[test]
fn it_never_gets_through_a_partition() {
    // 0.3 m thick at x = -7, 1.4 m high, from z = -2 to z = 2. The ball flies 0.3 m
    // per tick.
    for step in 0..60 {
        let from = -7.0 - 0.5 - step as f32 * 0.01;
        for slant in [-1.0f32, -0.4, 0.0, 0.2, 0.9] {
            for (height, rise) in [(0.3, 0.1f32), (0.8, 0.0), (1.2, -0.2), (0.1, 0.0)] {
                let length = (1.0 + slant * slant + rise * rise).sqrt();
                let vel = [1.0, rise, slant].map(|value| value / length * 18.0);
                let start = moving([from, height, 0.0], vel);
                for ball in follow(OFFICE, &[], start, 12) {
                    assert!(ball.pos[0] < -7.15 - RADIUS + SINKING, "{start:?} {ball:?}");
                }
            }
        }
    }
}

#[test]
fn a_corner_holds_it() {
    // Into the south-west corner of the arena, on the floor.
    for speed in [18.0, 180.0] {
        let sim = sim_with(&[("grenade_speed", speed)]);
        for aside in [-0.5, 0.0, 0.3] {
            let thrower = player([-19.0, 0.0, 19.0], NORTH);
            for pos in path(&sim, thrower, [-20.0, 0.0, 20.0 + aside]) {
                let least = RADIUS - SINKING;
                assert!(pos[0] > -20.0 + least && pos[2] < 20.0 - least, "{pos:?}");
                assert!(pos[1] > least, "{pos:?}");
            }
        }
    }
}

#[test]
fn it_goes_off_half_way_through_the_next_slice() {
    let state = match_of(&[
        player([-16.0, 0.0, 16.0], NORTH),
        player([-16.0, 0.0, 4.0], NORTH),
    ]);
    let sim = sim();
    let (middle, first) = play(&sim, &state, &[idle().throw([-16.0, 0.0, 8.0]), idle()]);
    assert_eq!(blasts(&first), []);
    let grenade = middle.grenades[0];
    assert_eq!((grenade.owner, grenade.fuse), (0, 30));
    let (end, second) = play(&sim, &middle, &[idle(), idle()]);
    assert_eq!(second[28].grenades[0].fuse, 1);
    assert_eq!(second[29].grenades, []);
    let [(29, 0, point)] = blasts(&second)[..] else {
        panic!("{:?}", blasts(&second));
    };
    let hits = blast_hits(&second);
    let expected = 100.0 * (1.0 - distance(point, [-16.0, point[1], 4.0]) / 6.0);
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].0, hits[0].1, hits[0].2, hits[0].4),
        (29, 0, 1, false)
    );
    assert!(
        (hits[0].3 as f32 - expected).abs() <= 1.0,
        "{hits:?} {expected}"
    );
    assert_eq!(end.players[1].health, 100 - hits[0].3);
    assert_eq!(second[28].players[1].health, 100);
    assert_eq!(second[29].players[1].health, 100 - hits[0].3);
    // Where it went off, until the cooldown is over.
    assert_eq!((end.grenades[0].fuse, end.grenades[0].pos), (-30, point));
}

#[test]
fn damage_falls_evenly_with_the_distance_to_the_body() {
    let ground = [0.0, 0.05, 0.0];
    let at = |x: f32| [x, 0.0, 0.0];
    assert_eq!(damage(ground, &[at(0.0)]), [100]);
    assert_eq!(damage(ground, &[at(1.5), at(-3.0), at(4.5)]), [75, 50, 25]);
    assert_eq!(damage(ground, &[at(5.9), at(-6.1)]), [2, 0]);
    // Overhead, the distance is to the head, 1.8 m up.
    assert_eq!(damage([0.0, 4.8, 0.0], &[at(0.0)]), [50]);
}

#[test]
fn walls_shield_from_a_blast_and_low_edges_do_not() {
    // On either side of the pillar at x = -9..-7, z = 3..5.
    let grenade = [-10.0, 0.05, 4.0];
    assert_eq!(
        damage(grenade, &[[-6.5, 0.0, 4.0], [-13.5, 0.0, 4.0]]),
        [0, 42]
    );
    // The step at z = 13..15 is 0.25 m high, the grenade right in front of it.
    assert_eq!(damage([0.0, 0.05, 12.9], &[[0.0, 0.25, 14.4]]), [75]);
    // 5 cm under the deck, whose underside is 2.5 m high.
    assert_eq!(damage([0.0, 2.45, -16.0], &[[0.0, 0.0, -16.0]]), [89]);
}

#[test]
fn a_kill_scores_and_killing_oneself_costs_a_frag() {
    let mut state = match_of(&[
        player([0.0; 3], NORTH),
        Player {
            health: 50,
            frags: 3,
            ..player([1.5, 0.0, 0.0], NORTH)
        },
    ]);
    state.grenades = vec![lying(0, [0.0, 0.05, 0.0], 1)];
    let (end, ticks) = play(&sim(), &state, &[idle(), idle()]);
    assert_eq!(
        blast_hits(&ticks),
        [(0, 0, 0, 100, true), (0, 0, 1, 75, true)]
    );
    assert_eq!([end.players[0].frags, end.players[1].frags], [0, 3]);
    let alone = State {
        players: vec![state.players[0]],
        ..state
    };
    let (end, _) = play(&sim(), &alone, &[idle()]);
    assert_eq!((end.players[0].frags, end.players[0].health), (-1, 100));
    // The grenade survives the respawn of its owner.
    assert_eq!(end.grenades[0].fuse, -59);
}

#[test]
fn blasts_of_one_tick_count_together() {
    // Owners 1 and 2 stand far away from victim 0.
    let hits = |distances: [f32; 2]| {
        let mut state = match_of(&[
            player([0.0; 3], NORTH),
            player([18.0, 0.0, 18.0], NORTH),
            player([-18.0, 0.0, 18.0], NORTH),
        ]);
        state.grenades = vec![
            lying(1, [distances[0], 0.05, 0.0], 1),
            lying(2, [-distances[1], 0.05, 0.0], 1),
        ];
        let (end, ticks) = play(&sim(), &state, &vec![idle(); 3]);
        let hits = blast_hits(&ticks);
        (hits, [end.players[1].frags, end.players[2].frags])
    };
    // Neither alone kills. The harder one scores, whoever threw first.
    let (taken, frags) = hits([3.6, 1.8]);
    assert_eq!(taken, [(0, 1, 0, 40, false), (0, 2, 0, 70, true)]);
    assert_eq!(frags, [0, 1]);
    // Among equals it is the one thrown first.
    let (taken, frags) = hits([3.0, 3.0]);
    assert_eq!(taken, [(0, 1, 0, 50, true), (0, 2, 0, 50, false)]);
    assert_eq!(frags, [1, 0]);
}

#[test]
fn bullets_count_before_blasts() {
    let mut state = match_of(&[
        Player {
            health: 25,
            ..player([0.0; 3], NORTH)
        },
        player([0.0, 0.0, 18.0], NORTH),
        player([18.0, 0.0, 18.0], NORTH),
    ]);
    state.bullets = vec![bullet(0, 1, [0.0, 0.9, 1.0], [0.0, 0.9, 0.0])];
    state.grenades = vec![lying(2, [0.0, 0.05, 0.0], 1)];
    let (end, ticks) = play(&sim(), &state, &vec![idle(); 3]);
    assert_eq!(blast_hits(&ticks), []);
    assert_eq!([end.players[1].frags, end.players[2].frags], [1, 0]);
}

#[test]
fn the_next_grenade_comes_after_the_cooldown() {
    let sim = sim();
    let mut state = match_of(&[player([-16.0, 0.0, 16.0], NORTH)]);
    let throw = [forward(24).throw([-16.0, 0.0, 0.0])];
    let mut thrown = Vec::new();
    for slice in 0..14 {
        let before = state.grenades.clone();
        let (next, _) = play(&sim, &state, &throw);
        // A throw starts a new fuse.
        if next
            .grenades
            .first()
            .is_some_and(|grenade| grenade.fuse == 30)
        {
            assert_eq!(before, []);
            thrown.push(slice);
        }
        state = next;
        state.players[0] = player([-16.0, 0.0, 16.0], NORTH);
    }
    // 90 + 240 ticks are five and a half slices.
    assert_eq!(thrown, [0, 6, 12]);
}

#[test]
fn a_throw_without_a_grenade_is_ignored_but_costs_its_reservation() {
    let sim = sim();
    let target = [-16.0, 0.0, 2.0];
    let mut state = match_of(&[player([0.0, 0.0, 16.0], NORTH)]);
    state.grenades = vec![lying(0, [5.0, 0.05, 5.0], -200)];
    let (end, _) = play(&sim, &state, &[forward(24).throw(target)]);
    assert_eq!(end.grenades, []);
    assert!(end.players[0].pos[2] < 14.0);
    let state = state.encode();
    let plan = |plan: Plan| sim.validate_plan(&state, 0, &plan.encode());
    assert_eq!(sim.grenade_reserved_ticks(), 36);
    assert_eq!(plan(forward(24).throw(target)), Ok(()));
    assert_eq!(
        plan(forward(25).throw(target)),
        Err(SimError::PlanOverBudget)
    );

    // The dead do not throw.
    let mut dead = match_of(&[player([0.0; 3], NORTH), player([0.0, 0.0, 9.0], NORTH)]);
    dead.players[0].health = 0;
    let (end, _) = play(&sim, &dead, &[idle().throw(target), idle()]);
    assert_eq!(end.grenades, []);
}

#[test]
fn players_do_not_stop_it() {
    let sim = sim();
    let thrower = player([-16.0, 0.0, 16.0], EAST);
    let target = [-4.0, 0.0, 16.0];
    let bystander = player([-15.0, 0.0, 16.0], NORTH);
    let throw = idle().throw(target);
    let (alone, _) = play(&sim, &match_of(&[thrower]), std::slice::from_ref(&throw));
    let (together, _) = play(
        &sim,
        &match_of(&[thrower, bystander]),
        &[throw, idle().hold(FORWARD, TICKS)],
    );
    assert_eq!(alone.grenades, together.grenades);
}
