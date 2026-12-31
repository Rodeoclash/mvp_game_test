//! Turning is free: a player turns by any angle as a tick begins, whatever else it does in
//! it, and once more after its last frame.

mod common;

use common::{
    BACK, FORWARD, IDLE, JUMP, NORTH, TICKS, WEST, decode_trace, distance, forward, idle, match_of,
    play, player, sim, turn,
};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::{Player, State};

fn alone(banked: u16) -> State {
    match_of(&[Player {
        banked,
        ..player([0.0; 3], NORTH)
    }])
}

#[test]
fn a_frame_turns_before_it_walks() {
    // Half a turn on the first tick, and all ticks are left to walk.
    let plan = idle().turn(9000, 0).hold(FORWARD, 30).turn(18000, -500);
    let (end, ticks) = play(&sim(), &alone(0), &[plan.hold(FORWARD, 30)]);
    let views = ticks.iter().map(|tick| tick.players[0].yaw);
    let expected = [[9000; 30], [27000; 30]].concat();
    assert_eq!(views.collect::<Vec<_>>(), expected);
    assert!(distance(ticks[29].players[0].pos, [-3.5, 0.0, 0.0]) < 0.05);
    assert!(distance(end.players[0].pos, [0.0; 3]) < 0.05);
    assert_eq!(end.players[0].pitch, -500);
}

#[test]
fn the_end_turn_comes_after_the_last_frame() {
    let sim = sim();
    for frames in [0, 20, TICKS] {
        let state = alone(0);
        let plan = forward(frames).turn(9000, 300);
        let (end, ticks) = play(&sim, &state, std::slice::from_ref(&plan));
        // As the first tick without a frame begins. If there is none, no tick shows it.
        let turned = ticks.iter().position(|tick| tick.players[0].yaw == WEST);
        assert_eq!(turned, (frames < TICKS).then_some(frames));
        let own = end.players[0];
        assert_eq!((own.yaw, own.pitch), (WEST, 300));
        // It walked straight on.
        assert!(own.pos[0].abs() < 1e-3);
        // The ghost has turned as well, and its way is the same.
        let preview = sim.preview(&state.encode(), 0, &plan.encode()).unwrap();
        assert_eq!(decode_trace(&preview.trace), ticks[..frames]);
        let ghost = State::decode(&preview.state).unwrap().players[0];
        assert_eq!((ghost.yaw, ghost.pitch), (WEST, 300));
    }
}

#[test]
fn the_dead_do_not_turn() {
    let mut state = match_of(&[player([0.0; 3], NORTH), player([9.0, 0.0, 0.0], NORTH)]);
    state.players[0].health = 0;
    let plan = idle().turn(9000, 0);
    let preview = sim().preview(&state.encode(), 0, &plan.encode()).unwrap();
    assert_eq!(State::decode(&preview.state).unwrap().players[0].yaw, NORTH);
}

#[test]
fn turning_keeps_a_zone_up_and_spends_nothing() {
    let sim = sim();
    // The zone is behind it in the end, and goes on.
    let looks = idle()
        .watch([0.0, 1.6, -9.0], 1.0)
        .hold(turn(9000, 100), 2)
        .turn(1, 0);
    let (held, ticks) = play(&sim, &alone(7), std::slice::from_ref(&looks));
    assert!(ticks.iter().all(|tick| {
        let point = tick.players[0];
        point.zone_live && point.arm_progress > 0 && !point.burst
    }));
    assert_eq!(held.players[0].yaw, 18001);
    assert_eq!(held.players[0].banked, 0);
    let again = idle().hold(turn(-1, 0), TICKS).turn(500, 500);
    let (end, _) = play(&sim, &held, &[again]);
    assert_eq!(end.players[0].watch, held.players[0].watch);
}

#[test]
fn a_frame_that_only_throws_takes_a_tick() {
    let sim = sim();
    let state = alone(0);
    let (end, ticks) = play(&sim, &state, &[forward(2).throw().hold(FORWARD, 1)]);
    let z: Vec<_> = ticks[..4]
        .iter()
        .map(|tick| tick.players[0].pos[2])
        .collect();
    assert!(z[0] - z[1] > 0.1 && (z[1] - z[2]).abs() < 1e-3 && z[2] - z[3] > 0.1);
    let flying: Vec<_> = ticks[..4].iter().map(|tick| tick.grenades.len()).collect();
    assert_eq!(flying, [0, 0, 1, 1]);
    // It is not idle either, so it is not banked.
    assert_eq!(end.players[0].banked, 56);
    let full = forward(TICKS).throw().encode();
    assert_eq!(
        sim.validate_plan(&state.encode(), 0, &full),
        Err(SimError::PlanTooLong)
    );
}

#[test]
fn a_player_turns_in_the_air_like_on_the_ground() {
    let sim = sim();
    let plan = idle().hold(JUMP, 1).hold(turn(12000, 0), 2);
    let (_, ticks) = play(&sim, &alone(0), std::slice::from_ref(&plan));
    assert!(ticks[..3].iter().all(|tick| !tick.players[0].grounded));
    assert_eq!(ticks[2].players[0].yaw, 24000);
    // The ghost does the same.
    let preview = sim.preview(&alone(0).encode(), 0, &plan.encode()).unwrap();
    assert_eq!(decode_trace(&preview.trace), ticks[..3]);
}

#[test]
fn whatever_a_player_does_it_turns_as_far_as_it_likes() {
    let sim = sim();
    for other in [IDLE, FORWARD, BACK, JUMP] {
        let frame = Frame {
            yaw_delta: i16::MIN,
            pitch_delta: i16::MAX,
            ..other
        };
        let (end, _) = play(&sim, &alone(0), &[idle().hold(frame, 1)]);
        let expected = (-32768i32).rem_euclid(36000);
        assert_eq!((end.players[0].yaw, end.players[0].pitch), (expected, 8900));
    }
}
