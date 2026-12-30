//! Plans that the core makes for bots.

mod common;

use common::{
    ARENA, CAMPUS, EAST, FORWARD, HEADQUARTERS, IDLE, MAPS, NORTH, OFFICE, Plan, SOUTH, Tick, WEST,
    bot_plan, decode_trace, distance, encode_plans, idle, informed_plan, match_of, play, player,
    remembering_plan, sim_on, sim_on_with,
};
use fps_sim::bot::Style;
use fps_sim::map::Map;
use fps_sim::plan::Frame;
use fps_sim::skill::Skill;
use fps_sim::state::{Grenade, State, state_hash};
use fps_sim::trace::EventKind;
use fps_sim::{Sim, SimError};

fn throws(plan: &Plan) -> bool {
    plan.frames.iter().any(|frame| frame.throw)
}

fn count(ticks: &[Tick], is_wanted: impl Fn(&EventKind) -> bool) -> usize {
    let events = ticks.iter().flat_map(|tick| &tick.events);
    events.filter(|event| is_wanted(&event.kind)).count()
}

/// A grenade that lies at `pos` with half a second to go.
fn grenade(owner: u8, pos: [f32; 3]) -> Grenade {
    Grenade {
        owner,
        pos,
        vel: [0.0; 3],
        angvel: [0.0; 3],
        fuse: 30,
        at_rest: true,
        wait: 2,
    }
}

/// Every bot of a match.
struct Bots {
    memories: Vec<Vec<u8>>,
    /// Of the slice before.
    trace: Vec<u8>,
}

impl Bots {
    fn new(count: usize) -> Bots {
        Bots {
            memories: vec![vec![]; count],
            trace: vec![],
        }
    }

    /// Plays the slice, and remembers how it went.
    fn play(&mut self, sim: &Sim, state: &State, plans: &[Plan]) -> (State, Vec<Tick>) {
        let resolved = sim.resolve(&state.encode(), &encode_plans(plans)).unwrap();
        self.trace = resolved.trace;
        let state = State::decode(&resolved.state).unwrap();
        (state, decode_trace(&self.trace))
    }

    /// The plans for a slice. Player `index` plays `style_of(index)`.
    fn plan(&mut self, sim: &Sim, state: &State, style_of: impl Fn(usize) -> Style) -> Vec<Plan> {
        let bytes = state.encode();
        let plan = |(index, memory): (usize, &mut Vec<u8>)| {
            let style = style_of(index);
            let (plan, new_memory) =
                informed_plan(sim, &bytes, &self.trace, index as u32, style, memory);
            assert!(!new_memory.is_empty());
            *memory = new_memory;
            plan
        };
        self.memories.iter_mut().enumerate().map(plan).collect()
    }
}

#[test]
fn bots_of_every_style_play_valid_matches_on_every_map() {
    for map in MAPS {
        let sim = sim_on(map);
        let mut state = State::decode(&sim.initial_state(6, 3).unwrap()).unwrap();
        let (mut bots, mut again) = (Bots::new(6), Bots::new(6));
        let (mut shots, mut kills, mut blast_hits) = (0, 0, 0);
        let (mut throwers, mut bursts, mut heights) = (0, 0, [0; 2]);
        // By style, the plans with windows, with some time without one, and with a kept one.
        let mut habits = [[0; 3]; Style::ALL.len()];
        for slice in 0..60 {
            // Every ten slices another one, so that each gets into every situation.
            let style_of = |player| Style::ALL[(player + slice / 10) % Style::ALL.len()];
            let plans = bots.plan(&sim, &state, style_of);
            assert_eq!(plans, again.plan(&sim, &state, style_of));
            assert_eq!(bots.memories, again.memories);
            throwers += plans.iter().filter(|plan| throws(plan)).count();
            for (player, plan) in plans.iter().enumerate() {
                let habits = &mut habits[(player + slice / 10) % Style::ALL.len()];
                habits[0] += usize::from(!plan.windows.is_empty());
                habits[1] += usize::from((0..60).any(|tick| !plan.is_up(tick)));
                habits[2] += usize::from(plan.windows.iter().any(|window| window.kept));
            }
            let (next, ticks) = bots.play(&sim, &state, &plans);
            for (tick, record) in ticks.iter().enumerate() {
                for event in &record.events {
                    if matches!(event.kind, EventKind::Shot { .. }) {
                        assert!(plans[usize::from(event.owner)].is_up(tick));
                    }
                }
            }
            again.trace.clone_from(&bots.trace);
            shots += count(&ticks, |kind| matches!(kind, EventKind::Shot { .. }));
            kills += count(&ticks, |kind| {
                matches!(kind, EventKind::Hit { killed: true, .. })
            });
            blast_hits += count(&ticks, |kind| matches!(kind, EventKind::BlastHit { .. }));
            let points = ticks.iter().flat_map(|tick| &tick.players);
            for point in points {
                bursts += usize::from(point.burst);
                heights[usize::from(point.pos[1] > 2.5)] += 1;
            }
            state = next;
        }
        for (style, [watched, ran, kept]) in Style::ALL.iter().zip(habits) {
            println!("{map} {style:?}: {watched} with a zone, {ran} not always, {kept} kept");
            assert!(watched > 0, "{map} {style:?}");
            // The camper always has one up, and lets it be while nothing changes.
            if *style == Style::Camper {
                assert!(ran == 0 && kept > 0, "{map}: {ran} {kept}");
            } else {
                assert!(ran > 0, "{map} {style:?}");
            }
        }
        assert!(
            // Whoever watches banks nothing.
            shots > 50 && kills > 5 && bursts > 30,
            "{map}: {shots} shots, {kills} kills, {bursts} bursts"
        );
        assert!(
            throwers > 0 && (map == CAMPUS || blast_hits > 0),
            "{map}: {throwers} throws, {blast_hits} hits"
        );
        assert!(
            // On the headquarters see the test below, as it takes longer to get up there.
            [OFFICE, HEADQUARTERS].contains(&map) || heights.iter().all(|ticks| *ticks > 500),
            "{map}: {heights:?}"
        );
    }
}

