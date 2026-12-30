//! Resolves one slice: every player's plan, tick by tick. Also previews part of
//! one player's slice with the same movement.

use std::cell::OnceCell;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::blocking::{self, Crowd};
use crate::combat;
use crate::error::SimError;
use crate::grenade;
use crate::plan::{self, Frame, Input, Plan};
use crate::spawning;
use crate::state::{Player, State, Watch, state_hash};
use crate::trace::{Aim, Event, Shown, Trace};
use crate::zone::Cone;

/// The outcome of one slice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Encoded state after the slice, with everyone who died respawned.
    pub state: Vec<u8>,
    /// What happened, in the format of [`crate::trace`].
    pub trace: Vec<u8>,
    /// [`state_hash`] of `state`.
    pub hash: u64,
}

/// The outcome of moving one player ahead of the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Encoded state with only that player moved, still in the same slice. What it
    /// has banked is what the plan left of it, and it has the zone that was up in the
    /// last tick, so that another preview can keep that.
    pub state: Vec<u8>,
    /// That player after each tick, as a one-player trace without bullets and
    /// grenades.
    pub trace: Vec<u8>,
    /// Whether the zone that is up in the tick after the last frame is live in `state`.
    /// The only answer there is for a plan without frames.
    pub zone_live: bool,
}

/// Resolves the slice that begins with an encoded state.
pub fn resolve(sim: &Sim, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
    let config = &sim.config;
    let mut state = State::decode(state)?;
    let plans = plan::decode_all(plans, &state.players, config)?;

    let mut trace = Trace::new(state.players.len() as u8, config.ticks_per_slice);
    play(sim, &mut state, &plans, |tick| {
        let players = tick.state.players.iter().enumerate();
        let shown = players.map(|(index, player)| Shown {
            player,
            aim: tick.aims[index],
            zone_live: tick.zones_live[index],
            zone_up: tick.inputs[index].is_watching,
            is_burst: tick.inputs[index].is_burst,
        });
        trace.push(
            shown,
            &tick.state.bullets,
            &tick.state.grenades,
            tick.events,
        );
    });
    for (player, plan) in state.players.iter_mut().zip(&plans) {
        player.banked = plan.banks(config);
    }
    // Whoever respawns has nothing banked.
    spawning::respawn_dead(&mut state.players, &sim.spawns, &mut state.rng, config);
    grenade::end_slice(&mut state.grenades);
    state.slice_index = state.slice_index.wrapping_add(1);

    let state = state.encode();
    Ok(Resolved {
        hash: state_hash(&state),
        state,
        trace: trace.into_bytes(),
    })
}

/// The world at the end of a tick, and what happened in it.
pub struct Tick<'a> {
    pub state: &'a State,
    pub inputs: &'a [Input],
    /// By player, how it aims at its target, if there is one.
    pub aims: &'a [Option<Aim>],
    pub zones_live: &'a [bool],
    pub events: &'a [Event],
}

/// Plays all ticks of a slice by valid plans, one per player, and shows each to
/// `watch`. What comes between two slices is left out: the dead stay dead, and
/// nothing is banked, nor does anyone get a new grenade.
///
/// Each tick has six steps, and every player is through one before the next begins:
/// all living players raise or lower their zones, turn and throw, then they move, then
/// their zones are checked and shots fired, then the bullets that were already in flight
/// move, then their hits take effect, then the grenades move and go off.
pub fn play(sim: &Sim, state: &mut State, plans: &[Plan], mut watch: impl FnMut(Tick)) {
    let Sim {
        config,
        level,
        mover,
        spawns: _,
        patrol: _,
        nav: _,
    } = sim;
    let player_count = state.players.len();
    let bounds = combat::bullet_bounds(level, config);
    let mut inputs = vec![Input::default(); player_count];
    let mut velocities = vec![Vector::ZERO; player_count];
    let mut aims = vec![None; player_count];
    let mut zones_live = vec![false; player_count];
    let mut events = Vec::new();

    for tick in 0..usize::from(config.ticks_per_slice) {
        for (index, (input, plan)) in inputs.iter_mut().zip(plans).enumerate() {
            let player = &mut state.players[index];
            // The dead do and spend nothing.
            let frame = plan.frames.get(tick).filter(|_| player.is_alive());
            change_zone(player, plan, tick);
            let is_watching = player.watch.is_some();
            *input = begin_tick(player, frame.copied().unwrap_or_default(), is_watching);
            if input.frame.throw {
                grenade::throw(index, state, config);
            }
        }
        blocking::move_players(
            &mut state.players,
            &mut velocities,
            &inputs,
            mover,
            level,
            config,
        );

        let in_flight = state.bullets.len();
        // Shots only add bullets, so the order matters for nothing but the ids.
        for index in 0..player_count {
            let player = &state.players[index];
            let watch = player.watch.as_ref();
            let cone = watch.and_then(|watch| Cone::live(player, &watch.zone, config, level));
            zones_live[index] = cone.is_some();
            aims[index] = combat::shoot(
                index,
                cone.as_ref(),
                &velocities,
                state,
                &mut events,
                config,
                level,
            );
            grow_older(&mut state.players[index], cone.is_some());
        }
        combat::move_bullets(in_flight, &bounds, state, &mut events, config, level);
        grenade::advance(state, &mut events, config, level);

        watch(Tick {
            state,
            inputs: &inputs,
            aims: &aims,
            zones_live: &zones_live,
            events: &events,
        });
        events.clear();
    }
}

