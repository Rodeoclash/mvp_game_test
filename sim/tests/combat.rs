//! Zones, shots, bullets, damage and respawn on `arena01` with the fixture
//! constants: 60 ticks per slice, bullets of 60 m/s, so 1 m per tick, a shot
//! every 6 ticks, and 4 hits to kill. A player's centre is 0.9 m and the eye
//! 1.6 m above the feet.

mod common;

use common::{
    EAST, FORWARD, IDLE, JUMP, NORTH, Plan, RIGHT, SOUTH, TICKS, Tick, WEST, bullet, forward, idle,
    length, match_of, play, player, scenarios, sim, sim_with,
};
use fps_sim::plan::{Frame, Zone};
use fps_sim::state::{Bullet, Focus, Player, State, Watch};
use fps_sim::trace::{Event, EventKind};
use fps_sim::{Sim, SimError};

/// Constants under which every zone fires as soon as it can, one tick after there is a
/// target.
const AT_ONCE: [(&str, f64); 6] = [
    ("aim_base_ticks", 0.0),
    ("aim_zone_radius_ticks", 0.0),
    ("aim_off_centre_ticks", 0.0),
    ("aim_distance_ticks", 0.0),
    ("aim_self_speed_ticks", 0.0),
    ("aim_commit_ticks", 0.0),
];
/// Ticks that every zone of [`slow_sim`] takes to aim.
const AIMING: usize = 15;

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
            idle().hold(strafe, 5),
        ];
        let (end, ticks) = play(&sim, &state, &plans);
        // Nothing draws from the generator.
        assert_eq!(end.rng, state.rng);
        shots(&ticks)
    };
    let first = shots_with(1);
    assert!(first.len() > 3);
    assert_eq!(first, shots_with(1));
    // Whatever the seed.
    assert_eq!(first, shots_with(2));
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
fn time_given_to_a_zone_buys_aim_and_everything_that_is_hard_costs_some() {
    let sim = sim_with(&[("player_health", 1000.0)]);
    let at_once = quick_sim_of_the_tough();
    for (off, waited, radius, aiming) in [
        // 14, and 4 for the 14 m, less 12 for the whole slice.
        (0, 0, 0.5, 6),
        (0, 15, 0.5, 9),
        (0, 30, 0.5, 12),
        (0, 40, 0.5, 14),
        // 6 and 12 more.
        (0, 0, 2.25, 12),
        (0, 0, 4.0, 18),
        // 2 and 4 more.
        (2250, 0, 0.5, 8),
        (4470, 0, 0.5, 10),
        (4470, 30, 4.0, 28),
    ] {
        let mut state = match_of(&[looking(off), player(TARGET, SOUTH)]);
        state.players[1].health = 1000;
        let plans = [idle().hold(IDLE, waited).watch(AT_TARGET, radius), idle()];
        let first_shot = |sim: &Sim| shot_ticks(&play(sim, &state, &plans).1).first().copied();
        let expected = Some(waited + aiming);
        assert_eq!(first_shot(&sim), expected, "{off} {waited} {radius}");
        assert_eq!(first_shot(&at_once), Some(waited + 1));
        let zone = Zone {
            anchor: AT_TARGET,
            radius,
        };
        let told = sim.aim_ticks(&state.encode(), 0, waited as u32, &zone);
        let told = told.unwrap();
        assert!(off > 0 || told.now as usize == aiming, "{told:?}");
    }
    // It makes no difference what the time before was spent on.
    let mut state = match_of(&[looking(0), player(TARGET, SOUTH)]);
    state.players[1].health = 1000;
    let first_shot = |sim: &Sim, state: &State, plan: Plan| {
        let (_, ticks) = play(sim, state, &[plan, idle()]);
        shot_ticks(&ticks)[0]
    };
    let plan = forward(10).watch(AT_TARGET, 0.5);
    assert_eq!(first_shot(&sim, &state, plan), 10 + 8);

    // Whoever walks takes 3 more at half the speed. Those who stop have aimed all along.
    let walk = |ticks| idle().watch(AT_TARGET, 0.5).hold(FORWARD, ticks);
    assert_eq!(first_shot(&sim, &state, walk(60)), 9);
    assert_eq!(first_shot(&sim, &state, walk(7)), 7);
    // 6 for as fast as without a zone, and 9 for a burst.
    let unslowed = sim_with(&[("player_health", 1000.0), ("watch_move_factor", 1.0)]);
    assert_eq!(first_shot(&unslowed, &state, walk(60)), 12);
    state.players[0].banked = 60;
    // By then it is 2 m nearer, which takes 1 off.
    assert_eq!(first_shot(&unslowed, &state, walk(60)), 14);

    // Farther away it takes longer: 3 for every 10 m.
    state.players[0].banked = 0;
    state.players[1].pos = [-16.0, 0.0, 10.0];
    let near = idle().watch([-16.0, 0.9, 10.0], 0.5);
    let near = first_shot(&sim, &state, near);
    assert!((4..=5).contains(&near), "{near}");
}

