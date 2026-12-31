//! Zones, shots, bullets, damage and respawn on `arena01` with the fixture
//! constants: 60 ticks per slice, bullets of 60 m/s, so 1 m per tick, a shot
//! every 6 ticks, and 4 hits to kill. A player's centre is 0.9 m and the eye
//! 1.6 m above the feet.

mod common;

use common::{
    AT_ONCE, EAST, FORWARD, IDLE, JUMP, NORTH, Plan, RIGHT, SOUTH, TICKS, Tick, WEST, bullet,
    distance, forward, idle, length, match_of, play, player, scenarios, sim, sim_with,
};
use fps_sim::plan::{Frame, Zone};
use fps_sim::rng::Rng;
use fps_sim::state::{Bullet, Player, State, Watch};
use fps_sim::trace::{Event, EventKind};
use fps_sim::{Sim, SimError};

/// Ticks that every zone of [`slow_sim`] takes to arm.
const ARMING: usize = 15;

fn quick_sim() -> Sim {
    sim_with(&AT_ONCE)
}

/// Shots at once, at players who survive them.
fn quick_sim_of_the_tough() -> Sim {
    sim_with(&[&AT_ONCE[..], &[("player_health", 1000.0)]].concat())
}

fn events(ticks: &[Tick]) -> impl Iterator<Item = (usize, Event)> {
    ticks
        .iter()
        .enumerate()
        .flat_map(|(tick, record)| record.events.iter().map(move |event| (tick, *event)))
}

/// Tick, shooter and direction of every shot.
fn shots(ticks: &[Tick]) -> Vec<(usize, u8, [f32; 3])> {
    events(ticks)
        .filter_map(|(tick, event)| match event.kind {
            EventKind::Shot { direction, .. } => Some((tick, event.owner, direction)),
            _ => None,
        })
        .collect()
}

fn shot_ticks(ticks: &[Tick]) -> Vec<usize> {
    shots(ticks).iter().map(|(tick, ..)| *tick).collect()
}

/// Tick, shooter, victim and whether it killed, of every hit.
fn hits(ticks: &[Tick]) -> Vec<(usize, u8, u8, bool)> {
    events(ticks)
        .filter_map(|(tick, event)| match event.kind {
            EventKind::Hit { victim, killed, .. } => Some((tick, event.owner, victim, killed)),
            _ => None,
        })
        .collect()
}

/// Tick and place of every impact on the level.
fn impacts(ticks: &[Tick]) -> Vec<(usize, [f32; 3])> {
    events(ticks)
        .filter(|(_, event)| matches!(event.kind, EventKind::Impact { .. }))
        .map(|(tick, event)| (tick, event.point))
        .collect()
}

#[track_caller]
fn assert_near(actual: [f32; 3], expected: [f32; 3], tolerance: f32) {
    for axis in 0..3 {
        assert!(
            (actual[axis] - expected[axis]).abs() <= tolerance,
            "{actual:?} is not within {tolerance} of {expected:?}"
        );
    }
}

/// Whether the zone is live for a player who stands and looks like this.
fn is_live(pos: [f32; 3], yaw: i32, pitch: i32, anchor: [f32; 3]) -> bool {
    let viewer = Player {
        pitch,
        ..player(pos, yaw)
    };
    let plan = idle().watch(anchor, 1.0).encode();
    let state = match_of(&[viewer]).encode();
    sim().preview(&state, 0, &plan).unwrap().zone_live
}

// Players 0 and 1 face each other, 14 m apart along the west wall.
const SHOOTER: [f32; 3] = [-16.0, 0.0, 16.0];
const TARGET: [f32; 3] = [-16.0, 0.0, 2.0];
const AT_SHOOTER: [f32; 3] = [-16.0, 0.9, 16.0];
const AT_TARGET: [f32; 3] = [-16.0, 0.9, 2.0];

fn duel() -> State {
    match_of(&[player(SHOOTER, NORTH), player(TARGET, SOUTH)])
}

#[test]
fn standing_target_is_hit_on_schedule_and_dies_of_the_fourth_hit() {
    let (end, ticks) = play(
        &quick_sim(),
        &duel(),
        &[idle().watch(AT_TARGET, 1.0), idle()],
    );

    // One shot every 6 ticks until the target dies on tick 33.
    let fired = shots(&ticks);
    assert_eq!(shot_ticks(&ticks), [1, 7, 13, 19, 25, 31]);
    // From the eye, 14 m away and 0.7 m down.
    let distance = 14f32.hypot(0.7);
    for (_, owner, direction) in fired {
        assert_eq!(owner, 0);
        assert_near(direction, [0.0, -0.7 / distance, -14.0 / distance], 1e-4);
    }
    // The body's surface is 0.4 m before its axis, 14.02 / 14 longer along the
    // slanted path: 14.017 - 0.401 = 13.6 m. A bullet first moves on the tick
    // after its shot, so it arrives in its 14th tick.
    assert_eq!(
        hits(&ticks),
        [
            (15, 0, 1, false),
            (21, 0, 1, false),
            (27, 0, 1, false),
            (33, 0, 1, true),
        ]
    );
    let health: Vec<_> = [14, 15, 21, 27, 32, 33, 59]
        .iter()
        .map(|tick| ticks[*tick].players[1].health)
        .collect();
    assert_eq!(health, [100, 75, 50, 25, 25, 0, 0]);
    assert!(ticks[32].players[1].alive && !ticks[33].players[1].alive);

    // The last two bullets pass over where it died. 20 m from the shooter they
    // are 0.6 m high at the foot of the ramp. It rises 0.375 and they fall 0.05
    // per metre: they meet 0.6 / 0.425 = 1.41 m later, after 21.4 m.
    let struck = impacts(&ticks);
    assert_eq!(struck.iter().map(|hit| hit.0).collect::<Vec<_>>(), [47, 53]);
    assert_near(struck[0].1, [-16.0, 0.53, -5.41], 0.01);

    assert_eq!(end.players[0].frags, 1);
    assert_eq!(end.players[1].frags, 0);
    assert_eq!(end.bullets, []);
    assert_eq!(end.next_bullet_id, 6);
}

#[test]
fn a_bullet_starts_moving_the_tick_after_the_shot() {
    let (_, ticks) = play(
        &quick_sim(),
        &duel(),
        &[idle().watch(AT_TARGET, 1.0), idle()],
    );
    let eye = [-16.0, 1.6, 16.0];
    for (tick, travelled) in [(1, 0.0), (2, 1.0), (6, 5.0)] {
        let [first] = ticks[tick].bullets[..] else {
            panic!("{:?}", ticks[tick].bullets);
        };
        assert_eq!((first.id, first.owner), (0, 0));
        let offset = [0, 1, 2].map(|axis| first.pos[axis] - eye[axis]);
        assert!((length(offset) - travelled).abs() < 1e-3);
    }
}