#[test]
fn bots_get_around_the_headquarters() {
    // As in the game.
    let sim = sim_on_with(
        HEADQUARTERS,
        &[
            ("move_speed", 10.5),
            ("turn_rate_deg_per_s", 720.0),
            ("bullet_speed", 400.0),
            ("bullet_damage", 40.0),
        ],
    );
    // By storey, row, and column, the ticks that somebody was in each 5 m of the lot.
    let mut visits = [[[0; 22]; 12]; 3];
    let mut kills = [0; 3];
    for (count, seed) in [(2, 1), (2, 2), (2, 3), (4, 4), (6, 5)] {
        let mut state = State::decode(&sim.initial_state(count as u32, seed).unwrap()).unwrap();
        let mut bots = Bots::new(count);
        for _ in 0..80 {
            // All but the camper.
            let style_of = |player| Style::ALL[1 + (player + seed as usize) % 6];
            let plans = bots.plan(&sim, &state, style_of);
            let (next, ticks) = bots.play(&sim, &state, &plans);
            let storey = |pos: [f32; 3]| ((pos[1] + 0.5) / 4.0) as usize;
            for point in ticks.iter().flat_map(|tick| &tick.players) {
                let [x, _, z] = point.pos;
                let (row, column) = ((z + 30.0) / 5.0, (x + 55.0) / 5.0);
                visits[storey(point.pos)][row as usize][column as usize] += 1;
            }
            for tick in &ticks {
                for event in &tick.events {
                    if let EventKind::Hit { killed: true, .. } = event.kind {
                        kills[storey(tick.players[usize::from(event.owner)].pos)] += 1;
                    }
                }
            }
            state = next;
        }
    }
    for storey in visits {
        println!();
        for row in storey {
            println!("{}", row.map(|ticks| format!("{ticks:>5}")).concat());
        }
    }
    println!("kills by the storey of the shooter: {kills:?}");
    // The objective room, and the stairs of both sides.
    assert!(visits[2][4][10] + visits[2][4][11] > 200);
    let is_used = |columns: std::ops::Range<usize>| {
        let rows = visits[1].iter();
        rows.flat_map(|row| &row[columns.clone()]).sum::<i32>() > 200
    };
    assert!(is_used(6..11) && is_used(11..16));
}

#[test]
fn plans_are_valid_whatever_the_constants() {
    for constants in [
        // No turning at all, then as fast as a plan can say.
        &[("turn_rate_deg_per_s", 0.5)][..],
        &[("turn_rate_deg_per_s", 1e9)],
        &[("burst_factor", 1.0)],
        &[("burst_factor", 50.0)],
        &[("zone_min_radius", 3.0), ("zone_max_radius", 3.5)],
        &[("zone_max_radius", 0.7)],
        // Gone off within the slice, and long after it.
        &[("grenade_fuse_ticks", 20.0)],
        &[
            ("grenade_fuse_ticks", 300.0),
            ("grenade_cooldown_slices", 0.0),
        ],
        &[("watch_move_factor", 1.0), ("aim_settle_ticks", 0.0)],
        &[("watch_move_factor", 0.01), ("aim_settle_ticks", 900.0)],
        &[("action_seconds", 1.5)],
        &[("arena_scale", 20.0)],
        &[("arena_scale", 0.05)],
        &[("action_seconds", 0.02)],
    ] {
        for map in [OFFICE, CAMPUS] {
            let sim = sim_on_with(map, constants);
            let bytes = sim.initial_state(6, 0).unwrap();
            let mut state = State::decode(&bytes).unwrap();
            let mut bots = Bots::new(6);
            for _ in 0..8 {
                // All but the camper.
                let plans = bots.plan(&sim, &state, |player| Style::ALL[player + 1]);
                state = bots.play(&sim, &state, &plans).0;
            }
        }
    }
}

