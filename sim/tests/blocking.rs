//! Players in each other's way, in the open northern half of `arena01`, with the
//! fixture constants: bodies 0.8 m wide and 1.8 m tall that walk 7 / 60 m a tick.

mod common;

use common::{
    BACK, EAST, FORWARD, JUMP, NORTH, Plan, TICKS, Tick, WEST, bullet, encode_plans, forward, idle,
    match_of, play, player, scenarios, separation, sim,
};
use fps_sim::plan::Frame;
use fps_sim::state::{Player, State};

const STEP: f32 = 7.0 / 60.0;
const LEAP: Frame = Frame {
    jump: true,
    ..FORWARD
};

#[track_caller]
fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}

fn closest(ticks: &[Tick], a: usize, b: usize) -> f32 {
    ticks
        .iter()
        .map(|tick| separation(tick.players[a].pos, tick.players[b].pos))
        .fold(f32::INFINITY, f32::min)
}

/// Players 0 and 1 face each other, 6 m apart.
fn face_to_face() -> State {
    match_of(&[
        player([-3.0, 0.0, -4.0], EAST),
        player([3.0, 0.0, -4.0], WEST),
    ])
}

#[test]
fn head_on_walkers_stop_apart_and_symmetric() {
    let (end, ticks) = play(&sim(), &face_to_face(), &[forward(60), forward(60)]);
    // They stop before the step that would make them overlap: the gap of 5.2 m
    // is 22.3 steps for two.
    let gap = separation(end.players[0].pos, end.players[1].pos);
    assert_near(gap, 5.2 - 22.0 * 2.0 * STEP, 0.002);
    for tick in &ticks {
        let [a, b] = [0, 1].map(|index| tick.players[index]);
        assert_near(a.pos[0], -b.pos[0], 1e-3);
        assert_near(a.pos[2], -4.0, 1e-3);
        assert_near(b.pos[2], -4.0, 1e-3);
        assert!(a.grounded && b.grounded);
    }
    assert_near(
        ticks[30].players[0].pos[0],
        ticks[59].players[0].pos[0],
        1e-3,
    );
}

#[test]
fn a_standing_player_stops_a_walker_and_is_not_pushed() {
    let state = face_to_face();
    let (end, _) = play(&sim(), &state, &[forward(60), idle()]);
    // Two radii from the other's axis.
    assert_near(end.players[0].pos[0], 3.0 - 0.8, 0.005);
    for axis in 0..3 {
        let (before, after) = (state.players[1].pos[axis], end.players[1].pos[axis]);
        assert_near(after, before, 1e-3);
    }
}

#[test]
fn a_standing_player_is_slid_around() {
    let mut state = face_to_face();
    state.players[1].pos = [0.0, 0.0, -4.4];
    let (end, ticks) = play(&sim(), &state, &[forward(60), idle()]);
    let [x, y, z] = end.players[0].pos;
    assert!(x > 1.0, "x = {x}");
    assert_near(y, 0.0, 1e-3);
    // Pushed aside by the body, 0.8 m from its axis.
    assert_near(z, -4.4 + 0.8, 0.01);
    assert_near(closest(&ticks, 0, 1), 0.0, 1e-3);
}

#[test]
fn a_walker_follows_close_behind_another() {
    let mut state = face_to_face();
    state.players[1] = player([-2.1, 0.0, -4.0], EAST);
    let (end, _) = play(&sim(), &state, &[forward(60), forward(60)]);
    assert_near(end.players[1].pos[0], -2.1 + 7.0, 0.01);
    let gap = separation(end.players[0].pos, end.players[1].pos);
    assert!((0.0..=0.1 + STEP).contains(&gap), "{gap}");
}

#[test]
fn the_dead_block_nobody() {
    let mut state = face_to_face();
    state.players[1].pos[0] = 0.0;
    state.players[1].health = 0;
    let (end, _) = play(&sim(), &state, &[forward(60), idle()]);
    assert_near(end.players[0].pos[0], -3.0 + 7.0, 0.01);

    // Neither do they from the tick after they die. Player 2 has a bullet 9 m
    // from the body, a tick's flight each.
    state.players[1].health = 25;
    state.players.push(player([0.0, 0.0, 3.0], NORTH));
    state.players[0].pos[0] = -0.9;
    state.bullets = vec![bullet(0, 2, [0.0, 1.0, 5.4], [0.0, 1.0, -4.0])];
    let (end, ticks) = play(&sim(), &state, &[forward(60), idle(), idle()]);
    let died = ticks
        .iter()
        .position(|tick| !tick.players[1].alive)
        .unwrap();
    assert!((7..=10).contains(&died), "{died}");
    assert_near(ticks[died].players[0].pos[0], -0.8, 0.005);
    let walked = (TICKS - 1 - died) as f32 * STEP;
    assert_near(end.players[0].pos[0], -0.8 + walked, 0.01);
}

