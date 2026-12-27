//! Plans that the core makes for bots.

mod common;

use common::{
    ARENA, EAST, FORWARD, IDLE, NORTH, OFFICE, Tick, WEST, bot_plan, distance, idle, match_of,
    play, player, sim_on, sim_on_with,
};
use fps_sim::SimError;
use fps_sim::bot::Style;
use fps_sim::plan::{Action, Frame};
use fps_sim::state::{Grenade, State};
use fps_sim::trace::EventKind;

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
    }
}

#[test]
fn bots_of_every_style_play_valid_matches_on_every_map() {
    for map in [OFFICE, ARENA] {
        let sim = sim_on(map);
        let mut state = State::decode(&sim.initial_state(6, 3).unwrap()).unwrap();
        let (mut shots, mut kills, mut blast_hits) = (0, 0, 0);
        let mut throws = 0;
        for _ in 0..60 {
            let bytes = state.encode();
            let plans: Vec<_> = (0..6)
                .map(|player| {
                    // Every slice another one, so that each gets into every
                    // situation.
                    let style = Style::ALL[(player + state.slice_index as usize / 10) % 5];
                    let plan = bot_plan(&sim, &bytes, player as u32, style);
                    assert_eq!(
                        plan.encode(),
                        sim.bot_plan(&bytes, player as u32, style).unwrap()
                    );
                    plan
                })
                .collect();
            throws += plans
                .iter()
                .filter(|plan| matches!(plan.action, Action::Throw(_)))
                .count();
            let (next, ticks) = play(&sim, &state, &plans);
            shots += count(&ticks, |kind| matches!(kind, EventKind::Shot { .. }));
            kills += count(&ticks, |kind| {
                matches!(kind, EventKind::Hit { killed: true, .. })
            });
            blast_hits += count(&ticks, |kind| matches!(kind, EventKind::BlastHit { .. }));
            state = next;
        }
        assert!(shots > 100 && kills > 10, "{map}");
        assert!(map == ARENA || (throws > 2 && blast_hits > 0));
    }
}

#[test]
fn plans_are_valid_whatever_the_constants() {
    for constants in [
        // No turning at all, then as fast as a plan can say.
        &[("turn_rate_deg_per_s", 0.5)][..],
        &[("turn_rate_deg_per_s", 1e9)],
        &[("zone_min_radius", 3.0), ("zone_max_radius", 3.5)],
        &[("zone_max_radius", 0.7)],
        &[
            ("grenade_reserve_fraction", 1.0),
            ("grenade_restitution", 0.0),
        ],
        &[("arena_scale", 20.0)],
        &[("arena_scale", 0.05)],
        &[("action_seconds", 0.02)],
    ] {
        let sim = sim_on_with(OFFICE, constants);
        let mut state = sim.initial_state(5, 0).unwrap();
        for _ in 0..8 {
            let plans: Vec<u8> = (0..5)
                .zip(Style::ALL)
                .flat_map(|(player, style)| {
                    let plan = sim.bot_plan(&state, player, style).unwrap();
                    assert_eq!(sim.validate_plan(&plan), Ok(()), "{constants:?} {style:?}");
                    plan
                })
                .collect();
            state = sim.resolve(&state, &plans).unwrap().state;
        }
    }
}

#[test]
fn nobody_to_fight_means_the_empty_plan() {
    let sim = sim_on(OFFICE);
    let mut state = match_of(&[player([0.0, 0.0, 4.0], NORTH), player([4.0; 3], NORTH)]);
    state.players[1].health = 0;
    for style in Style::ALL {
        for index in [0, 1] {
            let plan = sim.bot_plan(&state.encode(), index, style).unwrap();
            assert_eq!(plan, idle().encode());
        }
    }
    let bytes = state.encode();
    assert_eq!(
        sim.bot_plan(&bytes, 2, Style::Camper),
        Err(SimError::BadPlayerIndex)
    );
    assert_eq!(
        sim.bot_plan(&bytes[1..], 0, Style::Camper),
        Err(SimError::BadState)
    );
}