#[test]
fn whoever_walks_with_a_zone_up_fires() {
    let sim = quick_sim_of_the_tough();
    // Sideways and towards the target, for a whole slice.
    for frame in [FORWARD, RIGHT] {
        let plan = idle().watch(AT_TARGET, 4.0).hold(frame, 60);
        let (end, ticks) = play(&sim, &tough_duel(), &[plan, idle()]);
        assert_eq!(shot_ticks(&ticks), [1, 7, 13, 19, 25, 31, 37, 43, 49, 55]);
        assert!(hits(&ticks).len() >= 7);
        assert_eq!(impacts(&ticks), []);
        let start = Vec::from(SHOOTER);
        let walked = [0, 1, 2].map(|axis| end.players[0].pos[axis] - start[axis]);
        assert!((length(walked) - 3.5).abs() < 0.03, "{walked:?}");
        // From the eye where it is then.
        for (tick, event) in events(&ticks) {
            if matches!(event.kind, EventKind::Shot { .. }) {
                let [x, y, z] = ticks[tick].players[0].pos;
                assert_near(event.point, [x, y + 1.6, z], 1e-3);
            }
        }
    }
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
    // It is still up, and has the whole of the next slice.
    let zone = Zone {
        anchor: AT_TARGET,
        radius: 1.0,
    };
    let dedicated = 60;
    assert_eq!(end.players[0].watch, Some(Watch { zone, dedicated }));

    // With a zone there has to be a tick for it.
    let late = forward(60).watch(AT_TARGET, 1.0).encode();
    let state = state.encode();
    assert_eq!(
        sim.validate_plan(&state, 0, &late),
        Err(SimError::PlanNoTimeForZone)
    );
}