#[test]
fn the_dead_stop_firing_but_their_bullets_fly_on() {
    let mut state = duel();
    state.players[0].health = 1000;
    state.players[1].health = 25;
    let plans = [idle().watch(AT_TARGET, 4.0), idle().watch(AT_SHOOTER, 4.0)];
    let (end, ticks) = play(&quick_sim(), &state, &plans);

    let killed_at = hits(&ticks)
        .iter()
        .find(|hit| hit.3)
        .map(|hit| hit.0)
        .unwrap();
    assert_eq!(killed_at, 15);
    let body = ticks[killed_at].players[1];
    assert!(!body.alive && body.health == 0);
    for tick in &ticks[killed_at + 1..] {
        let point = tick.players[1];
        assert_eq!((point.pos, point.alive), (body.pos, false));
        assert!(!point.zone_live && !point.zone_up);
    }

    let fired_by_victim: Vec<_> = shots(&ticks)
        .iter()
        .filter(|shot| shot.1 == 1)
        .map(|shot| shot.0)
        .collect();
    assert_eq!(fired_by_victim, [1, 7, 13]);
    // The one from tick 13 arrives long after the death.
    let hits_by_victim: Vec<_> = hits(&ticks).into_iter().filter(|hit| hit.1 == 1).collect();
    assert_eq!(hits_by_victim.len(), 3);
    assert!(hits_by_victim[2].0 > killed_at);
    assert_eq!(end.players[0].health, 1000 - 3 * 25);
}

#[test]
fn a_player_killed_while_walking_stays_where_it_died() {
    let mut state = duel();
    state.players[1].health = 25;
    let plans = [idle().watch(AT_TARGET, 4.0), forward(60)];
    let (_, ticks) = play(&quick_sim(), &state, &plans);
    let killed_at = hits(&ticks)[0].0;
    let body = ticks[killed_at].players[1];
    // Walking south at 7 / 60 m per tick until then.
    let walked = (killed_at + 1) as f32 * 7.0 / 60.0;
    assert_near(body.pos, [-16.0, 0.0, 2.0 + walked], 0.01);
    assert_eq!(ticks[59].players[1].pos, body.pos);
}

#[test]
fn both_die_when_both_watch_each_other() {
    let plans = [idle().watch(AT_TARGET, 1.0), idle().watch(AT_SHOOTER, 1.0)];
    let (end, ticks) = play(&quick_sim(), &duel(), &plans);
    let mut kills: Vec<_> = hits(&ticks).into_iter().filter(|hit| hit.3).collect();
    kills.sort_by_key(|kill| kill.1);
    assert_eq!(kills, [(33, 0, 1, true), (33, 1, 0, true)]);
    assert_eq!(end.players[0].frags, 1);
    assert_eq!(end.players[1].frags, 1);
    // Nobody was left to keep a distance from when player 0 respawned, so it got
    // spawn 0. Spawn 5 is the farthest from there.
    assert_eq!(end.players[0].pos, [-16.0, 0.0, 16.0]);
    assert_eq!(end.players[1].pos, [8.0, 3.0, -16.0]);
}

#[test]
fn moving_target_is_led() {
    let sim = quick_sim_of_the_tough();
    let mut state = duel();
    state.players[1].health = 1000;
    state.players[1].yaw = NORTH;
    let strafing = idle().hold(RIGHT, 60);
    let (_, ticks) = play(
        &sim,
        &state,
        &[idle().watch([-12.5, 0.9, 2.0], 4.0), strafing.clone()],
    );
    assert_eq!(shot_ticks(&ticks), [1, 7, 13, 19, 25, 31, 37, 43, 49, 55]);
    // At most 15.7 m away, so whatever is fired by tick 43 arrives in time.
    let arrived = hits(&ticks);
    assert!(arrived.len() >= 8, "{arrived:?}");
    assert_eq!(impacts(&ticks), []);

    // Aimed at where the target is on tick 0, a bullet arrives 14 ticks later,
    // 1.6 m behind a body of 0.4 m in radius.
    let eye = [-16.0, 1.6, 16.0];
    let mut unled = state.clone();
    unled.bullets = vec![bullet(0, 0, eye, AT_TARGET)];
    let (_, ticks) = play(&sim, &unled, &[idle(), strafing]);
    assert_eq!(hits(&ticks), []);
    assert_eq!(impacts(&ticks).len(), 1);
}

#[test]
fn bullets_and_cooldown_carry_over_to_the_next_slice() {
    let sim = quick_sim_of_the_tough();
    let mut state = duel();
    state.players[1].health = 1000;
    let watching = [idle().watch(AT_TARGET, 1.0), idle()];
    let (frozen, first) = play(&sim, &state, &watching);

    // Fired on ticks 49 and 55, so they are 10 and 4 m on their way.
    let in_flight: Vec<_> = frozen.bullets.iter().map(|bullet| bullet.id).collect();
    assert_eq!(in_flight, [8, 9]);
    let distance = |bullet: &Bullet| length([0.0, bullet.pos[1] - 1.6, bullet.pos[2] - 16.0]);
    assert!((distance(&frozen.bullets[0]) - 10.0).abs() < 1e-3);
    assert!((distance(&frozen.bullets[1]) - 4.0).abs() < 1e-3);
    let last: Vec<_> = first[59].bullets.iter().map(|bullet| bullet.pos).collect();
    let positions: Vec<_> = frozen.bullets.iter().map(|bullet| bullet.pos).collect();
    assert_eq!(positions, last);

    // They arrive 14 ticks after they were fired, slice boundary or not.
    let (end, second) = play(&sim, &frozen, &[idle().lower(), idle()]);
    assert_eq!(hits(&second), [(3, 0, 1, false), (9, 0, 1, false)]);
    assert_eq!(end.players[1].health, 1000 - 10 * 25);

    // The last shot was on tick 55, so the next is due on tick 61, whether the zone is
    // carried over or put up again.
    for watching in [&watching, &[idle(), idle()]] {
        let (_, second) = play(&sim, &frozen, watching);
        assert_eq!(shot_ticks(&second)[..2], [1, 7]);
    }
    let mut just_fired = frozen.clone();
    just_fired.players[0].cooldown = 4;
    let (_, second) = play(&sim, &just_fired, &watching);
    assert_eq!(shot_ticks(&second)[..2], [3, 9]);
}

#[test]
fn respawn_is_at_the_spawn_farthest_from_the_living() {
    let (end, _) = play(
        &quick_sim(),
        &duel(),
        &[idle().watch(AT_TARGET, 1.0), idle()],
    );
    // Squared distances from (-16, 0, 16): spawn 5 has 24^2 + 3^2 + 32^2 = 1609,
    // spawn 6 has 1280 and spawn 3 has 1220.
    let expected = player([8.0, 3.0, -16.0], 18000);
    assert_eq!(end.players[1], expected);
}

