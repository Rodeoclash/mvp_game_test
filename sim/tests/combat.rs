//! Zones, shots, bullets, damage and respawn on `arena01` with the fixture
//! constants: 60 ticks per slice, bullets of 60 m/s, so 1 m per tick, a shot
//! every 6 ticks, and 4 hits to kill. A player's centre is 0.9 m and the eye
//! 1.6 m above the feet.

mod common;

use common::{
    EAST, FORWARD, IDLE, JUMP, NORTH, Plan, RIGHT, SOUTH, TICKS, Tick, WEST, bullet, decode_trace,
    forward, idle, length, match_of, play, player, scenarios, sim, sim_with,
};
use fps_sim::plan::{Frame, Zone};
use fps_sim::state::{Bullet, Focus, Player, State, Watch};
use fps_sim::trace::{Event, EventKind};
use fps_sim::{Sim, SimError};

/// Constants under which a zone fires as soon as there is a target, and does not slow
/// anyone.
const AT_ONCE: [(&str, f64); 5] = [
    ("watch_move_factor", 1.0),
    ("aim_base_ticks", 0.0),
    ("aim_zone_radius_ticks", 0.0),
    ("aim_self_speed_ticks", 0.0),
    ("aim_off_centre_ticks", 0.0),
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

    // One shot every 6 ticks until the target dies on tick 32.
    let fired = shots(&ticks);
    assert_eq!(shot_ticks(&ticks), [0, 6, 12, 18, 24, 30]);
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
            (14, 0, 1, false),
            (20, 0, 1, false),
            (26, 0, 1, false),
            (32, 0, 1, true),
        ]
    );
    let health: Vec<_> = [13, 14, 20, 26, 31, 32, 59]
        .iter()
        .map(|tick| ticks[*tick].players[1].health)
        .collect();
    assert_eq!(health, [100, 75, 50, 25, 25, 0, 0]);
    assert!(ticks[31].players[1].alive && !ticks[32].players[1].alive);

    // The last two bullets pass over where it died. 20 m from the shooter they
    // are 0.6 m high at the foot of the ramp. It rises 0.375 and they fall 0.05
    // per metre: they meet 0.6 / 0.425 = 1.41 m later, after 21.4 m.
    let struck = impacts(&ticks);
    assert_eq!(struck.iter().map(|hit| hit.0).collect::<Vec<_>>(), [46, 52]);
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
    for (tick, travelled) in [(0, 0.0), (1, 1.0), (5, 5.0)] {
        let [first] = ticks[tick].bullets[..] else {
            panic!("{:?}", ticks[tick].bullets);
        };
        assert_eq!((first.id, first.owner), (0, 0));
        let offset = [0, 1, 2].map(|axis| first.pos[axis] - eye[axis]);
        assert!((length(offset) - travelled).abs() < 1e-3);
    }
}