#[test]
fn a_camper_shoots_who_walks_through_the_doorway_it_faces() {
    // The west room opens to the hall through a gap in its wall at x = -12,
    // z = -1.5..0.5. The enemy stands behind the wall, south of it is the gap.
    let sim = sim_on(OFFICE);
    let mut state = match_of(&[
        player([-18.0, 0.0, -4.0], EAST),
        player([-10.0, 0.0, -2.5], WEST),
    ]);
    let camp = |state: &State| {
        let plan = bot_plan(&sim, &state.encode(), 0, Style::Camper);
        let walks = |frame: &Frame| (frame.forward, frame.strafe) != (0, 0);
        assert!(!plan.frames.iter().any(walks));
        plan
    };
    let (next, ticks) = play(&sim, &state, &[camp(&state), idle()]);
    assert_eq!(count(&ticks, |_| true), 0);
    state = next;

    // The camper does not know yet that the enemy is going to come.
    let sidestep = Frame { strafe: -1, ..IDLE };
    let walk = idle().hold(sidestep, 16).hold(FORWARD, 44);
    let (_, ticks) = play(&sim, &state, &[camp(&state), walk]);
    let is_hit = |kind: &EventKind| matches!(kind, EventKind::Hit { victim: 1, .. });
    assert!(count(&ticks, is_hit) > 0);
}

#[test]
fn a_sieger_throws_over_a_partition_at_who_does_not_see_it() {
    // The partition between them is 1.4 m high, too high to see the other's
    // centre from either side.
    let sim = sim_on(OFFICE);
    let mut state = match_of(&[
        player([-9.0, 0.0, 0.0], EAST),
        player([-5.0, 0.0, 0.0], WEST),
    ]);
    let plan = bot_plan(&sim, &state.encode(), 0, Style::Sieger);
    assert!(matches!(plan.action, Action::Throw(_)), "{plan:?}");
    let (next, _) = play(&sim, &state, &[plan, idle()]);
    let (_, ticks) = play(&sim, &next, &[idle(), idle()]);
    let hits = ticks.iter().flat_map(|tick| &tick.events);
    let damage: Vec<_> = hits
        .filter_map(|event| match event.kind {
            EventKind::BlastHit { victim, damage, .. } => Some((victim, damage)),
            _ => None,
        })
        .collect();
    assert!(
        damage
            .iter()
            .any(|(victim, damage)| *victim == 1 && *damage >= 40)
    );

    // Not again before it has another one, and not at someone in sight.
    let plan = bot_plan(&sim, &next.encode(), 0, Style::Sieger);
    assert!(!matches!(plan.action, Action::Throw(_)));
    state.players[1].pos = [-9.0, 0.0, 6.0];
    let plan = bot_plan(&sim, &state.encode(), 0, Style::Sieger);
    assert!(matches!(plan.action, Action::Watch(_)), "{plan:?}");
}

#[test]
fn every_bot_runs_from_a_grenade_that_would_reach_it() {
    let sim = sim_on(OFFICE);
    for style in Style::ALL {
        for (own, pos) in [
            ([-3.5, 0.0, 4.0], [-3.5, 0.05, 2.5]),
            ([-16.0, 0.0, -13.0], [-14.0, 0.05, -13.0]),
            ([4.0, 0.0, 9.5], [6.5, 0.05, 9.5]),
        ] {
            let mut state = match_of(&[player(own, NORTH), player([16.0, 0.0, 0.0], NORTH)]);
            state.grenades = vec![grenade(1, pos)];
            let plan = bot_plan(&sim, &state.encode(), 0, style);
            let (end, _) = play(&sim, &state, &[plan, idle()]);
            let (before, after) = (distance(own, pos), distance(end.players[0].pos, pos));
            assert!(
                after > before + 1.0,
                "{style:?} {own:?}: {before} to {after}"
            );
        }
    }
}

#[test]
fn nobody_spawns_in_sight_of_another_spawn_in_the_office() {
    let sim = sim_on(OFFICE);
    let bytes = sim.initial_state(8, 0).unwrap();
    let state = State::decode(&bytes).unwrap();
    for (index, viewer) in state.players.iter().enumerate() {
        let eye = [viewer.pos[0], viewer.pos[1] + 1.6, viewer.pos[2]];
        for (other, target) in state.players.iter().enumerate() {
            if other == index {
                continue;
            }
            let center = [target.pos[0], target.pos[1] + 0.9, target.pos[2]];
            let offset = [0, 1, 2].map(|axis| center[axis] - eye[axis]);
            let yaw = (-offset[0]).atan2(-offset[2]).to_degrees() * 100.0;
            let pitch = offset[1].atan2(offset[0].hypot(offset[2])).to_degrees() * 100.0;
            let turn = (yaw as i32 - viewer.yaw, pitch as i32 - viewer.pitch);
            let wall = sim.aim(&bytes, index as u32, turn.0, turn.1).unwrap();
            let wall = wall.unwrap_or_else(|| panic!("spawn {index} looks out of the level"));
            assert!(
                distance(eye, wall) < distance(eye, center) - 0.5,
                "spawn {index} sees spawn {other}"
            );
        }
    }
}