#[test]
fn respawn_keeps_frags_and_breaks_ties_by_the_lowest_spawn() {
    // Spawns 0 and 1 are equally far from the centre and farther than the rest.
    let dead = Player {
        health: 0,
        frags: 7,
        cooldown: 5,
        ..player([5.0, 0.0, 0.0], EAST)
    };
    let state = match_of(&[player([0.0; 3], NORTH), dead]);
    let (end, ticks) = play(&sim(), &state, &[idle(), forward(60)]);
    for tick in &ticks {
        assert_eq!(tick.players[1].pos, [5.0, 0.0, 0.0]);
        assert!(!tick.players[1].alive);
    }
    let expected = Player {
        frags: 7,
        ..player([-16.0, 0.0, 16.0], NORTH)
    };
    assert_eq!(end.players[1], expected);
}

#[test]
fn respawn_looks_at_the_nearest_enemy_and_ignores_the_dead() {
    let dead = |pos| Player {
        health: 0,
        ..player(pos, NORTH)
    };
    // Opposite corners. Spawn 7 at (0, 0, 18) is 16.1 m from the nearer of them,
    // spawn 4 at (-8, 3, -16) only 8.5 m.
    let state = match_of(&[
        dead([0.0, 0.0, 18.0]),
        player([-16.0, 0.0, 16.0], NORTH),
        player([-16.0, 3.0, -16.0], NORTH),
        player([16.0, 0.0, 2.0], NORTH),
    ]);
    let (end, _) = play(&sim(), &state, &vec![idle(); 4]);
    // Nearest enemies, squared: spawn 0: 0, 1: 196, 2: 196, 3: 0, 4: 64,
    // 5: 8^2 + 3^2 + 18^2 = 397, 6: 16^2 + 3^2 = 265, 7: 16^2 + 2^2 = 260.
    assert_eq!(end.players[0].pos, [8.0, 3.0, -16.0]);
}

#[test]
fn the_same_plans_always_give_the_same_shots() {
    let sim = sim();
    let strafe = Frame { strafe: -1, ..IDLE };
    let shots_with = |seed| {
        let state = State::decode(&sim.initial_state(3, seed).unwrap()).unwrap();
        let plans = [
            idle().hold(FORWARD, 20).watch(AT_TARGET, 2.0),
            idle(),
            idle().hold(IDLE, 33).hold(strafe, 15),
        ];
        let (end, ticks) = play(&sim, &state, &plans);
        let shots = shots(&ticks);
        // Each shot has drawn twice.
        let mut rng = state.rng;
        for _ in 0..2 * shots.len() {
            rng.unit();
        }
        assert_eq!(end.rng, rng);
        shots
    };
    let first = shots_with(1);
    assert!(first.len() > 3);
    assert_eq!(first, shots_with(1));
    // They depend on the seed, as the target moves.
    let other = shots_with(2);
    assert_eq!(first[0].0, other[0].0);
    assert_ne!(first, other);
}

#[test]
fn shots_miss_by_more_the_faster_the_target_moves() {
    let sim = sim_with(&[("bullet_speed", 400.0), ("player_health", 1000.0)]);
    // The most and the least degrees between the aim and the shots.
    let missed_by = |banked, frame: Frame| {
        let back = Frame {
            forward: -frame.forward,
            strafe: -frame.strafe,
            ..frame
        };
        let runs = (0..3).fold(idle(), |plan, _| plan.hold(frame, 10).hold(back, 10));
        let mut angles = Vec::new();
        for seed in 0..20 {
            let mut state = tough_duel();
            state.rng = Rng(seed);
            state.players[1].banked = banked;
            let plans = [idle().watch(AT_TARGET, 4.0), runs.clone()];
            for (_, tick) in play(&sim, &state, &plans).1.iter().enumerate().skip(12) {
                let (yaw, pitch) = tick.players[0].aim;
                let [yaw, pitch] = [yaw, pitch].map(|angle| (angle as f32 / 100.0).to_radians());
                let aim = [
                    -yaw.sin() * pitch.cos(),
                    pitch.sin(),
                    -yaw.cos() * pitch.cos(),
                ];
                for event in &tick.events {
                    if let EventKind::Shot { direction, .. } = event.kind {
                        angles.push(distance(direction, aim).to_degrees());
                    }
                }
            }
        }
        assert!(angles.len() > 100);
        angles.into_iter().fold(0.0, f32::max)
    };
    assert!(missed_by(0, IDLE) < 0.02);
    let walking = missed_by(0, RIGHT);
    assert!((1.3..1.52).contains(&walking), "{walking}");
    let running = missed_by(60, RIGHT);
    assert!((2.0..2.27).contains(&running), "{running}");
}

#[test]
fn no_shot_misses_a_target_that_stands_in_the_open() {
    let sim = sim_with(&[("player_health", 1000.0)]);
    let curve = Frame {
        strafe: 1,
        yaw_delta: 20,
        ..FORWARD
    };
    let mut fired = 0;
    for radius in [0.5, 2.25, 4.0] {
        for plan in [idle(), idle().hold(curve, 12), idle().hold(JUMP, 1)] {
            // In front, to the side of the view, and far away along the wall.
            for (target, yaw) in [
                ([-16.0, 0.0, 10.0], NORTH),
                ([-16.0, 0.0, 10.0], 3500),
                ([-12.0, 0.0, 9.0], NORTH),
                (TARGET, 500),
                ([-16.0, 0.0, -3.0], NORTH),
            ] {
                let mut state = match_of(&[player(SHOOTER, yaw), player(target, SOUTH)]);
                state.players[1].health = 1000;
                let [x, y, z] = target;
                let plans = [plan.clone().watch([x, y + 0.9, z], radius), idle()];
                let (end, ticks) = play(&sim, &state, &plans);
                let (shots, hits) = (shots(&ticks).len(), hits(&ticks).len());
                // The largest zone far away leaves the least time to shoot.
                assert!(shots > 3, "{radius} {target:?} {yaw}");
                assert_eq!(hits + end.bullets.len(), shots, "{radius} {target:?} {yaw}");
                assert_eq!(impacts(&ticks), []);
                fired += shots;
            }
        }
    }
    assert!(fired > 250, "{fired}");
}

/// Someone at the place of the shooter who looks right at the middle of the target, but
/// for `off` centidegrees to the left.
fn looking(off: i32) -> Player {
    Player {
        pitch: -286,
        ..player(SHOOTER, off)
    }
}