#[test]
fn the_dead_stop_moving_and_firing_but_their_bullets_fly_on() {
    let mut state = duel();
    state.players[0].health = 1000;
    state.players[1].health = 25;
    // Player 1 looks south, so its left is towards positive x.
    let strafe = Frame { strafe: -1, ..IDLE };
    let plans = [
        idle().watch([-12.5, 0.9, 2.0], 4.0),
        idle().hold(strafe, 12).watch(AT_SHOOTER, 4.0),
    ];
    let (end, ticks) = play(&quick_sim(), &state, &plans);

    let killed_at = hits(&ticks)
        .iter()
        .find(|hit| hit.3)
        .map(|hit| hit.0)
        .unwrap();
    assert!((13..=15).contains(&killed_at), "{killed_at}");
    let body = ticks[killed_at].players[1];
    assert!(!body.alive && body.health == 0);
    for tick in &ticks[killed_at + 1..] {
        let point = tick.players[1];
        assert_eq!((point.pos, point.alive), (body.pos, false));
        assert!(!point.zone_live);
    }

    let fired_by_victim: Vec<_> = shots(&ticks)
        .iter()
        .filter(|shot| shot.1 == 1)
        .map(|shot| shot.0)
        .collect();
    assert_eq!(fired_by_victim, [0, 6, 12]);
    // The one from tick 12 arrives long after the death.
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
    assert_eq!(kills, [(32, 0, 1, true), (32, 1, 0, true)]);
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
    assert_eq!(shot_ticks(&ticks), [0, 6, 12, 18, 24, 30, 36, 42, 48, 54]);
    // At most 15.7 m away, so whatever is fired by tick 42 arrives in time.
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

    // Fired on ticks 48 and 54, so they are 11 and 5 m on their way.
    let in_flight: Vec<_> = frozen.bullets.iter().map(|bullet| bullet.id).collect();
    assert_eq!(in_flight, [8, 9]);
    let distance = |bullet: &Bullet| length([0.0, bullet.pos[1] - 1.6, bullet.pos[2] - 16.0]);
    assert!((distance(&frozen.bullets[0]) - 11.0).abs() < 1e-3);
    assert!((distance(&frozen.bullets[1]) - 5.0).abs() < 1e-3);
    let last: Vec<_> = first[59].bullets.iter().map(|bullet| bullet.pos).collect();
    let positions: Vec<_> = frozen.bullets.iter().map(|bullet| bullet.pos).collect();
    assert_eq!(positions, last);

    // They arrive 14 ticks after they were fired, slice boundary or not.
    let (end, second) = play(&sim, &frozen, &[idle(), idle()]);
    assert_eq!(hits(&second), [(2, 0, 1, false), (8, 0, 1, false)]);
    assert_eq!(end.players[1].health, 1000 - 10 * 25);

    // The last shot was on tick 54, so the next is due on tick 60.
    let (_, second) = play(&sim, &frozen, &watching);
    assert_eq!(shot_ticks(&second)[..2], [0, 6]);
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
                assert!(shots > 5, "{radius} {target:?} {yaw}");
                assert_eq!(hits + end.bullets.len(), shots, "{radius} {target:?} {yaw}");
                assert_eq!(impacts(&ticks), []);
                fired += shots;
            }
        }
    }
    assert!(fired > 300, "{fired}");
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
fn aiming_takes_longer_for_a_large_zone_a_moving_shooter_and_a_target_off_the_centre() {
    // Zones neither slow the shooter nor settle here.
    let free = [
        ("player_health", 1000.0),
        ("watch_move_factor", 1.0),
        ("aim_settle_ticks", 0.0),
    ];
    let sim = sim_with(&free);
    let at_once = sim_with(&[&AT_ONCE[..], &free].concat());
    // Whoever looks an eighth of a turn past the target walks to it by going forward and
    // to the side.
    let aslant = Frame {
        strafe: 1,
        ..FORWARD
    };
    for (off, frame, radius, expected) in [
        (0, IDLE, 0.5, 6),
        (0, IDLE, 2.25, 9),
        (0, IDLE, 4.0, 12),
        (0, FORWARD, 0.5, 12),
        (2250, IDLE, 0.5, 8),
        (4470, IDLE, 0.5, 10),
        (4470, aslant, 4.0, 22),
    ] {
        let mut state = match_of(&[looking(off), player(TARGET, SOUTH)]);
        state.players[1].health = 1000;
        let plans = [idle().hold(frame, 60).watch(AT_TARGET, radius), idle()];
        let first_shot = |sim: &Sim| shot_ticks(&play(sim, &state, &plans).1)[0];
        assert_eq!(first_shot(&sim), expected, "{off} {frame:?} {radius}");
        assert_eq!(first_shot(&at_once), 0);
    }

    // In a burst it takes longer still, and as soon as the shooter stops, no longer than
    // for one who stood all the time.
    for (banked, walked, expected) in [(60, 40, 15), (0, 40, 12), (0, 9, 9), (0, 3, 6)] {
        let mut state = match_of(&[looking(0), player(TARGET, SOUTH)]);
        state.players[0].banked = banked;
        let plans = [forward(walked).watch(AT_TARGET, 0.5), idle()];
        let (_, ticks) = play(&sim, &state, &plans);
        assert_eq!(shot_ticks(&ticks)[0], expected, "{banked} {walked}");
    }
}