#[test]
fn the_dead_do_nothing() {
    let sim = sim_on(OFFICE);
    let mut state = match_of(&[player([0.0, 0.0, 4.0], NORTH), player([4.0; 3], NORTH)]);
    state.players[1].health = 0;
    let bytes = state.encode();
    for style in Style::ALL {
        let answer = sim.bot_plan(&bytes, &[], 1, style, &[]).unwrap();
        assert_eq!(answer.plan, idle().encode());
    }
    assert_eq!(
        sim.bot_plan(&bytes, &[], 2, Style::Camper, &[]),
        Err(SimError::BadPlayerIndex)
    );
    assert_eq!(
        sim.bot_plan(&bytes[1..], &[], 0, Style::Camper, &[]),
        Err(SimError::BadState)
    );
}

/// The slice after the first one, for a bot that has seen `before` at the beginning of
/// that. Returns its plan for `now`.
fn next_plan(sim: &Sim, style: Style, before: &State, now: &State) -> Plan {
    let memory = remembering_plan(sim, &before.encode(), 0, style, &[]).1;
    let now = State {
        slice_index: before.slice_index + 1,
        ..now.clone()
    };
    remembering_plan(sim, &now.encode(), 0, style, &memory).0
}

/// Two players in the office. The first one stands in the corridor in the south.
fn corridor(yaw: i32, enemy: [f32; 3]) -> State {
    match_of(&[player([-9.0, 0.0, 13.5], yaw), player(enemy, NORTH)])
}

/// 12 m to the east of the first player of [`corridor`].
const IN_THE_EAST: [f32; 3] = [3.0, 0.0, 13.5];
/// Behind the wall north of the corridor.
const BEHIND_THE_WALL: [f32; 3] = [3.0, 0.0, 9.0];

/// Whether the plan has a zone up at some time, within so many metres of the middle of the
/// body of someone at `feet`.
fn watches_within(metres: f32, plan: &Plan, feet: [f32; 3]) -> bool {
    let middle = [feet[0], feet[1] + 0.9, feet[2]];
    let mut windows = plan.windows.iter();
    windows.any(|window| distance(window.zone.anchor, middle) < metres)
}

fn watches(plan: &Plan, feet: [f32; 3]) -> bool {
    watches_within(0.01, plan, feet)
}

#[test]
fn a_bot_knows_nothing_of_an_enemy_behind_it_or_behind_a_wall() {
    let sim = sim_on(OFFICE);
    for style in Style::ALL {
        let ask = |yaw, enemy, frags| {
            let mut state = corridor(yaw, enemy);
            state.players[1].frags = frags;
            // Nor of what an enemy does whom it does not see.
            state.players[1].banked = 7 * frags as u16;
            let mut grenade = grenade(1, enemy);
            grenade.pos[1] = 0.05;
            state.grenades = vec![grenade];
            sim.bot_plan(&state.encode(), &[], 0, style, &[]).unwrap()
        };
        // It looks along the corridor to the west.
        let nobody = ask(WEST, BEHIND_THE_WALL, 0);
        assert_eq!(ask(WEST, IN_THE_EAST, 0), nobody, "{style:?}");
        assert_eq!(ask(WEST, [-7.0, 0.0, 13.5], 0), nobody, "{style:?}");
        // And to the east.
        let nobody = ask(EAST, BEHIND_THE_WALL, 0);
        assert_eq!(ask(EAST, [3.0, 0.0, 0.0], 0), nobody, "{style:?}");
        // There it sees one.
        assert_ne!(ask(EAST, IN_THE_EAST, 0).plan, nobody.plan, "{style:?}");
    }
}

#[test]
fn a_bot_deals_with_an_enemy_as_soon_as_it_is_within_45_degrees_of_its_view() {
    let sim = sim_on(OFFICE);
    for style in Style::ALL {
        for (off, is_seen) in [(4300, true), (-4300, true), (4700, false), (-4700, false)] {
            let state = corridor((EAST + off).rem_euclid(36000), IN_THE_EAST);
            let plan = bot_plan(&sim, &state.encode(), 0, style);
            // A human one does not aim as well.
            let within = if style == Style::Human { 2.0 } else { 0.01 };
            let reacts = watches_within(within, &plan, IN_THE_EAST);
            assert_eq!(reacts, is_seen, "{style:?} {off}: {plan:?}");
        }
    }
}