#[test]
fn a_zone_arms_by_its_size_and_distance_from_when_it_is_placed() {
    let sim = sim_with(&[("player_health", 1000.0)]);
    let at_once = quick_sim_of_the_tough();
    let tough = |shooter, target| {
        let mut state = match_of(&[shooter, player(target, SOUTH)]);
        state.players[1].health = 1000;
        state
    };
    let near = [-16.0, 0.0, 10.0];
    for (off, target, waited, radius, arming) in [
        // 6, 2.1 for the 14 m, and 0.6 for each degree from the middle to the edge: 2,
        // 9.1 and 15.9 of them.
        (0, TARGET, 0, 0.5, 9),
        (0, TARGET, 0, 2.25, 14),
        (0, TARGET, 0, 4.0, 18),
        // Closer it looks wider: 4.7 degrees.
        (0, near, 0, 0.5, 10),
        // It makes no difference when it is placed, nor where in the view.
        (0, TARGET, 30, 0.5, 9),
        (0, TARGET, 30, 4.0, 18),
        (4470, TARGET, 0, 0.5, 9),
    ] {
        let state = tough(looking(off), target);
        let anchor = [target[0], 0.9, target[2]];
        let plans = [idle().hold(IDLE, waited).watch(anchor, radius), idle()];
        let first_shot = |sim: &Sim| shot_ticks(&play(sim, &state, &plans).1).first().copied();
        let expected = Some(waited + arming);
        assert_eq!(first_shot(&sim), expected, "{off} {waited} {radius}");
        assert_eq!(first_shot(&at_once), Some(waited + 1));
        let told = sim.arming(&state.encode(), 0, &Zone { anchor, radius });
        assert_eq!(told.unwrap().ticks as usize, arming);
    }
    // Nor what the time before was spent on.
    let state = tough(looking(0), TARGET);
    let plans = [forward(10).watch(AT_TARGET, 0.5), idle()];
    assert_eq!(shot_ticks(&play(&sim, &state, &plans).1)[0], 10 + 9);
}

/// The ticks in which the first player aims elsewhere than along its view, which is when
/// there is a target in its zone.
fn aimed_ticks(ticks: &[Tick]) -> Vec<usize> {
    let has_target = |tick: &usize| {
        let point = ticks[*tick].players[0];
        point.aim != (point.yaw, point.pitch)
    };
    (0..ticks.len()).filter(has_target).collect()
}

/// Whether a zone is up, and whether it is live, tick by tick.
fn zones(ticks: &[Tick]) -> Vec<(bool, bool)> {
    let points = ticks.iter().map(|tick| tick.players[0]);
    points
        .map(|point| (point.zone_up, point.zone_live))
        .collect()
}

#[test]
fn nobody_fires_before_the_plan_places_a_zone() {
    let sim = quick_sim_of_the_tough();
    let state = tough_duel();
    let (_, ticks) = play(&sim, &state, &[forward(60), idle()]);
    assert!(shot_ticks(&ticks).is_empty());
    assert_eq!(zones(&ticks), [(false, false); 60]);

    let (end, ticks) = play(&sim, &state, &[forward(20).watch(AT_TARGET, 1.0), idle()]);
    assert_eq!(shot_ticks(&ticks)[..2], [21, 27]);
    let expected = [vec![(false, false); 20], vec![(true, true); 40]].concat();
    assert_eq!(zones(&ticks), expected);
    // It stands from then on.
    assert_near(ticks[20].players[0].pos, ticks[59].players[0].pos, 1e-3);
    // It is still up, and armed.
    let zone = Zone {
        anchor: AT_TARGET,
        radius: 1.0,
    };
    let (age, arm) = (1, 1);
    assert_eq!(end.players[0].watch, Some(Watch { zone, age, arm }));

    // With a zone there has to be a tick for it.
    let late = forward(60).watch(AT_TARGET, 1.0).encode();
    let state = state.encode();
    assert_eq!(
        sim.validate_plan(&state, 0, &late),
        Err(SimError::PlanNoTimeForZone)
    );
}

#[test]
fn a_zone_lasts_until_its_owner_does_something_or_drops_it() {
    // The target is not in the zone before it walks there in the second slice.
    let sim = sim_with(&[("player_health", 1000.0)]);
    let far = Player {
        health: 1000,
        ..player([-10.0, 0.0, 2.0], WEST)
    };
    let start = match_of(&[looking(0), far]);
    // Put up too late to arm in its slice: that takes 6 ticks, 2.4 for the width and 2.1
    // for the 14 m.
    let late = idle().hold(IDLE, 55).watch(AT_TARGET, 1.0);
    let (held, _) = play(&sim, &start, &[late.clone(), idle()]);
    let first_shot = |plan: Plan| {
        let (end, ticks) = play(&sim, &held, &[plan, forward(60)]);
        let comes = aimed_ticks(&ticks).first().copied();
        let shot = shot_ticks(&ticks).first().copied();
        (comes, shot, end.players[0].watch, zones(&ticks))
    };
    let age = |watch: Option<Watch>| watch.map(|watch| (watch.age, watch.arm));
    assert_eq!(age(held.players[0].watch), Some((5, 11)));
    // It needs no input, and waiting is none.
    let (comes, shot, watch, up) = first_shot(idle());
    assert_eq!(first_shot(idle().hold(IDLE, 60)).1, shot);
    assert_eq!(up, [(true, true); 60]);
    assert_eq!(age(watch), Some((11, 11)));
    // By then it is armed.
    assert!(comes.unwrap() > 6);
    assert_eq!(shot, comes);

    // It is gone from the first tick in which its owner does something, or drops it.
    let ten = || idle().hold(IDLE, 10);
    let acts = [FORWARD, JUMP, common::THROW, common::turn(1, 0)];
    let acts = acts.map(|frame| ten().hold(frame, 1));
    for plan in acts.into_iter().chain([ten().lower()]) {
        let (_, shot, watch, up) = first_shot(plan);
        let expected = [vec![(true, true); 10], vec![(false, false); 50]].concat();
        assert_eq!((shot, watch, up), (None, None, expected));
    }

    // Another one takes over without a gap.
    let other = [-16.0, 0.9, 3.0];
    let plan = idle().hold(IDLE, 10).watch(other, 2.0);
    let (.., watch, up) = first_shot(plan);
    assert_eq!(watch.unwrap().zone.anchor, other);
    assert_eq!(up, [(true, true); 60]);
    let (end, _) = play(
        &sim,
        &held,
        &[idle().hold(IDLE, 57).watch(other, 2.0), idle()],
    );
    // 6, 5.2 for the width and 2 for the 13 m, of which it needs only the last 3 ticks, as it
    // is right beside the first and wider by that much.
    assert_eq!(age(end.players[0].watch), Some((13, 13)));
}

#[test]
fn a_zone_can_be_put_into_the_sky() {
    // The shooter looks up over the walls. In front of the sky somebody is in the air.
    let sim = quick_sim_of_the_tough();
    let shooter = Player {
        pitch: 3000,
        ..player([0.0, 0.0, 5.0], NORTH)
    };
    let falling = Player {
        health: 1000,
        grounded: false,
        ..player([0.0, 1.6 + 5.0 - 0.9, 5.0 - 8.66], SOUTH)
    };
    let state = match_of(&[shooter, falling]);
    let sky = sim.aim(&state.encode(), 0, 0, 0).unwrap();
    let offset = [sky[0], sky[1] - 1.6, sky[2] - 5.0];
    assert!((length(offset) - 30.0).abs() < 1e-3, "{sky:?}");
    let plan = idle().watch(sky, 4.0);
    let preview = sim.preview(&state.encode(), 0, &plan.encode());
    assert!(preview.unwrap().zone_live);
    let (_, ticks) = play(&sim, &state, &[plan, idle()]);
    assert_eq!(shot_ticks(&ticks)[0], 1);
}

