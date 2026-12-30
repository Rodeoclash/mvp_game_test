//! Previewing one player's plan against resolving the whole slice.

mod common;

use common::{
    FORWARD, IDLE, JUMP, NORTH, Plan, SOUTH, TICKS, TURN_CAP, decode_trace, encode_plans, forward,
    idle, match_of, player, scenarios, sim, sim_on,
};
use fps_sim::SimError;
use fps_sim::plan::Frame;
use fps_sim::state::{Bullet, HEADER_LEN, PLAYER_LEN, Player, State};

/// Adds the idle frames that resolving plays after a short plan.
fn pad(plan: &Plan) -> Plan {
    plan.clone().hold(IDLE, TICKS - plan.frames.len())
}

#[test]
fn preview_equals_resolve_for_a_lone_player() {
    for scenario in scenarios() {
        let sim = sim_on(scenario.map);
        let mut state = sim
            .initial_state(scenario.slices[0].len() as u32, scenario.seed)
            .unwrap();
        for plans in &scenario.slices {
            let start = State::decode(&state).unwrap();
            for (player, plan) in start.players.iter().zip(plans) {
                let plan = pad(plan).encode();
                let alone = State {
                    players: vec![Player {
                        cooldown: 0,
                        focus: None,
                        ..*player
                    }],
                    bullets: vec![],
                    grenades: vec![],
                    ..start.clone()
                }
                .encode();
                let resolved = sim.resolve(&alone, &plan).unwrap();
                let preview = sim.preview(&alone, 0, &plan).unwrap();
                assert_eq!(preview.state[..HEADER_LEN], alone[..HEADER_LEN]);
                // The ghost keeps what it has not spent, as its slice is not over.
                let ghost = State::decode(&preview.state).unwrap().players[0];
                let mut end = State::decode(&resolved.state).unwrap().players[0];
                let burst = sim.burst(&alone, 0, &plan).unwrap();
                assert_eq!(u32::from(ghost.banked), burst.left);
                assert_eq!(u32::from(end.banked), burst.banks);
                end.banked = ghost.banked;
                // The zone gets the whole slice only as the next one begins.
                assert_eq!(ghost.watch.is_some(), end.watch.is_some());
                if let (Some(ghost), Some(end)) = (&ghost.watch, &mut end.watch) {
                    assert_eq!(end.dedicated, 60);
                    end.dedicated = ghost.dedicated;
                }
                assert_eq!(ghost, end);
                let players = |trace: &[u8]| {
                    let ticks = decode_trace(trace).into_iter();
                    ticks.map(|tick| tick.players).collect::<Vec<_>>()
                };
                // Only resolving throws.
                assert_eq!(
                    players(&preview.trace),
                    players(&resolved.trace),
                    "{}",
                    scenario.name
                );
            }
            state = sim.resolve(&state, &encode_plans(plans)).unwrap().state;
        }
    }
}

#[test]
fn only_the_previewed_player_changes() {
    let sim = sim();
    let state = sim.initial_state(3, 0).unwrap();
    let plan = forward(10);
    let moved = sim.preview(&state, 1, &plan.encode()).unwrap().state;

    let player = HEADER_LEN + PLAYER_LEN..HEADER_LEN + 2 * PLAYER_LEN;
    assert_ne!(moved[player.clone()], state[player.clone()]);
    // Everything before the player includes the slice index.
    assert_eq!(moved[..player.start], state[..player.start]);
    assert_eq!(moved[player.end..], state[player.end..]);
}

#[test]
fn others_block_the_ghost_where_they_stand_unless_they_are_dead() {
    let sim = sim();
    let mut state = match_of(&[
        player([0.0, 0.0, 3.0], NORTH),
        player([0.0, 0.0, 0.0], SOUTH),
    ]);
    let plan = forward(60).encode();
    let ghost = |state: &State| {
        let preview = sim.preview(&state.encode(), 0, &plan).unwrap().state;
        let after = State::decode(&preview).unwrap();
        assert_eq!(after.players[1], state.players[1]);
        after.players[0].pos[2]
    };
    // Two radii from the other's axis.
    let blocked = ghost(&state);
    assert!((blocked - 0.8).abs() < 0.005, "{blocked}");
    state.players[1].health = 0;
    let free = ghost(&state);
    assert!((free - (3.0 - 7.0)).abs() < 0.01, "{free}");
}

#[test]
fn chained_previews_may_exceed_a_slice() {
    let sim = sim();
    let start = sim.initial_state(1, 0).unwrap();
    let plan = forward(TICKS).encode();
    let (mut previewed, mut resolved) = (start.clone(), start);
    for _ in 0..3 {
        previewed = sim.preview(&previewed, 0, &plan).unwrap().state;
        resolved = sim.resolve(&resolved, &plan).unwrap().state;
    }
    assert_eq!(previewed[HEADER_LEN..], resolved[HEADER_LEN..]);
    assert_eq!(State::decode(&previewed).unwrap().slice_index, 0);
}