#[test]
fn a_bot_goes_to_where_it_last_saw_an_enemy() {
    let sim = sim_on(OFFICE);
    let before = corridor(EAST, IN_THE_EAST);
    for style in [Style::Rusher, Style::Strafer, Style::Peeker] {
        // Wherever the enemy is now, out of sight.
        let plans = [BEHIND_THE_WALL, [-16.0, 0.0, 0.0]]
            .map(|enemy| next_plan(&sim, style, &before, &corridor(EAST, enemy)));
        assert_eq!(plans[0], plans[1]);
        // It walks there, and watches the place on the way.
        let (end, _) = play(
            &sim,
            &corridor(EAST, BEHIND_THE_WALL),
            &[plans[0].clone(), idle()],
        );
        let (from, to) = (before.players[0].pos, end.players[0].pos);
        let closer = distance(from, IN_THE_EAST) - distance(to, IN_THE_EAST);
        assert!(closer > 2.0, "{style:?} {to:?}");
    }
    // Also when it has turned away since, which a bot without a memory would not.
    let away = corridor(WEST, BEHIND_THE_WALL);
    let plan = next_plan(&sim, Style::Camper, &before, &away);
    let (end, _) = play(&sim, &away, &[plan, idle()]);
    let off = (end.players[0].yaw - EAST).abs();
    assert!(off < 1000, "{off}");
}

#[test]
fn a_bot_that_is_hurt_by_somebody_it_does_not_see_turns_around() {
    let sim = sim_on(OFFICE);
    let before = corridor(WEST, IN_THE_EAST);
    let mut hurt = before.clone();
    hurt.players[0].health = 75;
    // A human one thinks about where the shot came from instead.
    for style in &Style::ALL[..6] {
        let style = *style;
        let plan = next_plan(&sim, style, &before, &hurt);
        let (end, ticks) = play(&sim, &hurt, &[plan, idle()]);
        assert_eq!(end.players[0].yaw, EAST, "{style:?}");
        // The zone that it has time for reaches the one who shot at it.
        assert!(
            count(&ticks, |kind| matches!(
                kind,
                EventKind::Hit { victim: 1, .. }
            )) > 0,
            "{style:?}"
        );
        // Not if it is well, nor if it knows whom to deal with.
        let plan = next_plan(&sim, style, &before, &before);
        assert_ne!(plan, next_plan(&sim, style, &before, &hurt), "{style:?}");
    }
    let facing = corridor(EAST, IN_THE_EAST);
    let mut hurt = facing.clone();
    hurt.players[0].health = 75;
    for style in &Style::ALL[..5] {
        assert!(watches(
            &next_plan(&sim, *style, &facing, &hurt),
            IN_THE_EAST
        ));
    }
}

#[test]
fn a_bot_that_sees_nobody_patrols_the_whole_map() {
    for map in MAPS {
        // Faster than usual, so that it does not take as long.
        let sim = sim_on_with(map, &[("move_speed", 14.0)]);
        let spawns = State::decode(&sim.initial_state(8, 0).unwrap()).unwrap();
        for style in [Style::Rusher, Style::Adaptive] {
            let mut state = match_of(&spawns.players[..1]);
            let mut bots = Bots::new(1);
            // The marks for the first side, if the map has any.
            let zones = Map::parse(common::map(map), 1.0).unwrap().zones;
            let zones = zones.iter().filter(|zone| zone.name != "extract_1");
            let mut unseen: Vec<_> = zones
                .map(|zone| {
                    let middle = |axis: usize| (zone.min[axis] + zone.max[axis]) / 2.0;
                    [middle(0), zone.min[1], middle(2)]
                })
                .collect();
            if unseen.is_empty() {
                unseen = spawns.players.iter().map(|player| player.pos).collect();
            }
            // Enough to go everywhere once.
            for _ in 0..120 {
                let plans = bots.plan(&sim, &state, |_| style);
                let (next, ticks) = bots.play(&sim, &state, &plans);
                unseen.retain(|spawn| {
                    let mut points = ticks.iter().map(|tick| tick.players[0].pos);
                    !points.any(|pos| distance(pos, *spawn) < 3.5)
                });
                state = next;
                if unseen.is_empty() {
                    break;
                }
            }
            // On both floors, if there are two.
            assert!(unseen.is_empty(), "{map} {style:?}: never at {unseen:?}");
        }
    }
}

