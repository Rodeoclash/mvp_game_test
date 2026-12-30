//! Banked time and what it buys: 1.5 times the walking speed and the turn rate, on
//! `arena01` with the fixture constants, so 10.5 m instead of 7 m per slice and 9
//! instead of 6 degrees per tick.

mod common;

use common::{
    BACK, BURST_TURN_CAP, FORWARD, IDLE, JUMP, NORTH, Plan, RIGHT, THROW, TURN_CAP, Tick,
    decode_trace, forward, idle, match_of, play, player, run, sim, turn,
};
use fps_sim::plan::Frame;
use fps_sim::state::{Grenade, Player, State};
use fps_sim::{Burst, SimError};

/// Walks and turns as fast as it can.
const CURVE: Frame = Frame {
    yaw_delta: TURN_CAP,
    ..FORWARD
};
/// The same in a burst.
const FAST_CURVE: Frame = Frame {
    yaw_delta: BURST_TURN_CAP,
    ..FORWARD
};

/// A lone player in the open with ticks banked.
fn rested(banked: u16) -> State {
    match_of(&[Player {
        banked,
        ..player([-16.0, 0.0, 16.0], NORTH)
    }])
}

fn banked_after(state: &State, plan: Plan) -> u16 {
    play(&sim(), state, &[plan]).0.players[0].banked
}

fn burst_ticks(ticks: &[Tick]) -> Vec<usize> {
    let numbered = ticks.iter().enumerate();
    numbered
        .filter(|(_, tick)| tick.players[0].burst)
        .map(|(tick, _)| tick)
        .collect()
}

#[test]
fn idle_ticks_are_banked_and_those_with_a_zone_up_are_not() {
    let anchor = [-16.0, 0.9, 2.0];
    for (plan, expected) in [
        (idle(), 60),
        // Waiting is the same as leaving the frames out, before and after others.
        (idle().hold(IDLE, 60), 60),
        (idle().hold(IDLE, 20).hold(FORWARD, 10).hold(IDLE, 5), 50),
        (forward(60), 0),
        // Whatever else a player does is not idle either.
        (idle().hold(JUMP, 3).hold(RIGHT, 5), 52),
        (idle().turn(9000, 0).hold(IDLE, 9).turn(1, 1), 44),
        (idle().turn(0, 1200).throw().turn(0, -1200), 55),
        // Whatever the size of the zone.
        (idle().watch(anchor, 0.5), 0),
        (idle().watch(anchor, 4.0), 0),
        (idle().hold(IDLE, 36).watch(anchor, 2.25), 36),
        (forward(10).hold(IDLE, 5).watch(anchor, 2.25), 5),
        (idle().hold(IDLE, 7).watch(anchor, 1.0).hold(FORWARD, 9), 7),
        // There is none to drop.
        (idle().lower(), 60),
    ] {
        assert_eq!(banked_after(&rested(0), plan.clone()), expected, "{plan:?}");
        // What was banked before is gone, whether or not it was spent.
        assert_eq!(banked_after(&rested(33), plan), expected);
    }
}

#[test]
fn whoever_holds_a_zone_banks_nothing_until_it_is_down() {
    let watching = idle().watch([-16.0, 0.9, 2.0], 1.0);
    let (held, _) = play(&sim(), &rested(0), &[watching]);
    for (plan, expected) in [
        (idle(), 0),
        (idle().hold(IDLE, 60), 0),
        // Not even beside other things.
        (idle().hold(IDLE, 20).hold(FORWARD, 10), 0),
        (idle().lower(), 60),
        (idle().hold(IDLE, 20).lower().hold(FORWARD, 10), 30),
    ] {
        let told = sim().burst(&held.encode(), 0, &plan.encode()).unwrap();
        assert_eq!(told.banks, expected);
        assert_eq!(banked_after(&held, plan), expected as u16);
    }
}

#[test]
fn whoever_respawns_has_nothing_banked() {
    let mut state = match_of(&[player([0.0; 3], NORTH), player([0.0, 0.0, 18.0], NORTH)]);
    state.players[0].health = 10;
    state.grenades = vec![Grenade {
        owner: 1,
        pos: [1.0, 0.05, 0.0],
        vel: [0.0; 3],
        angvel: [0.0; 3],
        fuse: 30,
        at_rest: true,
        wait: 2,
    }];
    state.players[0].banked = 60;
    // Dies in the middle of a burst, which ends with it.
    let (end, ticks) = play(&sim(), &state, &[forward(60), idle()]);
    assert_eq!([end.players[0].banked, end.players[1].banked], [0, 60]);
    assert_eq!(end.players[1].frags, 1);
    assert_eq!(burst_ticks(&ticks), (0..30).collect::<Vec<_>>());

    let start = State::decode(&sim().initial_state(2, 0).unwrap()).unwrap();
    assert!(start.players.iter().all(|player| player.banked == 0));
}

