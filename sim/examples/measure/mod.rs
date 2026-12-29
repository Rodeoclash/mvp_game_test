//! What `selfplay` and `demostats` measure of a match, whoever plays it. Both include
//! it next to `tests/common`, and so do the tests in `tests/measure.rs`.
#![allow(dead_code, reason = "each program uses only part of this module")]

pub mod demo;
pub mod fights;
pub mod habits;
pub mod play;
pub mod predict;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use fps_sim::Sim;
use fps_sim::bot::Style;
use fps_sim::skill::Skill;
use fps_sim::state::State;
use serde_json::{Map, Value};

use crate::common::{self, Plan, Tick};
use fights::{Fights, Scorer};
use habits::{Habits, Watcher};

pub const STYLES: usize = Style::ALL.len();

pub type Constants = Map<String, Value>;

/// The name of a style, as rooms and demos write it.
pub fn name(style: Style) -> String {
    format!("{style:?}").to_lowercase()
}

pub fn style_named(wanted: &str) -> Result<Style, String> {
    let found = Style::ALL.into_iter().find(|style| name(*style) == wanted);
    found.ok_or_else(|| {
        let names = Style::ALL.map(name).join(", ");
        format!("{wanted}: no such style, but {names}")
    })
}

/// How well the bots of the style `human` play, by name.
pub fn skill_named(wanted: &str) -> Result<&'static (&'static str, Skill), String> {
    let found = Skill::PRESETS.iter().find(|(name, _)| *name == wanted);
    found.ok_or_else(|| {
        let names = Skill::PRESETS.each_ref().map(|(name, _)| *name).join(", ");
        format!("{wanted}: no such skill, but {names}")
    })
}

/// Who plays a seat. The bots of the style `human` are bots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Person,
    Bot(Style),
}

impl Who {
    pub const COUNT: usize = 1 + STYLES;

    pub fn index(self) -> usize {
        match self {
            Who::Person => 0,
            Who::Bot(style) => 1 + style as usize,
        }
    }

    /// People first, then the bots by the numbers of their styles.
    pub fn all() -> impl Iterator<Item = Who> {
        [Who::Person]
            .into_iter()
            .chain(Style::ALL.into_iter().map(Who::Bot))
    }
}

impl std::fmt::Display for Who {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Who::Person => f.pad("people"),
            Who::Bot(style) => f.pad(&name(*style)),
        }
    }
}

/// The constants of a match that measuring needs.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub full_health: u32,
    pub eye_height: f32,
    /// How far a player walks in a slice without a burst, in metres.
    pub reach: f32,
    pub arena_scale: f32,
}

impl Rules {
    pub fn of(constants: &Constants) -> Result<Rules, String> {
        let number = |key: &str| {
            let value = constants.get(key).and_then(Value::as_f64);
            value.ok_or_else(|| format!("no constant {key}"))
        };
        Ok(Rules {
            full_health: number("player_health")? as u32,
            eye_height: number("eye_height")? as f32,
            reach: (number("move_speed")? * number("action_seconds")?) as f32,
            arena_scale: number("arena_scale")? as f32,
        })
    }
}

/// The simulation of a match on one of the maps of this repository.
pub fn new_sim(constants: &Constants, map: &str) -> Result<Sim, String> {
    if !common::MAPS.contains(&map) {
        return Err(format!("{map}: no such map, but {:?}", common::MAPS));
    }
    let json = serde_json::to_vec(constants).expect("a map with keys of text");
    Sim::new(&json, common::map(map)).map_err(|error| format!("{map}: {error:?}"))
}

/// What there is to tell of one match.
#[derive(Clone, Debug)]
pub struct Measured {
    pub fights: Fights,
    /// By seat.
    pub habits: Vec<(Who, Habits)>,
}

/// Follows one match, slice by slice.
pub struct Observer<'a> {
    seats: Vec<Who>,
    scorer: Scorer,
    watcher: Watcher<'a>,
}

impl<'a> Observer<'a> {
    pub fn new(sim: &'a Sim, rules: Rules, seats: &[Who]) -> Observer<'a> {
        Observer {
            seats: seats.to_vec(),
            scorer: Scorer::new(rules.full_health),
            watcher: Watcher::new(sim, rules, seats.len()),
        }
    }

    /// Takes in the slice that began with `before`. The habits of whoever is `away` are
    /// left out.
    pub fn slice(&mut self, before: &State, plans: &[Plan], ticks: &[Tick], away: &[bool]) {
        self.scorer.slice(&before.players, &self.seats, ticks);
        let throws = plans.iter().flat_map(|plan| &plan.frames);
        self.scorer.fights.throws += throws.filter(|frame| frame.throw).count() as u64;
        let saw_nobody = self.watcher.slice(before, plans, ticks, away);
        for (who, saw_nobody) in self.seats.iter().zip(saw_nobody) {
            self.scorer.fights.saw_nobody[who.index()].note(saw_nobody);
        }
    }

    pub fn finish(self) -> Measured {
        Measured {
            fights: self.scorer.fights,
            habits: self.seats.into_iter().zip(self.watcher.finish()).collect(),
        }
    }
}

/// Does `work` on every item, several at a time, each thread with a context of its own.
/// The results are in the order of the items.
pub fn parallel<T: Sync, C, R: Send>(
    items: &[T],
    context: impl Fn() -> C + Sync,
    work: impl Fn(&C, &T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let worker = || {
        let context = context();
        let mut results = Vec::new();
        while let index = next.fetch_add(1, Ordering::Relaxed)
            && let Some(item) = items.get(index)
        {
            results.push((index, work(&context, item)));
        }
        results
    };
    let mut results: Vec<_> = thread::scope(|scope| {
        let threads = thread::available_parallelism().map_or(1, usize::from);
        let workers: Vec<_> = (0..threads.min(items.len()))
            .map(|_| scope.spawn(worker))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("no worker panics"))
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}