#[test]
fn a_camper_shoots_who_walks_through_the_doorway_it_faces() {
    // The west room opens to the hall through a gap in its wall at x = -12,
    // z = -1.5..0.5. The enemy was in the gap, and now stands behind the wall north of
    // it.
    let sim = sim_on(OFFICE);
    let at = |enemy| match_of(&[player([-18.0, 0.0, -4.0], 25000), player(enemy, WEST)]);
    let hidden = at([-10.0, 0.0, -2.5]);
    let plan = next_plan(&sim, Style::Camper, &at([-11.0, 0.0, -0.5]), &hidden);
    let walks = |frame: &Frame| (frame.forward, frame.strafe) != (0, 0);
    assert!(!plan.frames.iter().any(walks));

    // The camper does not know yet that the enemy is going to come.
    let sidestep = Frame { strafe: -1, ..IDLE };
    let walk = idle().hold(sidestep, 16).hold(FORWARD, 44);
    let (_, ticks) = play(&sim, &hidden, &[plan, walk]);
    let is_hit = |kind: &EventKind| matches!(kind, EventKind::Hit { victim: 1, .. });
    assert!(count(&ticks, is_hit) > 0);
}

#[test]
fn a_sieger_throws_at_who_does_not_look_its_way() {
    let sim = sim_on(OFFICE);
    // The enemy looks away, east.
    let mut state = corridor(EAST, IN_THE_EAST);
    state.players[1].yaw = EAST;
    let plan = bot_plan(&sim, &state.encode(), 0, Style::Sieger);
    assert!(throws(&plan) && !plan.windows.is_empty(), "{plan:?}");
    // Without its zone, which would be faster.
    let plan = Plan {
        windows: vec![],
        ..plan
    };
    let (next, _) = play(&sim, &state, &[plan, idle()]);
    let (_, ticks) = play(&sim, &next, &[idle(), idle()]);
    let hits = ticks.iter().flat_map(|tick| &tick.events);
    let damage: Vec<_> = hits
        .filter_map(|event| match event.kind {
            EventKind::BlastHit { victim, damage, .. } => Some((victim, damage)),
            _ => None,
        })
        .collect();
    let is_worth_it = |(victim, damage): &(u8, u32)| *victim == 1 && *damage >= 40;
    assert!(damage.iter().any(is_worth_it), "{damage:?}");

    // Not again before it has another one, and not at someone who faces it.
    assert!(!throws(&bot_plan(&sim, &next.encode(), 0, Style::Sieger)));
    let mut facing = state.clone();
    facing.players[1].yaw = WEST;
    assert!(!throws(&bot_plan(&sim, &facing.encode(), 0, Style::Sieger)));
    // But at where it has just seen one.
    let mut gone = state.clone();
    gone.players[1].pos = BEHIND_THE_WALL;
    assert!(throws(&next_plan(&sim, Style::Sieger, &state, &gone)));

    // Not at someone who was last seen on the way to somewhere else: across the doorway of
    // the room that it stands in.
    let start = match_of(&[
        player([-18.0, 0.0, -0.5], WEST),
        player([-10.0, 0.0, -4.0], SOUTH),
    ]);
    let plans = [idle(), common::forward(60)];
    let resolved = sim.resolve(&start.encode(), &encode_plans(&plans));
    let resolved = resolved.unwrap();
    let style = Style::Sieger;
    let (plan, _) = informed_plan(&sim, &resolved.state, &resolved.trace, 0, style, &[]);
    assert!(!throws(&plan), "{plan:?}");
}

#[test]
fn every_bot_runs_from_a_grenade_that_it_sees() {
    let sim = sim_on(OFFICE);
    for style in Style::ALL {
        for (own, yaw, pos) in [
            ([-3.5, 0.0, 4.0], NORTH, [-3.5, 0.05, 1.0]),
            ([-16.0, 0.0, -13.0], EAST, [-13.0, 0.05, -13.0]),
            ([4.0, 0.0, 9.5], EAST, [6.5, 0.05, 9.5]),
        ] {
            let far = player([16.0, 0.0, 0.0], NORTH);
            let run = |yaw, owner| {
                let mut state = match_of(&[player(own, yaw), far]);
                state.grenades = vec![grenade(owner, pos)];
                let plan = bot_plan(&sim, &state.encode(), 0, style);
                let (_, ticks) = play(&sim, &state, &[plan.clone(), idle()]);
                // The blast comes with the 30th tick.
                (distance(ticks[28].players[0].pos, pos), plan)
            };
            // It also knows of its own if it does not see that.
            for (yaw, owner) in [(yaw, 1), (yaw, 0), (yaw + SOUTH, 0)] {
                let (before, after) = (distance(own, pos), run(yaw % 36000, owner).0);
                assert!(
                    after > before + 0.8,
                    "{style:?} {own:?}: {before} to {after}"
                );
            }
            // But of nobody else's.
            let mut quiet = match_of(&[player(own, (yaw + SOUTH) % 36000), far]);
            quiet.grenades.clear();
            let expected = bot_plan(&sim, &quiet.encode(), 0, style);
            assert_eq!(run((yaw + SOUTH) % 36000, 1).1, expected);
        }
    }
}