#[test]
fn a_plan_without_frames_changes_nothing() {
    let sim = sim();
    let state = sim.initial_state(2, 0).unwrap();
    // Mid-jump, where an extra tick would show.
    let jump = idle().hold(JUMP, 1).hold(FORWARD, 5).encode();
    let state = sim.preview(&state, 1, &jump).unwrap().state;

    let preview = sim.preview(&state, 1, &idle().encode()).unwrap();
    assert_eq!(preview.state, state);
    assert_eq!(preview.trace, [1, 0, 0]);
}

/// The west wall straight ahead, once the player has turned left.
const WEST: [f32; 3] = [-20.0, 1.6, 16.0];

#[test]
fn preview_reports_when_the_zone_is_live() {
    let sim = sim();
    let state = sim.initial_state(1, 0).unwrap();
    // The anchor is 90 degrees to the left.
    let plan = idle().turn(9000, 0).watch(WEST, 1.0);
    let preview = sim.preview(&state, 0, &plan.encode()).unwrap();
    let live: Vec<_> = decode_trace(&preview.trace)
        .iter()
        .map(|tick| tick.players[0].zone_live)
        .collect();
    // It goes up after the frames.
    assert_eq!(live, [false; 15]);
    assert!(preview.zone_live);
    let without = idle().turn(9000, 0).encode();
    assert!(!sim.preview(&state, 0, &without).unwrap().zone_live);

    // One that goes up before the turn is live as soon as it is in the view, which reaches
    // 45 degrees to each side: after 8 ticks of 6.
    let plan = idle().watch(WEST, 1.0).turn(9000, 0);
    let preview = sim.preview(&state, 0, &plan.encode()).unwrap();
    let points = decode_trace(&preview.trace);
    let live = points.iter().map(|tick| tick.players[0].zone_live);
    assert_eq!(
        live.collect::<Vec<_>>(),
        [[false; 7].as_slice(), &[true; 8]].concat()
    );
    assert!(points.iter().all(|tick| tick.players[0].zone_up));
    assert!(preview.zone_live);
    let watch = State::decode(&preview.state).unwrap().players[0].watch;
    assert_eq!(watch.unwrap().dedicated, 60);
}

#[test]
fn a_zone_that_is_held_stays_in_the_preview_until_the_plan_drops_it() {
    let sim = sim();
    let state = sim.initial_state(1, 0).unwrap();
    let watching = idle().watch([-16.0, 1.6, 2.0], 1.0);
    let held = sim.resolve(&state, &watching.encode()).unwrap().state;
    let watch = State::decode(&held).unwrap().players[0].watch;
    assert!(watch.is_some());
    let preview = |state: &[u8], plan: Plan| {
        let preview = sim.preview(state, 0, &plan.encode()).unwrap();
        let points = decode_trace(&preview.trace);
        let up: Vec<_> = points.iter().map(|tick| tick.players[0].zone_up).collect();
        (preview.state, preview.zone_live, up)
    };
    // Frame by frame.
    let (waited, is_live, up) = preview(&held, idle().hold(IDLE, 1));
    assert_eq!((is_live, up), (true, vec![true]));
    assert_eq!(State::decode(&waited).unwrap().players[0].watch, watch);
    let (walked, is_live, up) = preview(&waited, forward(1));
    assert_eq!((is_live, up), (true, vec![true]));
    assert_eq!(State::decode(&walked).unwrap().players[0].watch, watch);
    let (dropped, is_live, up) = preview(&walked, forward(2).lower().hold(FORWARD, 1));
    assert_eq!((is_live, up), (false, vec![true, true, false]));
    assert_eq!(State::decode(&dropped).unwrap().players[0].watch, None);
    // It has happened when the plan ends right before it, and not when that is earlier.
    let (dropped, is_live, up) = preview(&walked, forward(2).lower());
    assert_eq!((is_live, up), (false, vec![true, true]));
    assert_eq!(State::decode(&dropped).unwrap().players[0].watch, None);
    let mut later = forward(2);
    later.event = Some((3, None));
    let (kept, is_live, _) = preview(&walked, later);
    assert!(is_live);
    assert_eq!(State::decode(&kept).unwrap().players[0].watch, watch);
    // That of the plan comes first.
    let (_, is_live, _) = preview(&waited, idle().watch(WEST, 1.0));
    assert!(!is_live);
}