#[test]
fn the_trace_tells_how_far_the_zone_has_armed() {
    let progress = |ticks: &[Tick]| -> Vec<u8> {
        let points = ticks.iter().map(|tick| tick.players[0].arm_progress);
        points.collect()
    };
    let part = |ticks: usize| (255 * ticks / (ARMING + 1)) as u8;
    let mut expected = vec![0; 5];
    expected.extend((1..=ARMING).map(part));
    expected.resize(TICKS, 255);
    let watching = idle().hold(IDLE, 5).watch(AT_TARGET, 1.0);
    // Whether anybody is in it, or the weapon reloads, does not matter.
    let mut reloading = tough_duel();
    reloading.players[0].cooldown = 30;
    let mut alone = tough_duel();
    alone.players[1].health = 0;
    for state in [tough_duel(), reloading, alone] {
        let plans = [watching.clone(), idle()];
        let (_, ticks) = play(&slow_sim(), &state, &plans);
        assert_eq!(progress(&ticks), expected);
        assert!(ticks.iter().all(|tick| tick.players[1].arm_progress == 0));
    }
    // The ghost's does the same.
    let plan = watching.hold(IDLE, 55).encode();
    let preview = slow_sim().preview(&tough_duel().encode(), 0, &plan);
    let ticks = common::decode_trace(&preview.unwrap().trace);
    let ghost: Vec<u8> = ticks
        .iter()
        .map(|tick| tick.players[0].arm_progress)
        .collect();
    assert_eq!(ghost, expected);
}

#[test]
fn view_is_a_circle() {
    let eye = [0.0f32, 1.6, 0.0];
    let at = |yaw: f32, pitch: f32| {
        let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
        [
            eye[0] - 2.0 * yaw.sin() * pitch.cos(),
            eye[1] + 2.0 * pitch.sin(),
            eye[2] - 2.0 * yaw.cos() * pitch.cos(),
        ]
    };
    for (yaw, pitch, live) in [
        (0.0, 0.0, true),
        (44.9, 0.0, true),
        (45.1, 0.0, false),
        (-44.9, 0.0, true),
        (-45.1, 0.0, false),
        (0.0, 44.9, true),
        (0.0, 45.1, false),
        (180.0, 0.0, false),
        // Within 45 degrees each way, but acos(cos(40)^2) = 54 degrees off.
        (40.0, 40.0, false),
    ] {
        assert_eq!(
            is_live([0.0; 3], NORTH, 0, at(yaw, pitch)),
            live,
            "{yaw} {pitch}"
        );
    }
    // The view is what counts, not the direction of the body.
    assert!(is_live([0.0; 3], 4500, 4000, at(45.0, 60.0)));
    // Right at the eye there is no direction to look in.
    assert!(!is_live([0.0; 3], NORTH, 0, eye));
}

#[test]
fn level_blocks_a_zone_but_the_anchors_own_surface_does_not() {
    // Facing the pillar whose faces are at x = -9 and x = -7.
    let from = [-12.0, 0.0, 4.0];
    for (x, live) in [
        (-10.0, true),
        (-9.0, true),
        // Rounding may put an anchor slightly inside.
        (-8.995, true),
        (-8.95, false),
        (-7.0, false),
        (-4.0, false),
    ] {
        assert_eq!(is_live(from, EAST, 0, [x, 1.6, 4.0]), live, "{x}");
    }
    assert!(is_live([0.0; 3], NORTH, 0, [0.0, 0.0, -5.0]));
}

#[test]
fn whatever_is_under_the_crosshair_can_be_watched() {
    let sim = sim();
    let state = sim.initial_state(8, 0).unwrap();
    let mut points = 0;
    for player in 0..8 {
        for yaw in (0..36000).step_by(1500) {
            for pitch in (-4000..=1000).step_by(1000) {
                let point = sim.aim(&state, player, yaw, pitch).unwrap();
                points += 1;
                let mut turned = State::decode(&state).unwrap();
                turned.players[player as usize].turn(yaw, pitch);
                let plan = idle().watch(point, 0.5).encode();
                let preview = sim.preview(&turned.encode(), player, &plan).unwrap();
                assert!(preview.zone_live, "{player} {yaw} {pitch} {point:?}");
            }
        }
    }
    assert!(points > 1000);
}

#[test]
fn aim_finds_floor_walls_and_ramps() {
    let sim = sim();
    let state = sim.initial_state(3, 0).unwrap();
    let aim = |player, yaw, pitch| sim.aim(&state, player, yaw, pitch).unwrap();

    // 45 degrees down from 1.6 m up is 1.6 m ahead.
    assert_near(aim(0, 0, -4500), [-16.0, 0.0, 14.4], 1e-4);
    assert_near(aim(0, 9000, 0), [-20.0, 1.6, 16.0], 1e-4);
    assert_near(aim(0, -27000, 0), [-20.0, 1.6, 16.0], 1e-4);
    // The ramp starts at z = -4 and rises 3 m over 8 m.
    assert_near(aim(2, 0, 0), [-16.0, 1.6, -4.0 - 1.6 / 0.375], 0.01);
    // The arena has no ceiling, so that is 30 m away. Looking up stops at 89 degrees.
    let (up, ahead) = (
        30.0 * 89f32.to_radians().sin(),
        30.0 * 89f32.to_radians().cos(),
    );
    for pitch in [8900, i32::MAX] {
        assert_near(aim(0, 0, pitch), [-16.0, 1.6 + up, 16.0 - ahead], 1e-3);
    }

    assert_eq!(sim.aim(&state, 3, 0, 0), Err(SimError::BadPlayerIndex));
    assert_eq!(sim.aim(&state[1..], 0, 0, 0), Err(SimError::BadState));
}

/// Who gets shot at first, by the direction of the first shot.
fn first_shot(shooter: Player, zone: ([f32; 3], f32), targets: &[[f32; 3]]) -> Option<[f32; 3]> {
    let mut players = vec![shooter];
    players.extend(targets.iter().map(|pos| player(*pos, NORTH)));
    let mut plans = vec![idle(); players.len()];
    plans[0] = idle().watch(zone.0, zone.1);
    let (_, ticks) = play(&quick_sim(), &match_of(&players), &plans);
    shots(&ticks).first().map(|shot| shot.2)
}