#[test]
fn once_it_has_fired_it_goes_on_whatever_the_shooter_does() {
    let sim = sim_with(&[
        ("player_health", 1000.0),
        ("aim_self_speed_ticks", 200.0),
        ("aim_settle_ticks", 0.0),
    ]);
    let mut state = match_of(&[looking(0), player(TARGET, SOUTH)]);
    state.players[1].health = 1000;
    let plan = |stands| idle().hold(IDLE, stands).hold(FORWARD, 60 - stands);
    let first = |stands| {
        let plans = [plan(stands).watch(AT_TARGET, 0.5), idle()];
        let ticks = shot_ticks(&play(&sim, &state, &plans).1);
        ticks.into_iter().take(4).collect::<Vec<_>>()
    };
    assert_eq!(first(7), [6, 12, 18, 24]);
    // Without that shot, it does not get there while it runs.
    assert!(first(6).is_empty());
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

    // It starts again with another target, and there is none without a target.
    let mut state = tough_duel();
    let beside = Player {
        health: 1000,
        ..player([-17.0, 0.0, 1.0], SOUTH)
    };
    state.players.push(beside);
    let walk = idle().hold(IDLE, 25).hold(FORWARD, 20);
    let turn = idle().hold(IDLE, 50).turn(6000, 0);
    let plans = [turn.watch(AT_TARGET, 2.25), idle(), walk];
    let shown = progress(&play(&slow_sim(), &state, &plans).1);
    let changed = shown.iter().rposition(|progress| *progress == part(1));
    let changed = changed.unwrap();
    assert!(changed > 25, "{shown:?}");
    assert_eq!(shown[changed - 1], 255);
    assert_eq!(shown[changed + 1], part(2));
    assert_eq!(shown[59], 0);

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
                let Some(point) = sim.aim(&state, player, yaw, pitch).unwrap() else {
                    continue;
                };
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
    assert_near(aim(0, 0, -4500).unwrap(), [-16.0, 0.0, 14.4], 1e-4);
    assert_near(aim(0, 9000, 0).unwrap(), [-20.0, 1.6, 16.0], 1e-4);
    assert_near(aim(0, -27000, 0).unwrap(), [-20.0, 1.6, 16.0], 1e-4);
    // The ramp starts at z = -4 and rises 3 m over 8 m.
    assert_near(
        aim(2, 0, 0).unwrap(),
        [-16.0, 1.6, -4.0 - 1.6 / 0.375],
        0.01,
    );
    // The arena has no ceiling. Looking up stops at 89 degrees.
    assert_eq!(aim(0, 0, 8900), None);
    assert_eq!(aim(0, 0, i32::MAX), None);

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
    // From west to north at 6 degrees a tick: after the 8th tick, the anchor is
    // 42 degrees off, inside the 45.
    let mut state = duel();
    state.players[0].yaw = WEST;
    let plans = [idle().turn(-9000, 0).watch(AT_TARGET, 1.0), idle()];
    let (_, ticks) = play(&quick_sim(), &state, &plans);
    let live_from = ticks.iter().position(|tick| tick.players[0].zone_live);
    assert_eq!(live_from, Some(7));
    assert_eq!(shot_ticks(&ticks)[0], 7);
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
fn a_zone_fires_only_between_its_ticks() {
    let sim = quick_sim_of_the_tough();
    let state = tough_duel();
    let plan = idle()
        .watch_during(5..20, AT_TARGET, 1.0)
        .watch_during(40..41, AT_TARGET, 1.0)
        .watch_during(58..60, AT_TARGET, 1.0);
    let (end, ticks) = play(&sim, &state, &[plan.clone(), idle()]);
    assert_eq!(shot_ticks(&ticks), [5, 11, 17, 40, 58]);
    for (tick, record) in ticks.iter().enumerate() {
        let point = record.players[0];
        let is_up = plan.is_up(tick);
        assert_eq!((point.zone_up, point.zone_live), (is_up, is_up), "{tick}");
        assert_eq!(point.aim_progress > 0, is_up, "{tick}");
    }
    // It is still up in the state, and yet the next slice begins without one.
    let watch = end.players[0].watch.unwrap();
    assert_eq!((watch.zone.anchor, watch.age), (AT_TARGET, 2));
    let (end, ticks) = play(&sim, &end, &[idle(), idle()]);
    assert!(shot_ticks(&ticks).is_empty());
    assert_eq!(end.players[0].watch, None);
}

#[test]
fn a_zone_that_is_up_slows_the_walk_and_nothing_else() {
    let sim = sim();
    let walked = |banked, plan: Plan| {
        let mut state = match_of(&[player(SHOOTER, NORTH)]);
        state.players[0].banked = banked;
        let preview = sim.preview(&state.encode(), 0, &plan.encode()).unwrap();
        let (end, ticks) = play(&sim, &state, &[plan]);
        assert_eq!(decode_trace(&preview.trace), ticks);
        let ghost = State::decode(&preview.state).unwrap().players[0];
        assert_eq!(
            (ghost.pos, ghost.watch),
            (end.players[0].pos, end.players[0].watch)
        );
        SHOOTER[2] - end.players[0].pos[2]
    };
    // Its anchor is out of sight, which makes no difference.
    let behind = [-16.0, 0.9, 19.0];
    for (banked, plan, expected) in [
        (0, forward(60), 7.0),
        (0, forward(60).watch(behind, 1.0), 3.5),
        (0, forward(60).watch(AT_TARGET, 4.0), 3.5),
        // A burst as well.
        (60, forward(60).watch(AT_TARGET, 1.0), 5.25),
        (
            0,
            forward(60)
                .watch_during(10..20, AT_TARGET, 1.0)
                .watch_during(50..60, AT_TARGET, 1.0),
            7.0 * 50.0 / 60.0,
        ),
    ] {
        let actual = walked(banked, plan.clone());
        assert!(
            (actual - expected).abs() < 0.02,
            "{actual} {expected} {plan:?}"
        );
    }

    // It turns as fast, and jumps as high.
    let state = match_of(&[player(SHOOTER, NORTH)]);
    let plan = idle().turn(9000, 0).hold(JUMP, 1);
    let [free, watching] = [plan.clone(), plan.watch(AT_TARGET, 1.0)].map(|plan| {
        let (_, ticks) = play(&sim, &state, &[plan]);
        ticks
            .iter()
            .map(|tick| (tick.players[0].yaw, tick.players[0].pos))
            .collect::<Vec<_>>()
    });
    assert_eq!(free, watching);
}

#[test]
fn a_zone_settles_and_every_new_one_starts_again() {
    // 6 ticks of aiming that go away within 20.
    let sim = sim_with(&[("player_health", 1000.0)]);
    let mut state = tough_duel();
    state.players[0].pitch = -286;
    // The target steps into the zone once that has been live for so many ticks. It is
    // aimed at from the tick `appears` on.
    let first_shot = |zone_from: usize, watch: Option<Watch>| {
        let mut state = state.clone();
        state.players[0].watch = watch;
        let hidden = [-10.0, 0.0, 2.0];
        state.players[1] = Player {
            health: 1000,
            ..player(hidden, WEST)
        };
        let plan = match watch {
            Some(_) => idle().keep_until(60),
            None => idle().watch_during(zone_from..60, AT_TARGET, 1.0),
        };
        let (_, ticks) = play(&sim, &state, &[plan, forward(60)]);
        let appears = ticks
            .iter()
            .position(|tick| tick.players[0].aim_progress > 0);
        (appears.unwrap(), shot_ticks(&ticks)[0])
    };
    let (appears, shot) = first_shot(0, None);
    assert!(appears > 20, "{appears}");
    // Only the size of the zone still counts: 6 * 0.5 / 3.5 = 0.86 of a tick.
    let settled = shot - appears;
    assert!(settled <= 2, "{settled}");
    // Raised anew just as it comes, it takes longer.
    let (again, shot) = first_shot(appears, None);
    assert_eq!(again, appears);
    let fresh = shot - appears;
    assert!(fresh >= settled + 3, "{fresh}");
    // Kept from the slice before, it has settled.
    let zone = Zone {
        anchor: AT_TARGET,
        radius: 1.0,
    };
    assert_eq!(
        first_shot(0, Some(Watch { zone, age: 20 })),
        (appears, appears + settled)
    );

    // On somebody who stands there all the time, the zone gets faster meanwhile: it fires
    // after `n` ticks as soon as 6 * (1 - n / 20) + 0.86 <= n. The next one starts from
    // the beginning, though the weapon was ready.
    let plan = idle()
        .watch_during(0..30, AT_TARGET, 1.0)
        .watch_during(30..60, AT_TARGET, 1.0);
    let (_, ticks) = play(&sim, &state, &[plan, idle()]);
    let shots = shot_ticks(&ticks);
    assert_eq!(shots[0], 5);
    assert_eq!(shots.iter().find(|tick| **tick >= 30), Some(&35));
}

#[test]
fn a_zone_settles_only_while_it_is_live() {
    let sim = sim();
    // Turned away for a while.
    let plan = idle().turn(9000, 0).turn(-9000, 0).watch(AT_TARGET, 1.0);
    let (end, ticks) = play(&sim, &match_of(&[player(SHOOTER, NORTH)]), &[plan]);
    let live = ticks.iter().filter(|tick| tick.players[0].zone_live);
    let live = live.count();
    assert!((40..55).contains(&live), "{live}");
    assert_eq!(usize::from(end.players[0].watch.unwrap().age), live);
}

#[test]
fn a_kept_zone_goes_on_as_if_there_were_no_boundary() {
    let sim = sim_with(&[("player_health", 1000.0)]);
    let start = tough_duel();
    let raise = idle().watch_during(57..60, AT_TARGET, 1.0);
    let (between, _) = play(&sim, &start, &[raise, idle()]);
    let watch = between.players[0].watch.unwrap();
    assert_eq!(watch.age, 3);
    let (end, ticks) = play(&sim, &between, &[idle().keep_until(20), idle()]);
    // Aimed at for 3 ticks already, of the 6 that it takes.
    assert_eq!(shot_ticks(&ticks), [3, 9, 15]);
    assert_eq!(end.players[0].watch, None);
    let (end, _) = play(&sim, &between, &[idle().keep_until(60), idle()]);
    let kept = end.players[0].watch.unwrap();
    assert_eq!((kept.zone, kept.age), (watch.zone, 63));

    // A new one at the same place starts again.
    let (_, ticks) = play(&sim, &between, &[idle().watch(AT_TARGET, 1.0), idle()]);
    assert_eq!(shot_ticks(&ticks)[0], 6);

    // Without a zone there is nothing to keep.
    let plan = idle().keep_until(20).encode();
    assert_eq!(
        sim.resolve(&start.encode(), &[plan.clone(), idle().encode()].concat()),
        Err(SimError::PlanNothingToKeep)
    );
    assert_eq!(
        sim.preview(&start.encode(), 0, &plan),
        Err(SimError::PlanNothingToKeep)
    );
    assert!(sim.validate_plan(&between.encode(), 0, &plan).is_ok());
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
    // The shooter looks 30 degrees past the target and turns away from it, until the
    // anchor is out of view. The target dies on the way, or not.
    for (health, last_shown) in [(1000, None), (25, Some(20))] {
        let mut state = duel();
        state.players[0].yaw = 3000;
        state.players[0].pitch = 500;
        state.players[1].health = health;
        let turning = idle().hold(IDLE, 40).turn(6000, 0);
        let plans = [turning.watch(AT_TARGET, 1.0), idle()];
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
        // The view turns as planned, whatever the aim does.
        let views = |tick: usize| (ticks[tick].players[0].yaw, ticks[tick].players[0].pitch);
        assert_eq!([views(39), views(59)], [(3000, 500), (9000, 500)]);
        let live = ticks.iter().filter(|tick| tick.players[0].zone_live);
        match last_shown {
            // 15 degrees in 3 ticks at most.
            None => assert_eq!(aimed, live.count()),
            Some(most) => assert!((5..most).contains(&aimed), "{aimed}"),
        }
        assert!(!ticks[59].players[0].zone_live);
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
    assert_eq!(shots, 2);
}

/// Constants under which all zones take the same time to aim, at players who survive the
/// shots.
const SLOW: [(&str, f64); 7] = [
    ("aim_base_ticks", AIMING as f64),
    ("aim_settle_ticks", 0.0),
    ("watch_move_factor", 1.0),
    ("aim_zone_radius_ticks", 0.0),
    ("aim_self_speed_ticks", 0.0),
    ("aim_off_centre_ticks", 0.0),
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
    for (reaction, first) in [(0, 0), (1, 1), (40, 40)] {
        let sim = sim_with(&[&SLOW[1..], &[("aim_base_ticks", f64::from(reaction))]].concat());
        let (_, ticks) = play(&sim, &tough_duel(), &plans);
        assert_eq!(shot_ticks(&ticks)[0], first);
    }
}

#[test]
fn a_tick_without_a_target_starts_the_wait_again() {
    // Out of view for some ticks around the 10th and back. At 6 degrees a tick, the
    // anchor is out of the 45 degrees from the 8th tick of turning on.
    let away = idle().hold(IDLE, 2).turn(5400, 0).turn(-5400, 0);
    let plans = [away.watch(AT_TARGET, 1.0), idle()];
    let (_, ticks) = play(&slow_sim(), &tough_duel(), &plans);
    let live: Vec<_> = ticks.iter().map(|tick| tick.players[0].zone_live).collect();
    let gone = live.iter().position(|live| !live).unwrap();
    let back = gone + live[gone..].iter().position(|live| *live).unwrap();
    assert!((5..AIMING).contains(&gone), "{gone}");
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
        let watching = if tick == 0 {
            idle().watch_during(0..1, AT_TARGET, 1.0)
        } else {
            idle().keep_until(1)
        };
        let (next, ticks) = play(&one_tick, &state, &[watching, idle()]);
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
    state.players[0].watch = Some(Watch { zone, age: 5 });
    let first_shot = |plan| shot_ticks(&play(&sim, &state, &[plan, idle()]).1)[0];
    assert_eq!(first_shot(idle().keep_until(60)), 10);
    // With another zone it starts again.
    assert_eq!(first_shot(idle().watch(AT_TARGET, 1.0)), AIMING);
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