#[test]
fn a_burst_walks_and_turns_half_again_as_fast() {
    let walked = |banked, ticks| {
        let (end, _) = play(&sim(), &rested(banked), &[forward(ticks)]);
        16.0 - end.players[0].pos[2]
    };
    // 7 / 60 m a tick, and half of that more for each banked one.
    for (banked, expected) in [(0, 7.0), (20, 7.0 + 20.0 * 3.5 / 60.0), (60, 10.5)] {
        let actual = walked(banked, 60);
        assert!((actual - expected).abs() < 0.02, "{actual} {expected}");
    }
    // More than a slice is never banked, but even then nothing else happens.
    assert_eq!(walked(u16::MAX, 60), walked(60, 60));

    let plan = idle().hold(FAST_CURVE, 10).hold(CURVE, 5);
    let (end, _) = play(&sim(), &rested(10), &[plan]);
    assert_eq!(end.players[0].yaw, 10 * 900 + 5 * 600);
}

#[test]
fn a_burst_jumps_no_higher() {
    let leap = Frame {
        jump: true,
        ..FORWARD
    };
    let plan = idle().hold(leap, 1).hold(FORWARD, 59);
    let height = |banked| {
        let (_, ticks) = play(&sim(), &rested(banked), std::slice::from_ref(&plan));
        let heights = ticks.iter().map(|tick| tick.players[0].pos[1]);
        heights.fold(0.0, f32::max)
    };
    assert!((height(60) - height(0)).abs() < 1e-3);
    // 60 idle ticks, then a burst: the same through whole slices.
    assert!((run(0, &[idle(), plan.clone()]).max_y() - height(0)).abs() < 1e-3);
}

#[test]
fn the_first_frames_that_are_not_idle_are_the_burst() {
    let plan = idle()
        .hold(IDLE, 3)
        .hold(FORWARD, 2)
        .hold(IDLE, 4)
        .hold(JUMP, 1)
        .hold(BACK, 2)
        .hold(turn(600, 0), 1)
        .hold(CURVE, 1)
        .hold(FORWARD, 10);
    let state = rested(5);
    let (_, ticks) = play(&sim(), &state, std::slice::from_ref(&plan));
    assert_eq!(burst_ticks(&ticks), [3, 4, 9, 10, 11]);
    // And the walk is as fast as the trace says.
    let mut before = state.players[0].pos[2];
    for (tick, frame) in ticks.iter().zip(&plan.frames) {
        let point = tick.players[0];
        let stride = if point.burst { 10.5 } else { 7.0 } / 60.0;
        let expected = f32::from(frame.forward).abs() * stride;
        let walked = (point.pos[2] - before).abs();
        assert!(frame.jump || point.yaw != 0 || (walked - expected).abs() < 1e-3);
        before = point.pos[2];
    }
}

#[test]
fn a_plan_for_a_burst_is_refused_without_the_time_for_it() {
    let sim = sim();
    let plan = idle().hold(FORWARD, 5).hold(FAST_CURVE, 5).encode();
    let check = |banked| {
        let state = rested(banked).encode();
        let valid = sim.validate_plan(&state, 0, &plan);
        assert_eq!(sim.resolve(&state, &plan).map(drop), valid);
        assert_eq!(sim.preview(&state, 0, &plan).map(drop), valid);
        assert_eq!(sim.burst(&state, 0, &plan).map(drop), valid);
        valid
    };
    assert_eq!(check(10), Ok(()));
    assert_eq!(check(9), Err(SimError::PlanTurnRate));
    assert_eq!(check(0), Err(SimError::PlanTurnRate));

    // Each player's own time counts.
    let mut state = match_of(&[player([0.0; 3], NORTH), player([9.0, 0.0, 0.0], NORTH)]);
    state.players[1].banked = 10;
    let state = state.encode();
    assert!(sim.validate_plan(&state, 1, &plan).is_ok());
    assert!(sim.validate_plan(&state, 0, &plan).is_err());
    let plans = |first: &[u8], second: &[u8]| [first, second].concat();
    let nothing = idle().encode();
    assert!(sim.resolve(&state, &plans(&nothing, &plan)).is_ok());
    assert_eq!(
        sim.resolve(&state, &plans(&plan, &nothing)),
        Err(SimError::PlanTurnRate)
    );
    assert_eq!(
        sim.validate_plan(&state, 2, &plan),
        Err(SimError::BadPlayerIndex)
    );
}