#[test]
fn whoever_is_seen_through_the_ring_counts_however_far_away() {
    // The anchor is 6.04 m from the eye, right above a target there.
    let zone = ([-16.0, 0.9, 10.0], 1.0);
    let shooter = player(SHOOTER, NORTH);
    for z in [13.0, 9.2, 8.5, 2.0] {
        let shot = first_shot(shooter, zone, &[[-16.0, 0.0, z]]);
        assert!(shot.is_some(), "{z}");
    }
    // Beside the cone, but for an arm, and wholly.
    assert!(first_shot(shooter, zone, &[[-14.7, 0.0, 10.0]]).is_some());
    assert!(first_shot(shooter, zone, &[[-14.5, 0.0, 10.0]]).is_none());
}

#[test]
fn targets_behind_geometry_are_not_shot_at() {
    // The anchor is past the south side of a pillar at x = -9..-7, z = 3..5. The
    // cone, 38.7 degrees wide on each side, also covers what is straight ahead.
    let shooter = player([-12.0, 0.0, 4.0], EAST);
    let zone = ([-8.0, 1.6, 1.0], 4.0);
    assert!(is_live(shooter.pos, EAST, 0, zone.0));
    assert!(first_shot(shooter, zone, &[[-6.0, 0.0, 4.0]]).is_none());
    assert!(first_shot(shooter, zone, &[[-6.0, 0.0, 1.0]]).is_some());
}

#[test]
fn no_shots_without_a_live_zone() {
    let target = [TARGET];
    let behind = player(SHOOTER, SOUTH);
    assert!(first_shot(behind, (AT_TARGET, 4.0), &target).is_none());
    // The turn from west to north takes 15 ticks.
    let mut state = duel();
    state.players[0].yaw = WEST;
    let plans = [idle().turn(-9000, 0).watch(AT_TARGET, 1.0), idle()];
    let (_, ticks) = play(&quick_sim(), &state, &plans);
    let live_from = ticks.iter().position(|tick| tick.players[0].zone_live);
    assert_eq!(live_from, Some(15));
    assert_eq!(shot_ticks(&ticks)[0], 16);
}

#[test]
fn the_nearest_target_is_shot_at_and_the_lowest_index_of_equals() {
    let shooter = player([0.0; 3], NORTH);
    let zone = ([0.0, 0.9, -5.0], 4.0);
    let is_right = |targets| first_shot(shooter, zone, targets).unwrap()[0] > 0.0;
    assert!(is_right(&[[-1.0, 0.0, -6.0], [1.0, 0.0, -5.0]]));
    assert!(!is_right(&[[-1.0, 0.0, -5.0], [1.0, 0.0, -6.0]]));
    assert!(is_right(&[[1.0, 0.0, -5.0], [-1.0, 0.0, -5.0]]));
    assert!(!is_right(&[[-1.0, 0.0, -5.0], [1.0, 0.0, -5.0]]));
}

#[test]
fn a_wall_stops_a_bullet_before_the_player_behind_it() {
    let mut state = match_of(&[
        player([-12.0, 0.0, 4.0], EAST),
        player([-6.5, 0.0, 4.0], EAST),
    ]);
    state.bullets = vec![bullet(0, 0, [-12.0, 1.0, 4.0], [0.0, 1.0, 4.0])];
    let (end, ticks) = play(&sim(), &state, &[idle(), idle()]);
    assert_eq!(hits(&ticks), []);
    // 3 m away, reached at the end of the third tick or the start of the fourth.
    let struck = impacts(&ticks);
    assert_eq!(struck.len(), 1);
    assert!([2, 3].contains(&struck[0].0));
    assert_near(struck[0].1, [-9.0, 1.0, 4.0], 1e-3);
    assert_eq!(end.bullets, []);
}

#[test]
fn the_first_bullet_to_arrive_within_a_tick_scores_the_kill() {
    // A victim between two shooters, both bullets arriving on tick 0.
    let hits_from = |distances: [f32; 2]| {
        let mut state = match_of(&[
            Player {
                health: 25,
                ..player([0.0; 3], NORTH)
            },
            player([0.0, 0.0, 3.0], NORTH),
            player([0.0, 0.0, -3.0], NORTH),
        ]);
        let center = [0.0, 0.9, 0.0];
        state.bullets = vec![
            bullet(0, 1, [0.0, 0.9, distances[0]], center),
            bullet(1, 2, [0.0, 0.9, -distances[1]], center),
        ];
        let (end, ticks) = play(&sim(), &state, &vec![idle(); 3]);
        let frags = [end.players[1].frags, end.players[2].frags];
        assert_eq!(end.bullets, []);
        (hits(&ticks), frags)
    };
    // The nearer bullet kills; the other still ends in the body.
    let (order, frags) = hits_from([1.2, 1.0]);
    assert_eq!(order, [(0, 2, 0, true), (0, 1, 0, false)]);
    assert_eq!(frags, [0, 1]);
    // At equal distances it is the one fired first.
    let (order, frags) = hits_from([1.0, 1.0]);
    assert_eq!(order, [(0, 1, 0, true), (0, 2, 0, false)]);
    assert_eq!(frags, [1, 0]);
}

#[test]
fn bullets_that_leave_the_level_disappear() {
    let mut state = match_of(&[player([0.0; 3], NORTH)]);
    state.bullets = vec![bullet(0, 0, [0.0, 9.0, 0.0], [0.0, 10.0, 0.0])];
    let (end, ticks) = play(&sim(), &state, &[idle()]);
    // Players reach 1.8 + 0.9 m above the walls, which are 8 m high.
    let listed: Vec<_> = ticks[..3].iter().map(|tick| tick.bullets.len()).collect();
    assert_eq!(listed, [1, 0, 0]);
    assert_eq!(events(&ticks).count(), 0);
    assert_eq!(end.bullets, []);
}

#[test]
fn the_golden_combat_scenario_kills_and_respawns() {
    let sim = sim();
    let scenario = scenarios()
        .into_iter()
        .find(|scenario| scenario.name == "combat")
        .unwrap();
    let start = sim
        .initial_state(scenario.slices[0].len() as u32, scenario.seed)
        .unwrap();
    let mut state = State::decode(&start).unwrap();
    let (mut kills, mut killers, mut carried_over) = (0, vec![], 0);
    for plans in &scenario.slices {
        let (next, ticks) = play(&sim, &state, plans);
        for (_, owner, victim, killed) in hits(&ticks) {
            if killed {
                kills += 1;
                killers.push(owner);
                assert_eq!(next.players[usize::from(victim)].health, 100);
            }
        }
        carried_over += next.bullets.len();
        state = next;
    }
    killers.dedup();
    assert!(
        kills >= 2 && killers.len() >= 2 && carried_over > 0,
        "{kills} kills by {killers:?}, {carried_over} bullets carried over"
    );
}