#[test]
fn a_plan_without_frames_reports_the_zone_right_now() {
    let sim = sim();
    let state = sim.initial_state(1, 0).unwrap();
    let zone_live = |state: &[u8], anchor| {
        let plan = idle().watch(anchor, 4.0).encode();
        let preview = sim.preview(state, 0, &plan).unwrap();
        // It is up there, and nothing else has changed.
        let mut after = State::decode(&preview.state).unwrap();
        assert_eq!(after.players[0].watch.take().unwrap().zone.anchor, anchor);
        assert_eq!(after.encode(), state);
        preview.zone_live
    };
    assert!(!zone_live(&state, WEST));
    assert!(zone_live(&state, [-16.0, 1.6, 2.0]));
    let turned = sim
        .preview(&state, 0, &idle().turn(9000, 0).encode())
        .unwrap();
    assert!(zone_live(&turned.state, WEST));
}

#[test]
fn previews_never_fire_or_move_bullets() {
    let sim = sim();
    // Player 0 fires at player 2 until the end of the slice.
    let plans = [idle().watch([-16.0, 0.9, 2.0], 1.0), idle(), idle()];
    let state = sim.initial_state(3, 0).unwrap();
    let mut state =
        State::decode(&sim.resolve(&state, &encode_plans(&plans)).unwrap().state).unwrap();
    state.bullets.push(Bullet {
        id: 1000,
        pos: [0.0, 5.0, 0.0],
        vel: [60.0, 0.0, 0.0],
        owner: 0,
    });
    // Back in the line of fire, whether or not it died.
    state.players[2].pos = [-16.0, 0.0, 2.0];
    state.players[0].cooldown = 0;

    let plan = idle().hold(IDLE, 30).encode();
    let preview = sim.preview(&state.encode(), 0, &plan).unwrap();
    let mut after = State::decode(&preview.state).unwrap();
    // Standing still wobbles by the 1e-4 of the character controller.
    after.players[0].pos = state.players[0].pos;
    assert_eq!(after, state);
    for tick in decode_trace(&preview.trace) {
        assert!(tick.players[0].zone_live);
        assert_eq!(tick.bullets, []);
        assert_eq!(tick.events, []);
    }
}

#[test]
fn previews_neither_throw_nor_move_grenades() {
    let sim = sim();
    let state = match_of(&[player([-16.0, 0.0, 16.0], NORTH)]).encode();
    let throw = idle().throw();
    let preview = sim.preview(&state, 0, &throw.encode()).unwrap();
    assert_eq!(State::decode(&preview.state).unwrap().grenades, []);

    let flying = sim.resolve(&state, &throw.encode()).unwrap().state;
    let before = State::decode(&flying).unwrap();
    assert_eq!(before.grenades.len(), 1);
    let preview = sim.preview(&flying, 0, &forward(TICKS).encode()).unwrap();
    let after = State::decode(&preview.state).unwrap();
    assert_eq!(after.grenades, before.grenades);
    for tick in decode_trace(&preview.trace) {
        assert_eq!((tick.grenades, tick.events), (vec![], vec![]));
    }
}

#[test]
fn bad_input_is_rejected() {
    let sim = sim();
    let state = sim.initial_state(2, 0).unwrap();
    let valid = forward(2).encode();
    for player in [2, u32::MAX] {
        assert_eq!(
            sim.preview(&state, player, &valid),
            Err(SimError::BadPlayerIndex)
        );
    }
    assert_eq!(sim.preview(&state[1..], 0, &valid), Err(SimError::BadState));

    let ending_in = |frame: Frame| forward(1).hold(frame, 1).encode();
    let mut bad_flags = valid.clone();
    bad_flags[5] = 4;
    let bad_move = ending_in(Frame { forward: 2, ..IDLE });
    let fast_turn = ending_in(Frame {
        yaw_delta: TURN_CAP + 1,
        ..IDLE
    });
    let throws_twice = idle().throw().hold(FORWARD, 1).throw();
    for (plan, error) in [
        (valid[..valid.len() - 1].to_vec(), SimError::BadPlanEncoding),
        ([valid, vec![0]].concat(), SimError::BadPlanEncoding),
        (forward(TICKS + 1).encode(), SimError::PlanTooLong),
        (bad_move, SimError::PlanBadMove),
        (bad_flags, SimError::PlanBadFlags),
        (fast_turn, SimError::PlanTurnRate),
        (idle().watch([0.0; 3], 0.4).encode(), SimError::PlanBadZone),
        (
            forward(TICKS).watch([0.0; 3], 4.0).encode(),
            SimError::PlanNoTimeForZone,
        ),
        (throws_twice.encode(), SimError::PlanBadThrow),
        (forward(TICKS).turn(1, 0).encode(), SimError::PlanTooLong),
    ] {
        assert_eq!(sim.preview(&state, 0, &plan), Err(error));
    }
}