#[test]
fn the_core_tells_how_a_plan_may_go_on() {
    let sim = sim();
    let state = rested(3).encode();
    let mut plan = idle();
    for (frame, left, turn_cap, banks) in [
        (None, 3, 900, 60),
        (Some(FORWARD), 2, 900, 59),
        (Some(IDLE), 2, 900, 59),
        (Some(turn(BURST_TURN_CAP, 0)), 1, 900, 58),
        (Some(THROW), 0, 600, 57),
        (Some(CURVE), 0, 600, 56),
        (Some(JUMP), 0, 600, 55),
    ] {
        plan.frames.extend(frame);
        let expected = Burst {
            left,
            turn_cap,
            banks,
            speed: if left > 0 { 10.5 } else { 7.0 },
        };
        assert_eq!(sim.burst(&state, 0, &plan.encode()), Ok(expected));
        // A previewed state gives the same answer for an empty plan.
        let previewed = sim.preview(&state, 0, &plan.encode()).unwrap().state;
        let rest = sim.burst(&previewed, 0, &idle().encode()).unwrap();
        assert_eq!((rest.left, rest.turn_cap), (left, turn_cap));
    }
    let (end, _) = play(&sim, &rested(3), &[plan]);
    assert_eq!(end.players[0].banked, 55);
}

#[test]
fn a_zone_halves_the_walk_and_nothing_else() {
    let sim = sim();
    let anchor = [-16.0, 1.6, 2.0];
    let leap = Frame {
        jump: true,
        ..FORWARD
    };
    let height = |ticks: &[Tick]| {
        let heights = ticks.iter().map(|tick| tick.players[0].pos[1]);
        heights.fold(0.0, f32::max)
    };
    for (banked, plan, walked, speed) in [
        (0, idle().watch(anchor, 1.0).hold(FORWARD, 60), 3.5, 3.5),
        // A burst is slowed as much.
        (60, idle().watch(anchor, 1.0).hold(FORWARD, 60), 5.25, 3.5),
        (
            0,
            forward(20).watch(anchor, 1.0).hold(FORWARD, 40),
            14.0 / 3.0,
            3.5,
        ),
        // Also in the air.
        (
            0,
            idle().watch(anchor, 1.0).hold(leap, 1).hold(FORWARD, 59),
            3.5,
            3.5,
        ),
        (0, forward(60).lower(), 7.0, 7.0),
    ] {
        let mut plan = plan;
        if plan.event.is_some_and(|(tick, _)| tick == 60) {
            plan.event = Some((59, None));
        }
        let state = rested(banked);
        let (end, ticks) = play(&sim, &state, std::slice::from_ref(&plan));
        let actual = 16.0 - end.players[0].pos[2];
        assert!((actual - walked).abs() < 0.03, "{actual} {walked}");
        // The ghost walks exactly like that, and the core tells how fast it goes on.
        let preview = sim.preview(&state.encode(), 0, &plan.encode()).unwrap();
        let ghost = State::decode(&preview.state).unwrap().players[0];
        assert_eq!((ghost.pos, ghost.banked), (end.players[0].pos, 0));
        let told = sim.burst(&state.encode(), 0, &plan.encode()).unwrap();
        assert_eq!(told.speed, speed);
        if plan.frames[0].jump {
            let free = idle().hold(leap, 1).hold(FORWARD, 59);
            let (_, free) = play(&sim, &state, &[free]);
            assert!((height(&ticks) - height(&free)).abs() < 1e-3);
        }
    }

    // Turning is as fast as ever.
    let turning = idle().watch(anchor, 1.0).hold(turn(TURN_CAP, 0), 10);
    let (held, _) = play(&sim, &rested(0), &[turning]);
    assert_eq!(held.players[0].yaw, 6000);
    // The zone is carried over with all that, until it is dropped.
    let told = |plan: Plan| sim.burst(&held.encode(), 0, &plan.encode()).unwrap();
    assert_eq!(told(idle()).speed, 3.5);
    assert_eq!(told(forward(5)).speed, 3.5);
    assert_eq!(told(forward(5).lower()).speed, 7.0);
    // Not yet.
    assert_eq!(told(forward(5).lower().hold(FORWARD, 1)).speed, 7.0);
    let mut later = forward(5);
    later.event = Some((6, None));
    assert_eq!(told(later).speed, 3.5);
}

#[test]
fn the_ghost_moves_in_a_burst_like_the_player() {
    let sim = sim();
    // Past the pillar and into the wall, with a jump, in bursts of any length.
    let leap = Frame {
        jump: true,
        strafe: 1,
        ..FORWARD
    };
    let plan = idle()
        .hold(FORWARD, 12)
        .hold(FAST_CURVE, 4)
        .hold(FORWARD, 8)
        .hold(leap, 1)
        .hold(FORWARD, 35);
    for banked in [16, 17, 30, 60] {
        let state = rested(banked);
        let (end, ticks) = play(&sim, &state, std::slice::from_ref(&plan));
        let preview = sim.preview(&state.encode(), 0, &plan.encode()).unwrap();
        assert_eq!(decode_trace(&preview.trace), ticks);
        assert_eq!(burst_ticks(&ticks).len(), usize::from(banked.min(60)));
        let ghost = State::decode(&preview.state).unwrap().players[0];
        assert_eq!(ghost.pos, end.players[0].pos);
        assert_eq!(ghost.banked, 0);
    }
}
