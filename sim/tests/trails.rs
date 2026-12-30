//! Where the others went in the last slice, as everyone is shown it, and what bots make of
//! that.

mod common;

use common::{
    EAST, FORWARD, IDLE, JUMP, MAPS, NORTH, OFFICE, Plan, RIGHT, SOUTH, WEST, bullet, decode_trace,
    distance, encode_plans, forward, idle, informed_plan, match_of, play, player, sim, sim_on,
    sim_with,
};
use fps_sim::bot::Style;
use fps_sim::plan::Frame;
use fps_sim::state::{Player, State};
use fps_sim::{Sim, SimError};

/// The trace of a slice.
fn trace_of(sim: &Sim, state: &State, plans: &[Plan]) -> Vec<u8> {
    let resolved = sim.resolve(&state.encode(), &encode_plans(plans));
    resolved.unwrap().trace
}

/// Four players far from each other on the arena.
fn four() -> State {
    match_of(&[
        player([-16.0, 0.0, 16.0], NORTH),
        player([16.0, 0.0, 16.0], NORTH),
        player([-16.0, 0.0, 2.0], NORTH),
        player([16.0, 0.0, 2.0], NORTH),
    ])
}

#[test]
fn whoever_moves_is_shown_and_whoever_stands_is_not() {
    let sim = sim();
    // Player 1 walks, player 2 only turns, player 3 comes back to where it was.
    let back_again = idle().hold(FORWARD, 20).hold(common::BACK, 20);
    let plans = [forward(60), forward(60), idle().turn(9000, 0), back_again];
    let trace = trace_of(&sim, &four(), &plans);
    let ticks = decode_trace(&trace);
    let shown = |viewer| {
        let trails = sim.trails(&trace, viewer).unwrap();
        for trail in &trails {
            assert!(!trail.died);
            let path: Vec<[f32; 3]> = trail.path.iter().map(|feet| (*feet).into()).collect();
            let walked = ticks.iter().map(|tick| tick.players[trail.player].pos);
            assert_eq!(path, walked.collect::<Vec<_>>());
        }
        trails.iter().map(|trail| trail.player).collect::<Vec<_>>()
    };
    // Nobody is shown their own.
    assert_eq!(shown(0), [1, 3]);
    assert_eq!(shown(1), [0, 3]);
    assert_eq!(shown(2), [0, 1, 3]);

    assert_eq!(sim.trails(&trace, 4), Err(SimError::BadPlayerIndex));
    assert_eq!(sim.trails(&trace[1..], 0), Err(SimError::BadTrace));
    assert_eq!(sim.trails(&[], 0), Err(SimError::BadTrace));
}

#[test]
fn the_threshold_is_how_far_somebody_gets_from_where_it_began() {
    // At 7 m/s, 5 ticks after the first make 0.58 m, and 4 make 0.47 m.
    let shown = |metres, plan: Plan| {
        let sim = sim_with(&[("trail_min_distance", metres)]);
        let trace = trace_of(&sim, &four(), &[idle(), plan, idle(), idle()]);
        !sim.trails(&trace, 0).unwrap().is_empty()
    };
    assert!(shown(0.5, forward(6)) && !shown(0.5, forward(5)));
    assert!(shown(0.4, forward(5)));
    // A jump shows as well.
    assert!(shown(0.5, idle().hold(JUMP, 1)));
}

#[test]
fn a_trail_ends_where_its_player_died() {
    let sim = sim();
    let mut state = four();
    for player in &mut state.players {
        player.health = 25;
    }
    // Both walk north, and a bullet waits for each on the way. Player 2 dies on the spot.
    let ahead = |player: usize, metres: f32| {
        let [x, _, z] = state.players[player].pos;
        let mut bullet = bullet(player as u32, 0, [x, 0.9, z - metres], [x, 0.9, z]);
        bullet.vel = bullet.vel.map(|value| value / 60.0);
        bullet
    };
    let bullets = [ahead(1, 4.0), ahead(2, 0.45), ahead(3, 0.45)];
    state.bullets = bullets.to_vec();
    let plans = [idle(), forward(60), idle(), forward(60)];
    let trace = trace_of(&sim, &state, &plans);
    let died_at = |player: usize| {
        let ticks = decode_trace(&trace);
        let dead = ticks.iter().position(|tick| !tick.players[player].alive);
        dead.unwrap()
    };
    let trails = sim.trails(&trace, 0).unwrap();
    // Neither whoever stood still when it died, nor who had not got anywhere yet.
    assert_eq!(trails.len(), 1, "{trails:?}");
    assert_eq!((trails[0].player, trails[0].died), (1, true));
    assert_eq!(trails[0].path.len(), died_at(1) + 1);
    assert!((10..50).contains(&died_at(1)) && died_at(3) < 10);
}

/// Two players in the office. The first one stands in the corridor in the south.
fn corridor(yaw: i32, enemy: Player) -> State {
    match_of(&[player([-9.0, 0.0, 13.5], yaw), enemy])
}

/// Plays a slice in which the bot at index 0 stands still, and has bots of a style plan
/// before and after it. Returns the plan and the memory for the next slice, and the state
/// as that begins.
fn after(sim: &Sim, style: Style, start: &State, enemy: &Plan) -> (Plan, Vec<u8>, State) {
    let (_, memory) = informed_plan(sim, &start.encode(), &[], 0, style, &[]);
    let resolved = sim
        .resolve(&start.encode(), &encode_plans(&[idle(), enemy.clone()]))
        .unwrap();
    let (state, trace) = (resolved.state, resolved.trace);
    let (plan, memory) = informed_plan(sim, &state, &trace, 0, style, &memory);
    (plan, memory, State::decode(&state).unwrap())
}

