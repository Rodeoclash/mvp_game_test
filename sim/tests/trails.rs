//! Where the others went in the last slice, as far as somebody had them in sight, and what
//! bots make of that.

mod common;

use common::{
    EAST, FORWARD, IDLE, JUMP, MAPS, NORTH, OFFICE, Plan, RIGHT, SOUTH, WEST, bullet, decode_trace,
    distance, encode_plans, forward, idle, informed_plan, match_of, play, player, sim, sim_on,
    sim_with,
};
use fps_sim::bot::Style;
use fps_sim::plan::Frame;
use fps_sim::state::{Player, State};
use fps_sim::{Sim, SimError, Trail};

/// The trace of a slice.
fn trace_of(sim: &Sim, state: &State, plans: &[Plan]) -> Vec<u8> {
    let resolved = sim.resolve(&state.encode(), &encode_plans(plans));
    resolved.unwrap().trace
}

/// Four players side by side in the open part of the arena, with nothing between them.
fn four() -> State {
    let places = [-18.0, -16.0, -14.0, -12.0];
    match_of(&places.map(|x| player([x, 0.0, 16.0], NORTH)))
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
            assert!(!trail.died && trail.first_tick == 0);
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
fn a_trail_tells_when_its_player_had_a_zone_up() {
    let sim = sim();
    let ahead = [-16.0, 1.6, 2.0];
    // Live or not.
    let plan =
        forward(60)
            .watch_during(10..25, ahead, 1.0)
            .watch_during(40..60, [-16.0, 1.6, 19.0], 2.0);
    let trace = trace_of(&sim, &four(), &[idle(), plan.clone(), forward(60), idle()]);
    let trails = sim.trails(&trace, 0).unwrap();
    let watching = |trail: &Trail| trail.watching.clone();
    let expected: Vec<bool> = (0..60).map(|tick| plan.is_up(tick)).collect();
    assert_eq!(watching(&trails[0]), expected);
    assert_eq!(watching(&trails[1]), [false; 60]);
    // Whoever stands and watches is still not shown.
    assert_eq!(trails.len(), 2);
    let stands = [idle(), idle().watch(ahead, 1.0), idle(), idle()];
    let trace = trace_of(&sim, &four(), &stands);
    assert_eq!(sim.trails(&trace, 0), Ok(vec![]));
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

/// A slow bullet that hits whoever stands at `feet` after so many ticks, or walks into it.
fn slow_bullet(feet: [f32; 3], ticks: f32) -> fps_sim::state::Bullet {
    let [x, y, z] = feet;
    let center = [x, y + 0.9, z];
    let mut bullet = bullet(0, 0, [x, y + 0.9, z - 0.4 - ticks / 60.0], center);
    bullet.vel = bullet.vel.map(|value| value / 60.0);
    bullet
}

/// Someone in the west room of the office, who looks away from the doorway to the hall, a
/// gap in the wall at x = -12, z = -1.5..0.5. The other one is in the hall, at `z`, and
/// faces south.
fn doorway(z: f32) -> State {
    match_of(&[
        player([-18.0, 0.0, -0.5], WEST),
        player([-10.0, 0.0, z], SOUTH),
    ])
}

/// Whether the way over there is in sight through the doorway: the eye is 8 m from it, and
/// the wall 6 m.
fn is_in_the_doorway(feet: [f32; 3]) -> bool {
    (-1.9..0.9).contains(&feet[2])
}

/// The trails that player 0 is shown. Checks that each is where the player was then.
fn shown(sim: &Sim, state: &State, plans: &[Plan]) -> Vec<Trail> {
    let trace = trace_of(sim, state, plans);
    let ticks = decode_trace(&trace);
    let trails = sim.trails(&trace, 0).unwrap();
    for trail in &trails {
        for (tick, feet) in ticks[trail.first_tick..].iter().zip(&trail.path) {
            assert_eq!(tick.players[trail.player].pos, <[f32; 3]>::from(*feet));
        }
    }
    trails
}

#[test]
fn whoever_goes_behind_a_wall_is_not_shown() {
    let sim = sim_on(OFFICE);
    // Along the hall, away from the doorway.
    assert_eq!(shown(&sim, &doorway(3.0), &[idle(), forward(60)]), []);
}

#[test]
fn whoever_crosses_a_doorway_is_shown_only_there() {
    let sim = sim_on(OFFICE);
    // From z = -5 to 2. It is seen behind the back, too.
    let trails = shown(&sim, &doorway(-5.0), &[idle(), forward(60)]);
    let [trail] = &trails[..] else {
        panic!("{trails:?}");
    };
    assert!(!trail.died && trail.path.len() > 10);
    assert!(trail.first_tick > 20 && trail.first_tick + trail.path.len() < 60);
    assert!(
        trail
            .path
            .iter()
            .all(|feet| is_in_the_doorway((*feet).into()))
    );
}

#[test]
fn two_glimpses_are_two_trails() {
    let sim = sim_on(OFFICE);
    // Past the doorway and back into it.
    let there_and_back = forward(40).hold(common::BACK, 20);
    let trails = shown(&sim, &doorway(-3.0), &[idle(), there_and_back]);
    let [first, second] = &trails[..] else {
        panic!("{trails:?}");
    };
    // Some ticks between them are left out.
    assert!(first.first_tick + first.path.len() + 5 < second.first_tick);
    assert_eq!(second.first_tick + second.path.len(), 60);
    for trail in [first, second] {
        assert!(
            trail
                .path
                .iter()
                .all(|feet| is_in_the_doorway((*feet).into()))
        );
    }
}

#[test]
fn a_death_is_marked_only_if_it_was_in_sight() {
    let sim = sim_on(OFFICE);
    let end_with = |z: f32| {
        let mut state = doorway(-5.0);
        state.players[1].health = 25;
        let mut bullet = slow_bullet([-10.0, 0.0, z], 0.0);
        // It waits there.
        bullet.vel = [0.0, 0.0, -1e-3];
        state.bullets = vec![bullet];
        let trails = shown(&sim, &state, &[idle(), forward(60)]);
        assert_eq!(trails.len(), 1, "{trails:?}");
        (trails[0].died, trails[0].end().z)
    };
    let (died, end) = end_with(-0.5);
    assert!(died && end < 0.0, "{end}");
    // Farther on, behind the wall. The trail ends at the edge of the doorway.
    let (died, end) = end_with(1.9);
    assert!(!died && end > 0.2, "{end}");
}

#[test]
fn the_dead_see_nothing() {
    let sim = sim();
    let mut state = four();
    state.players[0].health = 25;
    state.bullets = vec![slow_bullet(state.players[0].pos, 30.0)];
    // By somebody else.
    state.bullets[0].owner = 2;
    let plans = [idle(), forward(60), idle(), idle()];
    let trace = trace_of(&sim, &state, &plans);
    let ticks = decode_trace(&trace);
    let died_at = ticks
        .iter()
        .position(|tick| !tick.players[0].alive)
        .unwrap();
    assert!((20..40).contains(&died_at), "{died_at}");
    let trails = sim.trails(&trace, 0).unwrap();
    assert_eq!((trails.len(), trails[0].path.len()), (1, died_at));
    // The others go on seeing it.
    assert_eq!(sim.trails(&trace, 2).unwrap()[0].path.len(), 60);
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
        // Neither does a walk out of sight.
        let walked = there([16.0, 0.0, 0.0], NORTH, 100, forward(60));
        assert!(walked == expected, "{style:?}");

        // Of a walk behind its back it only knows the way.
        let behind = |health, plan: Plan| {
            let enemy = Player {
                health,
                ..player([3.0, 0.0, 13.5], WEST)
            };
            let (plan, memory, _) = after(&sim, style, &corridor(WEST, enemy), &plan);
            (plan, memory)
        };
        let walked = behind(100, forward(20));
        assert!(walked == behind(40, forward(20)), "{style:?}");
        // And nothing of who stands there.
        assert!(walked != behind(100, idle()), "{style:?}");
        assert!(behind(100, idle()) == behind(40, idle()), "{style:?}");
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
        // One walks away behind the back of the bot, or crosses a doorway there and is gone.
        let behind = corridor(WEST, player([-2.0, 0.0, 13.5], EAST));
        for mut start in [behind, doorway(-4.0)] {
            // It survives being found.
            start.players[1].health = 10_000;
            let (mut plan, mut memory, mut state) = after(&sim, style, &start, &forward(43));
            let gone_to = state.players[1].pos;
            let start = state.players[0].pos;
            // A few slices on the way there. The other one now stands still, so nothing
            // more is shown of it. Whoever does not find it may go on from there, and whoever
            // has it in sight from afar may shoot from there.
            let mut nearest = f32::INFINITY;
            for _ in 0..3 {
                let resolved = sim
                    .resolve(&state.encode(), &encode_plans(&[plan, idle()]))
                    .unwrap();
                state = State::decode(&resolved.state).unwrap();
                for tick in decode_trace(&resolved.trace) {
                    nearest = nearest.min(distance(tick.players[0].pos, gone_to));
                }
                (plan, memory) =
                    informed_plan(&sim, &resolved.state, &resolved.trace, 0, style, &memory);
            }
            assert!(
                nearest < distance(start, gone_to) - 2.0 || state.players[1].health < 10_000,
                "{style:?}: from {start:?} to {nearest} m from {gone_to:?}"
            );
        }
    }
}

#[test]
fn a_camper_watches_the_way_that_a_trail_leads() {
    // It looks north, at the wall of the corridor that it stands in. Somebody walks along
    // that to the east of it, or to the west.
    let sim = sim_on(OFFICE);
    let turned = |from, yaw| {
        let start = corridor(NORTH, player(from, yaw));
        let plan = after(&sim, Style::Camper, &start, &forward(20)).0;
        let turned: i32 = plan
            .frames
            .iter()
            .map(|frame| i32::from(frame.yaw_delta))
            .sum();
        turned
    };
    let (east, west) = (
        turned([-2.0, 0.0, 13.5], EAST),
        turned([-12.0, 0.0, 13.5], WEST),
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
