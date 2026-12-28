//! Grenades with the fixture constants: thrown from the eye, 1.6 m above the feet, at
//! 18 m/s, under a gravity of 20 m/s². They are balls of 5 cm in radius. They go
//! off 90 ticks, 1.5 s, after the throw, reach 6 m, and their owner has the next one two
//! slices after the slice of the throw.

mod common;

use common::{
    ARENA, BACK, EAST, FORWARD, IDLE, JUMP, NORTH, OFFICE, Plan, TICKS, Tick, bullet, distance,
    forward, idle, length, map, match_of, play, player, sim, sim_on, sim_on_with, sim_with,
};
use fps_sim::plan::Frame;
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
        wait: 2,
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

/// The path of the grenade that `plan` throws.
fn path(sim: &Sim, thrower: Player, plan: &Plan) -> Vec<[f32; 3]> {
    let state = match_of(&[thrower]).encode();
    sim.grenade_path(&state, 0, &plan.encode()).unwrap()
}

/// Someone who stands at `pos` and looks along `yaw` and `pitch`.
fn looking(pos: [f32; 3], yaw: i32, pitch: i32) -> Player {
    Player {
        pitch,
        ..player(pos, yaw.rem_euclid(36000))
    }
}

/// Throws as the slice begins.
fn throw() -> Plan {
    idle().throw()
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

/// Where a ball is some ticks after it left `from` with the speed `vel`, as long as it
/// meets nothing.
fn on_parabola(from: [f32; 3], vel: [f32; 3], ticks: usize) -> [f32; 3] {
    let time = ticks as f32 / 60.0;
    let fall = [0.0, 10.0 * time * time, 0.0];
    [0, 1, 2].map(|axis| from[axis] + vel[axis] * time - fall[axis])
}

#[test]
fn it_leaves_along_the_view_at_its_full_speed() {
    let sim = sim();
    // In the middle of the arena, with nothing around for the first 20 ticks.
    let eye = [0.0, 1.6, 0.0];
    for (yaw, pitch) in [
        (0, 0),
        (0, 4500),
        (9000, 4500),
        (-13000, 7000),
        (17000, 3000),
        (0, 8900),
    ] {
        let path = path(&sim, looking([0.0; 3], yaw, pitch), &throw());
        assert_eq!(path.len(), 90);
        let [yaw, pitch] = [yaw, pitch].map(|angle| (angle as f32 / 100.0).to_radians());
        let level = 18.0 * pitch.cos();
        // Yaw 0 looks to -z and turns left, to -x.
        let vel = [-yaw.sin() * level, 18.0 * pitch.sin(), -yaw.cos() * level];
        for ticks in [1, 10, 20] {
            let expected = on_parabola(eye, vel, ticks);
            let off = distance(path[ticks - 1], expected);
            assert!(off < 2e-3, "{yaw} {pitch}: {off} after {ticks}");
        }
    }
}

#[test]
fn a_view_above_the_horizon_throws_steeper_than_it_looks() {
    let scaled = |scale: f64| sim_with(&[("grenade_pitch_scale", scale)]);
    let thrown = |sim: &Sim, pitch| path(sim, looking([0.0; 3], NORTH, pitch), &throw());
    for (scale, view, launch) in [
        (2.0, 1700, 3400),
        (2.0, 1, 2),
        (1.5, 2001, 3002),
        // No steeper than anybody can look.
        (2.0, 4450, 8900),
        (2.0, 6000, 8900),
        // At the horizon and below it goes where the view goes.
        (2.0, 0, 0),
        (2.0, -1700, -1700),
        (1.0, 1700, 1700),
    ] {
        let actual = thrown(&scaled(scale), view);
        assert_eq!(actual, thrown(&scaled(1.0), launch), "{scale} {view}");
    }
}

#[test]
fn a_throw_that_is_steeper_than_the_view_follows_its_path() {
    let sim = sim_with(&[("grenade_pitch_scale", 2.0)]);
    let state = match_of(&[looking([-12.0, 0.0, 16.0], NORTH, 1700)]);
    let expected = path(&sim, state.players[0], &throw());
    let (next, ticks) = play(&sim, &state, &[throw()]);
    let flown: Vec<_> = ticks.iter().map(|tick| tick.grenades[0].pos).collect();
    assert_eq!(flown, expected[..TICKS]);
    // The view itself stays where the plan has put it.
    assert_eq!(next.players[0].pitch, 1700);
}

#[test]
fn it_leaves_from_where_the_player_is_and_looks_when_the_frame_is_reached() {
    let sim = sim();
    let thrower = player([-16.0, 0.0, 16.0], NORTH);
    let walk = forward(20);
    // 20 ticks of 7 m/s.
    let there = [-16.0, 1.6, 16.0 - 20.0 * 7.0 / 60.0];
    let check = |plan: &Plan, yaw: f32| {
        let start = path(&sim, thrower, plan)[0];
        let (sin, cos) = yaw.to_radians().sin_cos();
        let expected = on_parabola(there, [-18.0 * sin, 0.0, -18.0 * cos], 1);
        assert!(distance(start, expected) < 5e-3, "{start:?} {expected:?}");
    };

    // The turns before it count, what comes after it does not.
    let plan = walk.clone().turn(-9000, 0).throw();
    check(&plan.turn(5000, 0).hold(BACK, 10), -90.0);
    // So does the turn of its own frame, and it leaves before the step.
    let step = Frame {
        throw: true,
        yaw_delta: 600,
        ..FORWARD
    };
    check(&walk.hold(step, 1).hold(FORWARD, 10), 6.0);
}

#[test]
fn a_throw_in_mid_air_leaves_from_there() {
    let plan = idle().hold(JUMP, 1).hold(IDLE, 9).throw();
    let path = path(&sim(), player([0.0; 3], NORTH), &plan);
    // The sum of (6 - k / 3) / 60 for k in 1..=10.
    let height = 1.6 + 0.6944;
    assert!((path[0][1] - height).abs() < 5e-3, "{:?}", path[0]);
}

#[test]
fn a_plan_without_a_throw_has_no_path() {
    let plan = forward(10).turn(9000, 0).watch([0.0; 3], 1.0);
    assert_eq!(path(&sim(), player([0.0; 3], NORTH), &plan), [[0.0; 3]; 0]);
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
fn the_pitch_decides_how_far_it_goes() {
    let long_fuse = sim_with(&[("grenade_fuse_ticks", 240.0)]);
    let mut last = 0.0;
    for pitch in [-3000, -1000, 0, 1000, 2000, 4500] {
        let path = path(
            &long_fuse,
            looking([-12.0, 0.0, 17.0], NORTH, pitch),
            &throw(),
        );
        let landed = path.iter().position(|pos| pos[1] < RADIUS + 0.02).unwrap();
        // From 1.55 m above where it touches the floor.
        let angle = (pitch as f32 / 100.0).to_radians();
        let (up, level) = (18.0 * angle.sin(), 18.0 * angle.cos());
        let time = (up + (up * up + 2.0 * 20.0 * 1.55).sqrt()) / 20.0;
        let flown = 17.0 - path[landed][2];
        assert!((flown - level * time).abs() < 0.35, "{pitch}: {flown}");
        assert!(flown > last);
        last = flown;

        // It comes to rest on the floor a few metres on, not in mid-air.
        let rest = path[239];
        assert!((rest[1] - RADIUS).abs() < SINKING, "{rest:?}");
        let rolled = path[landed][2] - rest[2];
        assert!((0.0..8.0).contains(&rolled), "{pitch}: {rolled}");
        let still = path.iter().position(|pos| *pos == rest).unwrap();
        assert!(still < 200 && path[still..].iter().all(|pos| *pos == rest));
    }
}

#[test]
fn the_farthest_throw_lands_before_it_goes_off() {
    // From 1.6 m up, 18 m/s reach 17.7 m.
    let thrower = looking([-12.0, 0.0, 19.0], NORTH, 4500);
    let path = path(&sim(), thrower, &throw());
    let landed = path.iter().position(|pos| pos[1] < RADIUS + 0.02).unwrap();
    assert!((75..86).contains(&landed), "{landed}");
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

/// Throws that bounce off walls and furniture, or roll far, some of them after a walk,
/// a turn or a jump.
fn eventful_throws() -> Vec<(&'static str, Player, Plan)> {
    let mut throws = vec![
        (ARENA, looking([-12.0, 0.0, 16.0], NORTH, 2000), throw()),
        (ARENA, looking([-12.0, 0.0, 4.0], -9500, 500), throw()),
        (ARENA, looking([-16.0, 0.0, 2.0], -300, -500), throw()),
        (OFFICE, looking([-9.0, 0.0, 0.0], -8000, 0), throw()),
        (OFFICE, looking([-16.0, 0.0, 13.0], 12700, 1000), throw()),
        (OFFICE, looking([5.0, 0.0, 9.5], -2000, -2000), throw()),
        (
            ARENA,
            player([-16.0, 0.0, 16.0], NORTH),
            forward(10)
                .turn(8000, 3000)
                .throw()
                .turn(-6000, -3000)
                .hold(FORWARD, 5),
        ),
        (
            OFFICE,
            player([-9.0, 0.0, 6.0], NORTH),
            idle()
                .turn(-9000, 0)
                .hold(JUMP, 1)
                .hold(FORWARD, 8)
                .turn(-1200, 600)
                .throw()
                .hold(IDLE, 5),
        ),
    ];
    for step in 0..12 {
        let thrower = looking(
            [-4.0, 0.0, 3.0],
            step * 3000 - 18000,
            1000 + 500 * (step % 5),
        );
        throws.push((OFFICE, thrower, throw()));
        throws.push((ARENA, thrower, throw()));
    }
    throws
}

#[test]
fn a_tick_depends_on_nothing_but_the_encoded_state() {
    for (map, thrower, plan) in eventful_throws() {
        // Only throws at the start fit into slices of a single tick.
        if plan.frames.len() > 1 {
            continue;
        }
        let throw = [plan];
        let start = match_of(&[thrower]);
        let path = path(&sim_on(map), thrower, &throw[0]);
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
            assert_eq!(positions, path[..89], "{map} {throw:?} {constants:?}");
            assert_eq!(ends, path[89..], "{map} {throw:?} {constants:?}");
        }
    }
}

#[test]
fn the_path_is_what_resolving_does() {
    for (map, thrower, plan) in eventful_throws() {
        let sim = sim_on(map);
        // Someone far away has the lower index.
        let state = match_of(&[player([19.0, 0.0, 19.0], NORTH), thrower]);
        let ask = |state: &State| sim.grenade_path(&state.encode(), 1, &plan.encode());
        let expected = ask(&state).unwrap();
        assert_eq!(expected.len(), 90);
        let start = plan.frames.iter().position(|frame| frame.throw).unwrap();

        let (middle, first) = play(&sim, &state, &[idle(), plan.clone()]);
        let (_, second) = play(&sim, &middle, &[idle(), idle()]);
        let (_, third) = play(&sim, &middle, &[idle(), idle()]);
        assert_eq!(second, third);
        let ticks: Vec<_> = first.iter().chain(&second).cloned().collect();
        assert!(ticks[..start].iter().all(|tick| tick.grenades.is_empty()));
        for (index, tick) in ticks[start..start + 89].iter().enumerate() {
            let [grenade] = tick.grenades[..] else {
                panic!("{:?}", tick.grenades);
            };
            assert_eq!(
                (grenade.owner, grenade.pos),
                (1, expected[index]),
                "{plan:?}"
            );
            assert_eq!(grenade.fuse, 89 - index as i32);
        }
        // The fuse runs from the tick of the throw.
        assert_eq!(blasts(&ticks), [(start + 89, 1, expected[89])]);

        // Having no grenade makes no difference to the question.
        let again = State {
            players: state.players.clone(),
            ..middle
        };
        assert!(!again.grenades.is_empty());
        assert_eq!(ask(&again).unwrap(), expected);
    }
}

#[test]
fn bad_questions_about_paths_are_refused() {
    let state = match_of(&[player([0.0; 3], NORTH)]).encode();
    let sim = sim();
    let ask = |state: &[u8], player, plan: &Plan| sim.grenade_path(state, player, &plan.encode());
    let throw = throw();
    assert_eq!(ask(&state, 1, &throw), Err(SimError::BadPlayerIndex));
    assert_eq!(ask(&state[1..], 0, &throw), Err(SimError::BadState));
    let twice = throw.throw();
    assert_eq!(ask(&state, 0, &twice), Err(SimError::PlanBadThrow));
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
        yaw in 0..36000,
        pitch in -7500..7500,
        speed in prop_oneof![Just(18.0), Just(200.0)],
        restitution in prop_oneof![Just(0.4), Just(1.0)],
    ) {
        let map_name = if is_office { OFFICE } else { ARENA };
        let sim = sim_on_with(
            map_name,
            &[("grenade_speed", speed), ("grenade_restitution", restitution)],
        );
        let mut state = State::decode(&sim.initial_state(8, 0).unwrap()).unwrap();
        state.players[spawn as usize].yaw = yaw;
        state.players[spawn as usize].pitch = pitch;
        let state = state.encode();
        let plan = throw().encode();
        let level: Value = serde_json::from_slice(map(map_name)).unwrap();
        for pos in sim.grenade_path(&state, spawn, &plan).unwrap() {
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
        for aside in [-1500, 0, 1000] {
            // To the south-west and down.
            let thrower = looking([-19.0, 0.0, 19.0], 13500 + aside, -4000);
            for pos in path(&sim, thrower, &throw()) {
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
        looking([-16.0, 0.0, 16.0], NORTH, 1000),
        player([-16.0, 0.0, 4.0], NORTH),
    ]);
    let sim = sim();
    let (middle, first) = play(&sim, &state, &[throw(), idle()]);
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
    // Where it went off, until its owner has the next one.
    let gone = end.grenades[0];
    assert_eq!((gone.fuse, gone.pos, gone.wait), (-30, point, 1));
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
fn a_player_can_throw_again_two_slices_after_the_slice_of_the_throw() {
    let sim = sim();
    let start = match_of(&[looking([-16.0, 0.0, 16.0], NORTH, 2000)]);
    let now = throw();
    // At the first and at the last tick of a slice makes no difference.
    let late = idle().hold(IDLE, 59).hold(
        Frame {
            throw: true,
            ..FORWARD
        },
        1,
    );
    for plan in [now, late] {
        let mut state = start.clone();
        let mut thrown = Vec::new();
        let mut waits = Vec::new();
        for slice in 0..8 {
            let had_one = state.grenades.is_empty();
            let (next, ticks) = play(&sim, &state, std::slice::from_ref(&plan));
            // Only in the tick of the throw is all of the fuse but one left.
            let throws = ticks.iter().flat_map(|tick| &tick.grenades);
            let throws = throws.filter(|grenade| grenade.fuse == 89).count();
            assert_eq!(throws, usize::from(had_one), "{slice}");
            if had_one {
                thrown.push(slice);
            }
            waits.push(next.grenades.first().map(|grenade| grenade.wait));
            state = next;
            state.players[0] = start.players[0];
        }
        assert_eq!(thrown, [0, 3, 6]);
        assert_eq!(waits[..3], [Some(2), Some(1), None]);
    }
}

#[test]
fn a_grenade_that_is_still_to_go_off_keeps_its_owner_from_the_next() {
    let sim = sim_with(&[("grenade_cooldown_slices", 0.0)]);
    let mut state = match_of(&[looking([-16.0, 0.0, 16.0], NORTH, 2000)]);
    let mut thrown = Vec::new();
    for slice in 0..4 {
        if state.grenades.is_empty() {
            thrown.push(slice);
        }
        state = play(&sim, &state, &[throw()]).0;
        state.players[0].health = 100;
    }
    // 90 ticks end in the middle of the second slice.
    assert_eq!(thrown, [0, 2]);
}

#[test]
fn a_zone_and_a_throw_work_in_one_slice() {
    let sim = sim();
    let state = match_of(&[
        player([-16.0, 0.0, 16.0], NORTH),
        player([-16.0, 0.0, 4.0], NORTH),
    ]);
    let shoot = idle().watch([-16.0, 0.9, 4.0], 1.0);
    let both = shoot.clone().hold(IDLE, 3).throw();
    let (alone, expected) = play(&sim, &state, &[shoot, idle()]);
    let (end, ticks) = play(&sim, &state, &[both, idle()]);
    assert_eq!([alone.players[0].frags, end.players[0].frags], [1, 1]);
    assert_eq!(end.grenades.len(), 1);
    // It shoots in the tick of the throw as in any other.
    for (tick, expected) in ticks.iter().zip(&expected) {
        assert_eq!(tick.events, expected.events);
        assert_eq!(tick.players, expected.players);
    }
}

#[test]
fn a_throw_without_a_grenade_is_ignored() {
    let sim = sim();
    let mut state = match_of(&[player([0.0, 0.0, 16.0], NORTH)]);
    let old = lying(0, [5.0, 0.05, 5.0], -200);
    state.grenades = vec![old];
    let plan = forward(24).turn(0, 4500).throw();
    let (end, ticks) = play(&sim, &state, &[plan]);
    assert!(ticks.iter().all(|tick| tick.grenades.is_empty()));
    assert_eq!((end.grenades.len(), end.grenades[0].pos), (1, old.pos));
    // The rest of the plan is played as if it had one.
    assert!(end.players[0].pos[2] < 14.0);
    assert_eq!(end.players[0].pitch, 4500);

    // The dead do not throw.
    let mut dead = match_of(&[player([0.0; 3], NORTH), player([0.0, 0.0, 9.0], NORTH)]);
    dead.players[0].health = 0;
    let (end, _) = play(&sim, &dead, &[throw(), idle()]);
    assert_eq!(end.grenades, []);
}

#[test]
fn players_do_not_stop_it() {
    let sim = sim();
    let thrower = looking([-16.0, 0.0, 16.0], EAST, 3000);
    let bystander = player([-15.0, 0.0, 16.0], NORTH);
    let throw = throw();
    let (alone, _) = play(&sim, &match_of(&[thrower]), std::slice::from_ref(&throw));
    let (together, _) = play(
        &sim,
        &match_of(&[thrower, bystander]),
        &[throw, idle().hold(FORWARD, TICKS)],
    );
    assert_eq!(alone.grenades, together.grenades);
}