#[test]
fn players_stand_on_each_other() {
    let above = Player {
        grounded: false,
        ..player([0.0, 2.3, -4.0], NORTH)
    };
    let state = match_of(&[above, player([0.0, 0.0, -4.0], NORTH)]);
    let (landed, _) = play(&sim(), &state, &[idle(), idle()]);
    assert_near(landed.players[0].pos[1], 1.8, 1e-3);
    assert!(landed.players[0].grounded);

    // The one on top can jump, the one below cannot.
    let jump = idle().hold(JUMP, 1);
    let highest = |ticks: &[Tick], index: usize| {
        let heights = ticks.iter().map(|tick| tick.players[index].pos[1]);
        heights.fold(f32::MIN, f32::max)
    };
    let (_, ticks) = play(&sim(), &landed, &[jump.clone(), idle()]);
    assert_near(highest(&ticks, 0), 1.8 + 0.85, 0.005);
    let (_, ticks) = play(&sim(), &landed, &[idle(), jump]);
    assert_near(highest(&ticks, 1), 0.0, 1e-3);
    assert_near(highest(&ticks, 0), 1.8, 1e-3);

    // Walking off the head leads back to the floor.
    let (end, _) = play(&sim(), &landed, &[forward(60), idle()]);
    assert_near(end.players[0].pos[1], 0.0, 1e-3);
    assert_near(end.players[1].pos[2], -4.0, 1e-3);
}

#[test]
fn players_who_meet_in_the_air_come_down() {
    // They leap 2 m apart and would meet long before landing.
    let mut state = face_to_face();
    state.players[0].pos[0] = -1.0;
    state.players[1].pos[0] = 1.0;
    let leap = idle().hold(LEAP, 1).hold(FORWARD, 59);
    let (end, ticks) = play(&sim(), &state, &[leap.clone(), leap]);
    assert!(ticks[20].players[0].pos[1] > 0.5);
    for player in &end.players {
        assert!(player.grounded);
        assert_near(player.pos[1], 0.0, 1e-3);
    }
    assert!(closest(&ticks, 0, 1) > -1e-3);
}

#[test]
fn falling_onto_a_jumping_player_does_not_hold_both_in_the_air() {
    let falling = Player {
        grounded: false,
        vel_y: -4.0,
        ..player([0.0, 3.0, -4.0], NORTH)
    };
    let state = match_of(&[falling, player([0.0, 0.0, -4.0], NORTH)]);
    // Once, and with the key held down.
    for ticks in [1, 60] {
        let jump = idle().hold(JUMP, ticks);
        let (end, _) = play(&sim(), &state, &[idle(), jump]);
        let (end, _) = play(&sim(), &end, &[idle(), idle()]);
        assert_near(end.players[1].pos[1], 0.0, 1e-3);
        assert_near(end.players[0].pos[1], 1.8, 2e-3);
    }
}

#[test]
fn players_who_die_together_respawn_apart() {
    let mut state = match_of(&[
        player([0.0, 0.0, -4.0], NORTH),
        player([-3.0, 0.0, -4.0], NORTH),
        player([3.0, 0.0, -4.0], NORTH),
    ]);
    state.players[1].health = 25;
    state.players[2].health = 25;
    let muzzle = [0.0, 1.0, -4.0];
    state.bullets = vec![
        bullet(0, 0, muzzle, [-3.0, 1.0, -4.0]),
        bullet(1, 0, muzzle, [3.0, 1.0, -4.0]),
    ];
    let (end, ticks) = play(&sim(), &state, &[idle(), idle(), idle()]);
    let died = |index: usize| ticks.iter().position(|tick| !tick.players[index].alive);
    assert!(died(1).is_some());
    assert_eq!(died(1), died(2));
    assert_eq!(end.players[0].frags, 2);
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        assert_eq!(end.players[a].health, 100);
        assert!(separation(end.players[a].pos, end.players[b].pos) > 5.0);
    }
}

#[test]
fn players_in_the_same_place_can_leave_it() {
    let same = player([0.0, 0.0, -4.0], NORTH);
    let state = match_of(&[same, same]);
    let plans: [Plan; 2] = [forward(20), idle().hold(BACK, 20)];
    let (end, _) = play(&sim(), &state, &plans);
    let walked = 20.0 * STEP;
    assert_near(end.players[0].pos[2], -4.0 - walked, 0.01);
    assert_near(end.players[1].pos[2], -4.0 + walked, 0.01);
}

#[test]
fn the_golden_blocking_scenario_collides() {
    let sim = sim();
    let scenarios = scenarios();
    let scenario = scenarios
        .iter()
        .find(|scenario| scenario.name == "blocking")
        .unwrap();
    let mut state = sim.initial_state(4, scenario.seed).unwrap();
    let mut slices = Vec::new();
    for plans in &scenario.slices {
        let before = State::decode(&state).unwrap();
        slices.push(play(&sim, &before, plans).1);
        state = sim.resolve(&state, &encode_plans(plans)).unwrap().state;
    }
    // On the ground in the west and in the air in the east.
    let met = slices[0].iter().any(|tick| {
        let [_, a, _, b] = tick.players[..] else {
            panic!("{tick:?}")
        };
        !a.grounded && !b.grounded && separation(a.pos, b.pos) < 2.0 * STEP
    });
    assert!(met);
    assert!(closest(&slices[0], 0, 2) < 2.0 * STEP);
    // Player 0 gets past player 2, and player 1 does not get past player 3.
    let end = &slices[1][TICKS - 1].players;
    assert!(end[0].pos[2] < end[2].pos[2]);
    assert!(end[1].pos[2] > end[3].pos[2]);
}