#[test]
fn a_bot_goes_on_once_the_grenade_has_gone_off() {
    let sim = sim_on(OFFICE);
    let mut state = match_of(&[
        player([-3.5, 0.0, 4.0], NORTH),
        player([16.0, 0.0, 0.0], NORTH),
    ]);
    state.grenades = vec![Grenade {
        fuse: 5,
        ..grenade(1, [-3.5, 0.05, 0.0])
    }];
    let plan = bot_plan(&sim, &state.encode(), 0, Style::Rusher);
    assert!(plan.frames.len() > 50, "{}", plan.frames.len());
}

/// A memory after some slices of a match, and the state that it goes with.
fn experienced(sim: &Sim) -> (State, Vec<u8>) {
    let mut state = State::decode(&sim.initial_state(3, 1).unwrap()).unwrap();
    let mut bots = Bots::new(3);
    let style_of = |player| [Style::Adaptive, Style::Peeker, Style::Rusher][player];
    for _ in 0..25 {
        let plans = bots.plan(sim, &state, style_of);
        state = bots.play(sim, &state, &plans).0;
    }
    (state, bots.memories.swap_remove(0))
}

#[test]
fn a_memory_is_kept_while_nothing_new_happens() {
    let sim = sim_on(CAMPUS);
    let (state, memory) = experienced(&sim);
    let ask = |memory: &[u8]| remembering_plan(&sim, &state.encode(), 0, Style::Adaptive, memory);
    let (plan, updated) = ask(&memory);
    assert_eq!(updated.len(), memory.len());
    // Once it has learned from a state, that state teaches it nothing more.
    assert_eq!(ask(&updated), (plan, updated.clone()));
    // And it is worth something.
    assert_ne!(ask(&[]).1, updated);
}

#[test]
fn a_memory_that_makes_no_sense_counts_as_empty() {
    let sim = sim_on(OFFICE);
    let (state, memory) = experienced(&sim);
    let ask = |player, memory: &[u8]| {
        remembering_plan(&sim, &state.encode(), player, Style::Adaptive, memory)
    };
    let fresh = ask(0, &[]);
    assert_ne!(ask(0, &memory).1, fresh.1);
    for index in 0..memory.len() {
        let mut damaged = memory.clone();
        damaged[index] ^= 0x10;
        assert_eq!(ask(0, &damaged), fresh, "byte {index}");
    }
    for len in [1, 7, 8, 9, 19, memory.len() - 1] {
        assert_eq!(ask(0, &memory[..len]), fresh, "{len} bytes");
    }
    assert_eq!(ask(0, &[&memory[..], &[0]].concat()), fresh);

    // Whole, but of another version, or with a seat that does not exist.
    let forge = |index: usize, value: u8| {
        let mut forged = memory[..memory.len() - 8].to_vec();
        forged[index] = value;
        forged.extend(state_hash(&forged).to_le_bytes());
        ask(0, &forged)
    };
    for (index, value) in [(0, 3), (2, 9)] {
        assert_eq!(forge(index, value), fresh, "{value} at {index}");
    }
    // A tactic and a target that do not exist: it forgets what it has learned, but not
    // what it has seen.
    let lessons = 33 + 22 * 3;
    let without = forge(lessons, 8);
    assert_eq!(forge(lessons + 1, 3), without);
    assert_ne!(without, fresh);
    assert_ne!(without, ask(0, &memory));
    // Somebody else's, and that of a match with more players.
    assert_eq!(ask(1, &memory), ask(1, &[]));
    let mut smaller = state.clone();
    smaller.players.pop();
    smaller.bullets.clear();
    smaller.grenades.clear();
    let ask = |memory: &[u8]| remembering_plan(&sim, &smaller.encode(), 0, Style::Adaptive, memory);
    assert_eq!(ask(&memory), ask(&[]));
}

/// Whether someone who stands at `from` sees anything of one who stands at `to`.
fn sees(sim: &Sim, from: [f32; 3], to: [f32; 3]) -> bool {
    let shows = |height: f32| sees_point(sim, from, [to[0], to[1] + height, to[2]]);
    [0.9, 1.25, 1.6].into_iter().any(shows)
}