#[test]
fn a_bot_knows_nothing_that_neither_its_view_nor_the_trails_show() {
    let sim = sim_on(OFFICE);
    for style in Style::ALL {
        // An enemy in a room to the north, who stands still or only turns. Its health,
        // its place, its view, and what it has reloaded do not matter.
        let there = |pos, yaw, health, plan: Plan| {
            let enemy = Player {
                health,
                cooldown: health as u16 / 2,
                ..player(pos, yaw)
            };
            let (plan, memory, _) = after(&sim, style, &corridor(EAST, enemy), &plan);
            (plan, memory)
        };
        let expected = there([3.0, 0.0, 9.0], NORTH, 100, idle());
        for (pos, yaw, health, plan) in [
            ([3.0, 0.0, 9.0], SOUTH, 40, idle()),
            ([16.0, 0.0, 0.0], NORTH, 100, idle()),
            ([3.0, 0.0, 9.0], NORTH, 70, idle().turn(9000, 0)),
            // Less than half a metre.
            ([16.0, 0.0, 0.0], NORTH, 100, forward(3)),
            (
                [16.0, 0.0, 0.0],
                NORTH,
                100,
                idle().watch([10.0, 1.0, 0.0], 2.0),
            ),
        ] {
            let actual = there(pos, yaw, health, plan);
            assert!(actual == expected, "{style:?} {pos:?} {yaw} {health}");
        }
        // But a walk does.
        let walked = there([16.0, 0.0, 0.0], NORTH, 100, forward(60));
        assert_ne!(walked, expected, "{style:?}");
        // Of the walk, too, it only knows the way.
        assert_eq!(there([16.0, 0.0, 0.0], NORTH, 40, forward(60)), walked);
    }
}

#[test]
fn what_nobody_can_see_of_an_enemy_in_view_is_not_known_either() {
    let sim = sim_on(OFFICE);
    let enemy = player([3.0, 0.0, 13.5], WEST);
    let rested = Player {
        banked: 60,
        cooldown: 5,
        ..enemy
    };
    for style in Style::ALL {
        let [plain, rested] = [enemy, rested]
            .map(|enemy| informed_plan(&sim, &corridor(EAST, enemy).encode(), &[], 0, style, &[]));
        assert_eq!(plain, rested, "{style:?}");
    }
}

#[test]
fn a_bot_goes_for_an_enemy_that_only_a_trail_tells_of() {
    let sim = sim_on(OFFICE);
    for style in [
        Style::Rusher,
        Style::Strafer,
        Style::Peeker,
        Style::Sieger,
        Style::Human,
    ] {
        // One comes south through the hall, or goes up through a room in the east. The
        // bot sees neither.
        for (from, yaw) in [([0.0, 0.0, 4.0], NORTH), ([16.0, 0.0, 4.0], NORTH)] {
            let start = corridor(WEST, player(from, yaw));
            let (mut plan, mut memory, mut state) = after(&sim, style, &start, &forward(60));
            let gone_to = state.players[1].pos;
            let start = state.players[0].pos;
            // A few slices on the way there. The other one now stands still, so nothing
            // more is shown of it.
            for _ in 0..3 {
                let resolved = sim
                    .resolve(&state.encode(), &encode_plans(&[plan, idle()]))
                    .unwrap();
                state = State::decode(&resolved.state).unwrap();
                (plan, memory) =
                    informed_plan(&sim, &resolved.state, &resolved.trace, 0, style, &memory);
            }
            let end = state.players[0].pos;
            assert!(
                distance(end, gone_to) < distance(start, gone_to) - 2.0,
                "{style:?}: from {start:?} to {end:?}, not to {gone_to:?}"
            );
        }
    }
}

#[test]
fn a_camper_watches_the_way_that_a_trail_leads() {
    // It looks north, at the wall of the corridor that it stands in. Somebody has gone
    // north in a room to the east of it, or to the west.
    let sim = sim_on(OFFICE);
    let turned = |from, yaw| {
        let start = corridor(NORTH, player(from, yaw));
        let plan = after(&sim, Style::Camper, &start, &forward(60)).0;
        let turned: i32 = plan
            .frames
            .iter()
            .map(|frame| i32::from(frame.yaw_delta))
            .sum();
        turned
    };
    let (east, west) = (
        turned([10.0, 0.0, 9.0], NORTH),
        turned([-18.0, 0.0, 9.0], NORTH),
    );
    assert!(east < -3000 && west > 3000, "{east} {west}");
}

#[test]
fn bots_plan_the_same_from_the_same_trails_on_every_map() {
    for map in MAPS {
        let sim = sim_on(map);
        let state = State::decode(&sim.initial_state(6, 0).unwrap()).unwrap();
        let aslant = Frame {
            yaw_delta: 100,
            ..RIGHT
        };
        let plans: Vec<Plan> = (0..6)
            .map(|player| idle().hold(IDLE, 5 * player).hold(aslant, 20))
            .collect();
        let trace = trace_of(&sim, &state, &plans);
        let (next, _) = play(&sim, &state, &plans);
        for style in Style::ALL {
            let ask = || informed_plan(&sim, &next.encode(), &trace, 2, style, &[]);
            assert_eq!(ask(), ask());
        }
    }
}