/// Yaw and pitch from the eye of someone at `from` to the point `to`, in centidegrees.
fn angles(from: [f32; 3], to: [f32; 3]) -> (f32, f32) {
    let [x, y, z] = [to[0] - from[0], to[1] - from[1] - 1.6, to[2] - from[2]];
    let yaw = (-x).atan2(-z).to_degrees() * 100.0;
    let pitch = y.atan2(x.hypot(z)).to_degrees() * 100.0;
    (yaw.rem_euclid(36000.0), pitch)
}

#[track_caller]
fn assert_aims((yaw, pitch): (i32, i32), expected: (f32, f32)) {
    let off = (yaw as f32 - expected.0).hypot(pitch as f32 - expected.1);
    assert!(off < 3.0, "{yaw} {pitch} is not {expected:?}");
}

#[test]
fn the_aim_is_on_the_target_while_there_is_one_and_the_view_otherwise() {
    // The shooter looks 30 degrees past the target. That one dies, or not.
    for (health, last_shown) in [(1000, None), (25, Some(20))] {
        let mut state = duel();
        state.players[0].yaw = 3000;
        state.players[0].pitch = 500;
        state.players[1].health = health;
        let plans = [idle().watch(AT_TARGET, 1.0), idle()];
        let (_, ticks) = play(&quick_sim_of_the_tough(), &state, &plans);
        let expected = angles(SHOOTER, AT_TARGET);
        let mut aimed = 0;
        for tick in &ticks {
            let [shooter, target] = tick.players[..] else {
                panic!("{tick:?}");
            };
            // The one that is shot has no zone.
            assert_eq!(target.aim, (target.yaw, target.pitch));
            if shooter.aim != (shooter.yaw, shooter.pitch) {
                assert!(shooter.zone_live);
                // Also between two shots.
                assert_aims(shooter.aim, expected);
                aimed += 1;
            }
        }
        // The view stays as planned, whatever the aim does.
        let views = |tick: usize| (ticks[tick].players[0].yaw, ticks[tick].players[0].pitch);
        assert_eq!([views(0), views(59)], [(3000, 500); 2]);
        let live = ticks.iter().filter(|tick| tick.players[0].zone_live);
        match last_shown {
            None => assert_eq!(aimed, live.count()),
            Some(most) => assert!((5..most).contains(&aimed), "{aimed}"),
        }
    }
}

#[test]
fn the_aim_leads_a_target_that_moves_and_shots_go_there() {
    let mut state = duel();
    state.players[1].yaw = EAST;
    state.players[1].health = 1000;
    let plans = [idle().watch(AT_TARGET, 4.0), forward(20)];
    let (_, ticks) = play(&quick_sim_of_the_tough(), &state, &plans);
    let mut shots = 0;
    for tick in &ticks[1..15] {
        let pos = tick.players[1].pos;
        let center = [pos[0], pos[1] + 0.9, pos[2]];
        // At 7 m/s for as long as a bullet of 60 m/s takes to get there.
        let away = [0, 1, 2].map(|axis| center[axis] - [-16.0, 1.6, 16.0][axis]);
        let lead = 7.0 * length(away) / 60.0;
        let expected = angles(SHOOTER, [center[0] + lead, center[1], center[2]]);
        let aim = tick.players[0].aim;
        assert_aims(aim, expected);
        for event in &tick.events {
            if let EventKind::Shot { direction, .. } = event.kind {
                let [x, y, z] = [0, 1, 2].map(|axis| SHOOTER[axis] + direction[axis]);
                assert_aims(aim, angles(SHOOTER, [x, y + 1.6, z]));
                shots += 1;
            }
        }
    }
    assert_eq!(shots, 3);
}

/// Zones that all take [`ARMING`] ticks to arm, at players who survive the shots.
fn slow_sim() -> Sim {
    slow_sim_with(&[])
}

fn slow_sim_with(constants: &[(&str, f64)]) -> Sim {
    let slow = [("aim_base_ticks", ARMING as f64), ("player_health", 1000.0)];
    sim_with(&[&AT_ONCE[..], &slow, constants].concat())
}

/// A [`duel`] whose target survives everything.
fn tough_duel() -> State {
    let mut state = duel();
    state.players[1].health = 1000;
    state
}

#[test]
fn a_zone_that_is_not_armed_aims_but_does_not_fire() {
    let plans = [idle().watch(AT_TARGET, 1.0), idle()];
    let (_, ticks) = play(&slow_sim(), &tough_duel(), &plans);
    assert_eq!(shot_ticks(&ticks)[..3], [ARMING, ARMING + 6, ARMING + 12]);
    let expected = angles(SHOOTER, AT_TARGET);
    for tick in &ticks {
        assert_aims(tick.players[0].aim, expected);
    }
    for (arming, first) in [(0, 1), (1, 1), (40, 40)] {
        let sim = slow_sim_with(&[("aim_base_ticks", f64::from(arming))]);
        let (_, ticks) = play(&sim, &tough_duel(), &plans);
        assert_eq!(shot_ticks(&ticks)[0], first);
    }
}

#[test]
fn an_armed_zone_fires_in_the_first_tick_with_a_target() {
    // One comes into the zone, leaves it, and comes back.
    let left = Frame { strafe: -1, ..IDLE };
    let mut state = tough_duel();
    state.players[1].pos = [-13.0, 0.0, 2.0];
    // It looks the other way, so its right is in the west.
    let crosses = idle().hold(RIGHT, 40).hold(left, 20);
    let plans = [idle().watch(AT_TARGET, 0.5), crosses];
    let (_, ticks) = play(&slow_sim(), &state, &plans);
    let aimed = aimed_ticks(&ticks);
    let shots = shot_ticks(&ticks);
    assert!(aimed[0] > ARMING, "{aimed:?}");
    assert_eq!(shots[0], aimed[0]);
    // As it comes back the weapon has long reloaded.
    let gap = aimed.windows(2).find(|pair| pair[1] > pair[0] + 6);
    let back = gap.expect("it leaves in between")[1];
    assert!(shots.contains(&back), "{back} {shots:?}");

    // Another target is shot at without a pause. Whoever is nearer is the target, and the
    // second one comes closer than the first.
    let mut state = tough_duel();
    let beside = Player {
        health: 1000,
        ..player([-17.0, 0.0, 1.0], SOUTH)
    };
    state.players.push(beside);
    let walk = idle().hold(IDLE, 25).hold(FORWARD, 20);
    let plans = [idle().watch(AT_TARGET, 4.0), idle(), walk];
    let (_, ticks) = play(&slow_sim(), &state, &plans);
    let west = |tick: usize| ticks[tick].players[0].aim.0 > 200;
    assert!((26..45).any(west));
    let expected: Vec<usize> = (ARMING..TICKS).step_by(6).collect();
    assert_eq!(shot_ticks(&ticks), expected);
}