fn sees_point(sim: &Sim, from: [f32; 3], center: [f32; 3]) -> bool {
    let eye = [from[0], from[1] + 1.6, from[2]];
    let offset = [0, 1, 2].map(|axis| center[axis] - eye[axis]);
    let yaw = (-offset[0]).atan2(-offset[2]).to_degrees() * 100.0;
    let pitch = offset[1].atan2(offset[0].hypot(offset[2])).to_degrees() * 100.0;
    let state = match_of(&[player(from, NORTH)]).encode();
    let wall = sim.aim(&state, 0, yaw as i32, pitch as i32).unwrap();
    wall.is_none_or(|wall| distance(eye, wall) > distance(eye, center) - 0.5)
}

#[test]
fn nobody_spawns_in_sight_of_another_spawn() {
    // On the headquarters nobody sees one of the other side either, which is what counts
    // once there are teams.
    for map in [OFFICE, CAMPUS, HEADQUARTERS] {
        let sim = sim_on(map);
        let state = State::decode(&sim.initial_state(8, 0).unwrap()).unwrap();
        for (index, viewer) in state.players.iter().enumerate() {
            for (other, target) in state.players.iter().enumerate() {
                assert!(
                    index == other || !sees(&sim, viewer.pos, target.pos),
                    "{map}: spawn {index} sees spawn {other}"
                );
            }
        }
    }
}

/// Whether a shot by someone who stands at `from` hits one who stands at `to`.
fn hits(sim: &Sim, from: [f32; 3], to: [f32; 3]) -> bool {
    let (x, z) = (to[0] - from[0], to[2] - from[2]);
    let yaw = ((-x).atan2(-z).to_degrees() * 100.0) as i32;
    let state = match_of(&[player(from, yaw.rem_euclid(36000)), player(to, NORTH)]);
    let watch = idle().watch([to[0], to[1] + 0.9, to[2]], 1.0);
    let (_, ticks) = play(sim, &state, &[watch, idle()]);
    let is_hit = |kind: &EventKind| matches!(kind, EventKind::Hit { victim: 1, .. });
    count(&ticks, is_hit) >= 4
}

#[test]
fn the_floors_of_the_campus_are_in_each_others_line_of_fire() {
    let sim = sim_on(CAMPUS);
    for (above, below) in [
        // From the gallery into the lobby.
        ([-5.7, 3.5, 2.0], [3.5, 0.0, 6.5]),
        ([-3.0, 3.5, -8.7], [2.0, 0.0, 6.5]),
        // From the balcony over the forecourt to the parked cars.
        ([3.0, 3.5, 14.3], [8.0, 0.0, 26.0]),
        // Through the windows of the upper floor, on two sides.
        ([-16.5, 3.5, 11.3], [-20.0, 0.0, 26.0]),
        ([-19.3, 3.5, 1.5], [-33.0, 0.0, 3.0]),
    ] {
        for (from, to) in [(above, below), (below, above)] {
            assert!(sees(&sim, from, to), "{from:?} does not see {to:?}");
            assert!(hits(&sim, from, to), "{from:?} does not hit {to:?}");
        }
    }
}

#[test]
fn the_campus_has_sightlines_of_every_length() {
    let sim = sim_on(CAMPUS);
    for (from, to, metres) in [
        // Along the forecourt, along the side of the building, and in a room.
        ([-27.0, 0.0, 14.8], [27.0, 0.0, 14.8], 50.0),
        ([-21.0, 0.0, -17.0], [-21.0, 0.0, 16.0], 30.0),
        ([-19.0, 0.0, 7.0], [-15.0, 0.0, 3.0], 5.0),
    ] {
        assert!(distance(from, to) > metres);
        assert!(sees(&sim, from, to), "{from:?} does not see {to:?}");
    }
}

#[test]
fn a_perch_over_the_lobby_is_used_by_an_adaptive_bot() {
    // Whoever has seen the match so far, the bot on the gallery fights the one below
    // it: it shoots, and does not run down.
    let sim = sim_on(CAMPUS);
    let state = match_of(&[
        player([-6.0, 3.5, 2.0], EAST),
        player([3.5, 0.0, 6.5], WEST),
    ]);
    let plan = bot_plan(&sim, &state.encode(), 0, Style::Adaptive);
    let (end, ticks) = play(&sim, &state, &[plan, idle()]);
    assert!(
        count(&ticks, |kind| matches!(
            kind,
            EventKind::Hit { victim: 1, .. }
        )) > 0
    );
    assert!(end.players[0].pos[1] > 3.4);
}