#[test]
fn a_zone_lasts_until_its_owner_drops_it_whatever_else_it_does() {
    // The target is not in the zone before it walks there in the second slice.
    let sim = sim_with(&[("player_health", 1000.0)]);
    let far = Player {
        health: 1000,
        ..player([-10.0, 0.0, 2.0], WEST)
    };
    let start = match_of(&[looking(0), far]);
    // Put up late, so with hardly any time given to it.
    let late = idle().hold(IDLE, 55).watch(AT_TARGET, 1.0);
    let (held, _) = play(&sim, &start, &[late.clone(), idle()]);
    let first_shot = |plan: Plan| {
        let (end, ticks) = play(&sim, &held, &[plan, forward(60)]);
        let comes = ticks
            .iter()
            .position(|tick| tick.players[0].aim_progress > 0);
        let shot = shot_ticks(&ticks).first().copied();
        (comes, shot, end.players[0].watch, zones(&ticks))
    };
    // It needs no input, and waiting is none.
    let (comes, shot, watch, up) = first_shot(idle());
    assert_eq!(first_shot(idle().hold(IDLE, 60)).1, shot);
    assert_eq!(up, [(true, true); 60]);
    assert_eq!((held.players[0].watch, watch), (watch, watch));
    // By then it has the whole slice: 14, 2 for the size and 4 for the 14 m, less 12.
    let comes = comes.unwrap();
    assert!((comes + 8..=comes + 9).contains(&shot.unwrap()));

    // It stays whatever its owner does, and is gone from the tick in which that drops it.
    for frame in [FORWARD, JUMP, common::THROW, common::turn(1, 0)] {
        let (.., kept, up) = first_shot(idle().hold(IDLE, 10).hold(frame, 1));
        assert_eq!((kept, up), (watch, vec![(true, true); 60]));
    }
    let (_, shot, watch, up) = first_shot(idle().hold(IDLE, 10).lower().hold(FORWARD, 1));
    let expected = [vec![(true, true); 10], vec![(false, false); 50]].concat();
    assert_eq!((shot, watch, up), (None, None, expected));

    // Another one takes over without a gap, and has what is left.
    let other = [-16.0, 0.9, 3.0];
    let plan = idle().hold(IDLE, 10).watch(other, 2.0);
    let (.., watch, up) = first_shot(plan);
    assert_eq!(watch.unwrap().zone.anchor, other);
    assert_eq!(up, [(true, true); 60]);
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
fn the_trace_tells_how_far_the_aim_is() {
    let progress = |ticks: &[Tick]| -> Vec<u8> {
        let points = ticks.iter().map(|tick| tick.players[0].aim_progress);
        points.collect()
    };
    let part = |ticks: usize| (255 * ticks / (AIMING + 1)) as u8;
    let watching = [idle().watch(AT_TARGET, 1.0), idle()];
    let (_, ticks) = play(&slow_sim(), &tough_duel(), &watching);
    let shown = progress(&ticks);
    let expected: Vec<u8> = (1..=AIMING).map(part).collect();
    assert_eq!(shown[..AIMING], expected);
    assert!(shown[AIMING..].iter().all(|progress| *progress == 255));
    // Nobody else aims, and neither does a ghost.
    assert!(ticks.iter().all(|tick| tick.players[1].aim_progress == 0));

    // It starts again with another target.
    let mut state = tough_duel();
    let beside = Player {
        health: 1000,
        ..player([-17.0, 0.0, 1.0], SOUTH)
    };
    state.players.push(beside);
    let walk = idle().hold(IDLE, 25).hold(FORWARD, 20);
    let plans = [idle().watch(AT_TARGET, 2.25), idle(), walk];
    let shown = progress(&play(&slow_sim(), &state, &plans).1);
    let changed = shown.iter().rposition(|progress| *progress == part(1));
    let changed = changed.unwrap();
    assert!(changed > 25, "{shown:?}");
    assert_eq!(shown[changed - 1], 255);
    assert_eq!(shown[changed + 1], part(2));

    // While the weapon reloads, it is not full before the shot.
    let mut state = tough_duel();
    state.players[0].cooldown = 30;
    let (_, ticks) = play(&slow_sim(), &state, &watching);
    let first = shot_ticks(&ticks)[0];
    assert_eq!(first, 29);
    let shown = progress(&ticks);
    assert_eq!(shown[AIMING..first], [254].repeat(first - AIMING));
    assert_eq!(shown[first], 255);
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
fn targets_just_past_the_anchor_count_but_no_farther() {
    // The anchor is 6.04 m from the eye and the zone goes 1 m farther.
    let zone = ([-16.0, 0.9, 10.0], 1.0);
    let shooter = player(SHOOTER, NORTH);
    // Centres 6.84 and 7.53 m from the eye.
    assert!(first_shot(shooter, zone, &[[-16.0, 0.0, 9.2]]).is_some());
    assert!(first_shot(shooter, zone, &[[-16.0, 0.0, 8.5]]).is_none());
    // And beside the cone.
    assert!(first_shot(shooter, zone, &[[-14.8, 0.0, 10.0]]).is_none());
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

/// Constants under which all zones take the same time to aim, at players who survive the
/// shots.
const SLOW: [(&str, f64); 7] = [
    ("aim_base_ticks", AIMING as f64),
    ("aim_zone_radius_ticks", 0.0),
    ("aim_off_centre_ticks", 0.0),
    ("aim_distance_ticks", 0.0),
    ("aim_self_speed_ticks", 0.0),
    ("aim_commit_ticks", 0.0),
    ("player_health", 1000.0),
];

fn slow_sim() -> Sim {
    sim_with(&SLOW)
}

/// A [`duel`] whose target survives everything.
fn tough_duel() -> State {
    let mut state = duel();
    state.players[1].health = 1000;
    state
}

#[test]
fn a_zone_waits_before_it_fires_but_aims_at_once() {
    let plans = [idle().watch(AT_TARGET, 1.0), idle()];
    let (end, ticks) = play(&slow_sim(), &tough_duel(), &plans);
    assert_eq!(shot_ticks(&ticks)[..3], [AIMING, AIMING + 6, AIMING + 12]);
    let expected = angles(SHOOTER, AT_TARGET);
    for tick in &ticks {
        assert_aims(tick.players[0].aim, expected);
    }
    // It stops counting with the first shot.
    let focus = Focus {
        target: 1,
        ticks: AIMING as u16,
        has_fired: true,
    };
    assert_eq!(
        [end.players[0].focus, end.players[1].focus],
        [Some(focus), None]
    );
    for (reaction, first) in [(0, 1), (1, 1), (40, 40)] {
        let sim = sim_with(&[&SLOW[1..], &[("aim_base_ticks", f64::from(reaction))]].concat());
        let (_, ticks) = play(&sim, &tough_duel(), &plans);
        assert_eq!(shot_ticks(&ticks)[0], first);
    }
}

#[test]
fn a_tick_without_a_target_starts_the_wait_again() {
    // The target steps out of the zone and back.
    let left = Frame { strafe: -1, ..IDLE };
    let aside = idle().hold(RIGHT, 12).hold(left, 12);
    let plans = [idle().watch(AT_TARGET, 0.5), aside];
    let (_, ticks) = play(&slow_sim(), &tough_duel(), &plans);
    let has_target = ticks.iter().map(|tick| tick.players[0].aim_progress > 0);
    let has_target: Vec<_> = has_target.collect();
    let gone = has_target.iter().position(|has_target| !has_target);
    let gone = gone.unwrap();
    let back = has_target[gone..].iter().position(|has_target| *has_target);
    let back = gone + back.unwrap();
    assert!((1..AIMING).contains(&gone), "{gone}");
    assert_eq!(shot_ticks(&ticks)[0], back + AIMING);
}

#[test]
fn another_target_starts_the_wait_again() {
    // Whoever is nearer is the target. The second one comes closer than the first.
    let mut state = tough_duel();
    let beside = Player {
        health: 1000,
        ..player([-17.0, 0.0, 1.0], SOUTH)
    };
    state.players.push(beside);
    let plans = [idle().watch(AT_TARGET, 4.0), idle(), forward(20)];
    let (_, ticks) = play(&slow_sim(), &state, &plans);
    let west = |tick: usize| ticks[tick].players[0].aim.0 > 200;
    let changed = (0..TICKS).find(|tick| west(*tick)).unwrap();
    assert!((3..AIMING).contains(&changed), "{changed}");
    assert_eq!(shot_ticks(&ticks)[0], changed + AIMING);
}

#[test]
fn the_wait_goes_on_over_a_slice_boundary() {
    // The same in slices of one tick, with the state encoded after each.
    let sim = slow_sim();
    let watching = [idle().watch(AT_TARGET, 1.0), idle()];
    let (_, expected) = play(&sim, &tough_duel(), &watching);
    let one_tick = sim_with(&[&SLOW[..], &[("action_seconds", 1.0 / 60.0)]].concat());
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
        let progress = [&ticks[0], expected].map(|tick| tick.players[0].aim_progress);
        assert_eq!(progress[0], progress[1]);
        state = next;
    }

    // Ten ticks are left of a wait that began in the slice before.
    let mut state = tough_duel();
    state.players[0].focus = Some(Focus {
        target: 1,
        ticks: 5,
        has_fired: false,
    });
    let zone = Zone {
        anchor: AT_TARGET,
        radius: 1.0,
    };
    state.players[0].watch = Some(Watch {
        zone,
        dedicated: 60,
    });
    let first_shot = |plan| shot_ticks(&play(&sim, &state, &[plan, idle()]).1)[0];
    assert_eq!(first_shot(idle()), 10);
    // With another zone it starts again, also with one at the same place.
    assert_eq!(first_shot(watching[0].clone()), AIMING);
}

#[test]
fn whoever_respawns_is_a_new_target() {
    // Player 1 dies in the last tick. Its zone's owner has had it for long enough.
    let mut state = duel();
    let focus = Some(Focus {
        target: 1,
        ticks: 15,
        has_fired: true,
    });
    state.players[0].focus = focus;
    state.players[0].cooldown = 100;
    state.players[1].health = 25;
    state.players[1].focus = Some(Focus {
        target: 0,
        ticks: 3,
        has_fired: false,
    });
    // The bullet has 10 cm to go to its body, and takes 59.5 ticks for them.
    state.bullets = vec![Bullet {
        id: 0,
        pos: [-16.0, 0.9, 2.5],
        vel: [0.0, 0.0, -0.1 * 60.0 / 59.5],
        owner: 0,
    }];
    let (end, ticks) = play(&sim(), &state, &[idle().watch(AT_TARGET, 1.0), idle()]);
    assert_eq!(hits(&ticks), [(59, 0, 1, true)]);
    assert_eq!([end.players[0].focus, end.players[1].focus], [None, None]);
}