#[test]
fn arming_goes_on_over_a_slice_boundary() {
    // The same in slices of one tick, with the state encoded after each.
    let sim = slow_sim();
    let watching = [idle().watch(AT_TARGET, 1.0), idle()];
    let (_, expected) = play(&sim, &tough_duel(), &watching);
    let one_tick = slow_sim_with(&[("action_seconds", 1.0 / 60.0)]);
    let mut state = tough_duel();
    for (tick, expected) in expected.iter().enumerate() {
        // It is held after the first.
        let plan = if tick == 0 {
            watching[0].clone()
        } else {
            idle()
        };
        let (next, ticks) = play(&one_tick, &state, &[plan, idle()]);
        assert_eq!(ticks[0].events, expected.events);
        let progress = [&ticks[0], expected].map(|tick| tick.players[0].arm_progress);
        assert_eq!(progress[0], progress[1]);
        state = next;
    }

    // Ten ticks are left for one that was placed in the slice before.
    let mut state = tough_duel();
    let zone = Zone {
        anchor: AT_TARGET,
        radius: 1.0,
    };
    state.players[0].watch = Some(Watch {
        zone,
        age: 5,
        arm: ARMING as u16,
    });
    let first_shot = |plan| shot_ticks(&play(&sim, &state, &[plan, idle()]).1)[0];
    assert_eq!(first_shot(idle()), 10);
    // Another one at the same place lacks as much.
    assert_eq!(first_shot(watching[0].clone()), 10);
}

#[test]
fn a_zone_next_to_the_one_that_is_up_arms_sooner() {
    let sim = slow_sim();
    // How long the second zone takes, from the first one `degrees` beside it.
    let first_shot = |degrees: f32, waited, second: Plan| {
        let across = 14f32.hypot(0.7) * degrees.to_radians().tan();
        let beside = [AT_TARGET[0] - across, AT_TARGET[1], AT_TARGET[2]];
        // It looks at nobody.
        let first = idle().hold(IDLE, TICKS - waited).watch(beside, 0.5);
        let (held, ticks) = play(&sim, &tough_duel(), &[first, idle()]);
        assert_eq!(shot_ticks(&ticks).len(), 0);
        let (_, ticks) = play(&sim, &held, &[second, idle()]);
        shot_ticks(&ticks)[0]
    };
    let again = || idle().watch(AT_TARGET, 0.5);
    // 12 of 30 degrees, of 15 ticks.
    assert_eq!(first_shot(12.0, 20, again()), 6);
    assert_eq!(first_shot(20.0, 20, again()), 10);
    assert_eq!(first_shot(40.0, 20, again()), ARMING);
    // The first one still lacks 5 ticks.
    assert_eq!(first_shot(12.0, 10, again()), 11);
    // It may wait before that, and turn, which costs the ticks of the turn and no more.
    let turned = || idle().hold(IDLE, 3).turn(1200, 0).hold(IDLE, 2);
    let at_target = |plan: Plan| plan.watch(AT_TARGET, 0.5);
    assert_eq!(first_shot(12.0, 20, at_target(turned())), 7 + 6);
    // The first one goes on with arming until the turn takes it down, and then lacks 2 ticks.
    assert_eq!(first_shot(12.0, 10, at_target(turned())), 7 + 8);
    // Whoever walks, jumps, or throws starts anew, before the turn or after it.
    for frame in [RIGHT, JUMP, common::THROW] {
        for plan in [idle().hold(frame, 1).turn(600, 0), turned().hold(frame, 1)] {
            let ticks = plan.frames.len();
            let shot = first_shot(12.0, 20, at_target(plan));
            assert_eq!(shot, ticks + ARMING, "{frame:?}");
        }
    }
}

#[test]
fn to_turn_and_place_again_is_quicker_than_to_place_from_nothing() {
    // As in the game, but for shots that do not kill.
    let sim = sim_with(&[
        ("turn_rate_deg_per_s", 720.0),
        ("aim_base_ticks", 3.0),
        ("aim_zone_radius_ticks", 6.0),
        ("player_health", 1000.0),
    ]);
    // It looks at a place 10 degrees beside the target.
    let across = 14f32.hypot(0.7) * 10f32.to_radians().tan();
    let beside = [AT_TARGET[0] - across, AT_TARGET[1], AT_TARGET[2]];
    let mut start = tough_duel();
    start.players[0].yaw = 1000;
    // That is one tick to turn.
    let turn = idle().hold(common::turn(-1000, 0), 1);
    let again = turn.clone().watch(AT_TARGET, 1.0);
    let first_shot = |first: Plan| {
        let (held, _) = play(&sim, &start, &[first, idle()]);
        let (_, ticks) = play(&sim, &held, &[again.clone(), idle()]);
        let shot = shot_ticks(&ticks)[0];
        // A host is told the same from the state before the turn and after it.
        let held = held.encode();
        let turned = sim.preview(&held, 0, &turn.encode()).unwrap().state;
        for state in [held, turned] {
            let told = sim.arming(&state, 0, &again.zone().unwrap()).unwrap();
            assert_eq!((1 + told.ticks as usize, told.full), (shot, 6));
        }
        shot
    };
    // 3, 1.2 for the width and 2.1 for the distance, of which it takes a third after the turn.
    assert_eq!(first_shot(idle().watch(beside, 1.0)), 1 + 2);
    assert_eq!(first_shot(idle()), 1 + 6);
}

#[test]
fn a_zone_that_was_turned_away_from_is_down_and_forgotten_with_the_slice() {
    let sim = slow_sim();
    let watching = [idle().watch(AT_TARGET, 0.5), idle()];
    let (held, _) = play(&sim, &tough_duel(), &watching);
    let watch = held.players[0].watch;
    let ghost = |state: &State, plan: Plan| {
        let preview = sim.preview(&state.encode(), 0, &plan.encode()).unwrap();
        assert!(!preview.zone_live);
        State::decode(&preview.state).unwrap()
    };
    let turn = |ticks| idle().hold(common::turn(1, 0), ticks);
    let turned = ghost(&held, turn(1).hold(IDLE, 3));
    let own = turned.players[0];
    assert_eq!((own.watch, own.lowered), (None, watch));
    // Through several parts of a plan.
    let further = ghost(&turned, turn(2));
    assert_eq!(further.players[0].lowered, watch);
    let acts = [FORWARD, JUMP, common::THROW].map(|frame| idle().hold(frame, 1));
    for plan in acts.into_iter().chain([idle().lower()]) {
        assert_eq!(ghost(&further, plan).players[0].lowered, None);
    }
    // It fires at nobody, and the time without it is banked.
    let mut held = held;
    held.bullets.clear();
    let (end, ticks) = play(&sim, &held, &[turn(1), idle()]);
    assert_eq!(shot_ticks(&ticks).len(), 0);
    assert_eq!(zones(&ticks), [(false, false); TICKS]);
    let own = end.players[0];
    assert_eq!((own.watch, own.lowered, own.banked), (None, None, 59));
}