#[test]
fn an_adaptive_bot_beats_the_plain_styles() {
    // Both sides of a short match against each. Any one of them is too short to say
    // much, but all of them together are not. The camper wins its own, as whoever comes
    // to it has no zone up on the way.
    let sim = sim_on_with(ARENA, &QUICK);
    let mut frags = [0; 2];
    for plain in &Style::ALL[..5] {
        for adaptive in [0, 1] {
            let mut state = State::decode(&sim.initial_state(2, 4).unwrap()).unwrap();
            let mut bots = Bots::new(2);
            for _ in 0..30 {
                let style_of = |player| {
                    if player == adaptive {
                        Style::Adaptive
                    } else {
                        *plain
                    }
                };
                let plans = bots.plan(&sim, &state, style_of);
                state = bots.play(&sim, &state, &plans).0;
            }
            frags[0] += state.players[adaptive].frags;
            frags[1] += state.players[1 - adaptive].frags;
        }
    }
    assert!(2 * frags[0] > 3 * frags[1], "{frags:?}");
}

/// The constants of the test config with slices as long and fights as quick as in the game.
const QUICK: [(&str, f64); 6] = [
    ("action_seconds", 1.5),
    ("grenade_fuse_ticks", 135.0),
    ("turn_rate_deg_per_s", 720.0),
    ("move_speed", 10.5),
    ("bullet_speed", 400.0),
    ("bullet_damage", 40.0),
];

#[test]
fn a_human_bot_beats_each_of_the_plain_styles() {
    let sim = sim_on_with(ARENA, &QUICK);
    for plain in &Style::ALL[..5] {
        let mut frags = [0; 2];
        for seed in 0..12 {
            // From other places every time, and from both sides.
            let human = seed % 2;
            let mut state = State::decode(&sim.initial_state(8, 0).unwrap()).unwrap();
            let places = [[0, 3], [1, 6], [2, 7], [3, 1], [4, 0], [5, 2]][seed / 2];
            state.players = places.map(|place| state.players[place]).to_vec();
            let mut bots = Bots::new(2);
            for _ in 0..30 {
                let style_of = |player| {
                    if player == human {
                        Style::Human
                    } else {
                        *plain
                    }
                };
                let plans = bots.plan(&sim, &state, style_of);
                state = bots.play(&sim, &state, &plans).0;
            }
            frags[0] += state.players[human].frags;
            frags[1] += state.players[1 - human].frags;
        }
        println!("{plain:?} {frags:?}");
        assert!(frags[0] > frags[1], "{plain:?} {frags:?}");
    }
}

#[test]
fn a_human_bot_of_less_skill_is_slower_to_react() {
    let sim = sim_on(OFFICE);
    // It sees somebody who has not been there before.
    let state = corridor(EAST - 1500, IN_THE_EAST).encode();
    let [novice, average, expert] = Skill::PRESETS.map(|(_, skill)| {
        let answer = sim
            .bot_plan_with(&state, &[], 0, Style::Human, &skill, &[])
            .unwrap();
        assert_eq!(sim.validate_plan(&state, 0, &answer.plan), Ok(()));
        let frames = common::decode_plan(&answer.plan).frames;
        frames.iter().take_while(|frame| **frame == IDLE).count()
    });
    assert!(
        novice > average && average > expert && expert > 0,
        "{novice} {average} {expert}"
    );
    // Rooms play with the average.
    assert_eq!(
        sim.bot_plan(&state, &[], 0, Style::Human, &[]),
        sim.bot_plan_with(&state, &[], 0, Style::Human, &Skill::AVERAGE, &[])
    );
}

#[test]
fn a_human_bot_does_not_know_what_goes_on_out_of_its_view() {
    let sim = sim_on(OFFICE);
    // Four slices in which an enemy, who was in view at first, goes one way or another.
    let after = |places: [[f32; 3]; 3], health| {
        let mut memory = vec![];
        let mut plans = vec![];
        for (slice, enemy) in [IN_THE_EAST].into_iter().chain(places).enumerate() {
            let mut state = corridor(EAST, enemy);
            state.slice_index = slice as u32;
            if slice > 0 {
                state.players[1].health = health;
                state.players[1].banked = health as u16 / 2;
                state.rng = fps_sim::rng::Rng(health.into());
                state.grenades = vec![Grenade {
                    wait: 2,
                    ..grenade(1, [16.0, 0.05, -16.0])
                }];
            }
            let (plan, new_memory) =
                remembering_plan(&sim, &state.encode(), 0, Style::Human, &memory);
            memory = new_memory;
            plans.push(plan);
        }
        (plans, memory)
    };
    let still = after([BEHIND_THE_WALL; 3], 100);
    let gone = after([BEHIND_THE_WALL, [0.0, 0.0, 0.0], [16.0, 0.0, 0.0]], 40);
    assert!(still == gone);
}