/// Raises the zone of `player` as this tick of its plan begins, lowers it, or leaves it
/// as it is. Whoever it had begun to aim at with another zone it aims at anew.
fn change_zone(player: &mut Player, plan: &Plan, tick: usize) {
    let window = plan.window_at(tick).filter(|_| player.is_alive());
    let Some(window) = window else {
        player.watch = None;
        return;
    };
    let goes_on = usize::from(window.start) < tick || window.kept;
    if !goes_on || player.watch.is_none() {
        player.focus = None;
        player.watch = Some(Watch {
            zone: window.zone,
            age: 0,
        });
    }
}

/// Counts a tick in which the zone of `player` was up and maybe live.
fn grow_older(player: &mut Player, is_live: bool) {
    if let Some(watch) = &mut player.watch {
        watch.age = watch.age.saturating_add(is_live.into());
    }
}

/// Turns `player` as a tick with this frame begins, and spends its banked time.
fn begin_tick(player: &mut Player, frame: Frame, is_watching: bool) -> Input {
    let is_burst = frame.spend(&mut player.banked);
    player.turn(frame.yaw_delta.into(), frame.pitch_delta.into());
    Input {
        frame,
        is_burst,
        is_watching,
    }
}

/// One player walking ahead while the others stand where they are.
pub struct Ghost<'a> {
    sim: &'a Sim,
    players: &'a [Player],
    index: usize,
    /// Made when the ghost first comes near someone.
    crowd: OnceCell<Crowd>,
    pub player: Player,
}

impl<'a> Ghost<'a> {
    /// The ghost of the player at `index`, who has to exist.
    pub fn new(sim: &'a Sim, players: &'a [Player], index: usize) -> Ghost<'a> {
        Ghost {
            sim,
            players,
            index,
            crowd: OnceCell::new(),
            player: players[index],
        }
    }

    /// Moves by one tick with this frame, with a zone up if it `is_watching`. The dead
    /// stay where they are. Returns whether that was a burst frame.
    pub fn step(&mut self, frame: Frame, is_watching: bool) -> bool {
        let Sim {
            config,
            level,
            mover,
            ..
        } = self.sim;
        if !self.player.is_alive() {
            return false;
        }
        let input = begin_tick(&mut self.player, frame, is_watching);
        let is_crowded =
            blocking::is_crowded(mover, &self.player, self.index, self.players, config);
        let obstacles = if is_crowded {
            self.crowd
                .get_or_init(|| Crowd::new(level, self.players, config))
                .around(self.index)
        } else {
            level.queries()
        };
        mover.step(&obstacles, &mut self.player, input);
        input.is_burst
    }

    /// Moves through the first `ticks` of a plan, whether or not it has frames for them.
    pub fn play(&mut self, plan: &Plan, ticks: usize) {
        for tick in 0..ticks {
            let frame = plan.frames.get(tick).copied().unwrap_or_default();
            self.step(frame, plan.window_at(tick).is_some());
        }
    }
}

/// Where the grenade that `plan` throws would be after each tick up to its blast,
/// nowhere if it throws none. The others are in the way of the thrower where they
/// stand, as in a preview.
pub fn grenade_path(
    sim: &Sim,
    state: &[u8],
    player: u32,
    plan: &[u8],
) -> Result<Vec<[f32; 3]>, SimError> {
    let Sim { config, level, .. } = sim;
    let mut state = State::decode(state)?;
    let plan = Plan::decode(plan, state.player_mut(player)?, config)?;
    let throw = plan.frames.iter().position(|frame| frame.throw);
    let mut ghost = Ghost::new(sim, &state.players, player as usize);
    let Some(throw) = throw.filter(|_| ghost.player.is_alive()) else {
        return Ok(Vec::new());
    };
    ghost.play(&plan, throw);
    // It leaves before the step of its tick.
    begin_tick(&mut ghost.player, plan.frames[throw], false);
    Ok(grenade::path(&ghost.player, config, level).collect())
}

/// Advances the player at index `player` by exactly the frames in `plan`.
/// Nobody fires or throws, bullets and grenades stay where they are, and the others
/// are in the way where they stand.
pub fn preview(sim: &Sim, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
    let Sim { config, level, .. } = sim;
    let mut state = State::decode(state)?;
    let plan = Plan::decode(plan, state.player_mut(player)?, config)?;
    let index = player as usize;
    let is_live = |player: &_, zone: &_| Cone::live(player, zone, config, level).is_some();
    let mut ghost = Ghost::new(sim, &state.players, index);

    // A valid plan has at most `ticks_per_slice` frames, which is a `u16`.
    let mut trace = Trace::new(1, plan.frames.len() as u16);
    for (tick, frame) in plan.frames.iter().enumerate() {
        change_zone(&mut ghost.player, &plan, tick);
        let watch = ghost.player.watch;
        let is_burst = ghost.step(*frame, watch.is_some());
        let zone_live = watch.is_some_and(|watch| is_live(&ghost.player, &watch.zone));
        grow_older(&mut ghost.player, zone_live);
        let shown = Shown {
            player: &ghost.player,
            aim: None,
            zone_live,
            zone_up: watch.is_some(),
            is_burst,
        };
        trace.push([shown], &[], &[], &[]);
    }
    let player = ghost.player;
    state.players[index] = player;
    let last = usize::from(config.ticks_per_slice) - 1;
    let window = plan.window_at(plan.frames.len().min(last));
    Ok(Preview {
        zone_live: window.is_some_and(|window| is_live(&player, &window.zone)),
        state: state.encode(),
        trace: trace.into_bytes(),
    })
}
