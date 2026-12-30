//! Matches between bots.

use std::time::{Duration, Instant};

use fps_sim::bot::Style;
use fps_sim::rng::Rng;
use fps_sim::skill::Skill;
use fps_sim::state::State;
use fps_sim::{BotPlan, Sim};

use super::demo::{Demo, recorded};
use super::{Measured, Observer, Rules, STYLES, Who};
use crate::common::{self, Plan, decode_trace};

/// Of every map.
const SPAWNS: usize = 8;

/// A match to play, by the style of each player.
pub struct Match {
    pub styles: Vec<Style>,
    pub seed: u64,
}

/// A match that has been played.
pub struct Played {
    /// Of each player.
    pub frags: Vec<i32>,
    pub measured: Measured,
    /// Plans of each style, and the time they took.
    pub planning: [(u32, Duration); STYLES],
    pub demo: Option<Demo>,
}

/// The beginning of a match, with the players at spawn points that follow from the
/// seed. Bots do not know the seed, so from the same places they would play much the
/// same match every time.
fn start(sim: &Sim, count: usize, seed: u64) -> State {
    if sim.has_sides() {
        // The core does that itself, and keeps everyone on their side.
        let state = sim.initial_state(count as u32, seed);
        let state = state.expect("every map has as many");
        return State::decode(&state).expect("made by the core");
    }
    let state = sim
        .initial_state(SPAWNS as u32, seed)
        .expect("every map has as many");
    let mut state = State::decode(&state).expect("made by the core");
    let mut random = Rng(seed);
    for index in 0..count {
        let left = (SPAWNS - index) as f32;
        let other = index + (random.unit() * left) as usize;
        state.players.swap(index, other);
    }
    state.players.truncate(count);
    state
}

/// Plays a match, and records it in `demo` if there is one.
pub fn play(
    sim: &Sim,
    game: &Match,
    slices: usize,
    rules: Rules,
    skill: &Skill,
    mut demo: Option<Demo>,
) -> Played {
    let count = game.styles.len();
    let seats: Vec<Who> = game.styles.iter().copied().map(Who::Bot).collect();
    let mut observer = Observer::new(sim, rules, &seats);
    let mut planning = [(0, Duration::ZERO); STYLES];
    let mut memories = vec![Vec::new(); count];
    let mut before = if demo.is_some() {
        let state = sim.initial_state(count as u32, game.seed);
        State::decode(&state.expect("every map has as many")).expect("made by the core")
    } else {
        start(sim, count, game.seed)
    };
    let mut state = before.encode();
    let away = vec![false; count];
    // Of the slice before.
    let mut trace = Vec::new();
    for _ in 0..slices {
        let mut encoded = Vec::with_capacity(count);
        for (index, style) in game.styles.iter().enumerate() {
            let start = Instant::now();
            let BotPlan { plan, memory } = sim
                .bot_plan_with(
                    &state,
                    &trace,
                    index as u32,
                    *style,
                    skill,
                    &memories[index],
                )
                .expect("bots always have a plan");
            let (planned, time) = &mut planning[*style as usize];
            *planned += 1;
            *time += start.elapsed();
            memories[index] = memory;
            encoded.push(plan);
        }
        let resolved = sim
            .resolve(&state, &encoded.concat())
            .expect("the plans of bots are valid");
        if let Some(demo) = &mut demo {
            demo.slices.push(recorded(&encoded, resolved.hash));
        }
        let plans: Vec<Plan> = encoded
            .iter()
            .map(|plan| common::decode_plan(plan))
            .collect();
        observer.slice(&before, &plans, &decode_trace(&resolved.trace), &away);
        (state, trace) = (resolved.state, resolved.trace);
        before = State::decode(&state).expect("made by the core");
    }
    Played {
        frags: before.players.iter().map(|player| player.frags).collect(),
        measured: observer.finish(),
        planning,
        demo,
    }
}
