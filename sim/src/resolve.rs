//! Resolves one slice: every player's plan, tick by tick. Also previews part of
//! one player's slice with the same movement.

use std::cell::OnceCell;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::blocking::{self, Crowd};
use crate::combat;
use crate::config::Config;
use crate::error::SimError;
use crate::grenade;
use crate::plan::{self, Frame, Input, Plan};
use crate::spawning;
use crate::state::{Player, State, state_hash};
use crate::trace::{Aim, Event, Shown, Trace, arm_progress};
use crate::zone::{self, Cone};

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
    /// has banked is what the plan left of it. An event of the plan has happened if it is
    /// before the tick after the last frame, or as that begins.
    pub state: Vec<u8>,
    /// That player after each tick, as a one-player trace without bullets and
    /// grenades.
    pub trace: Vec<u8>,
    /// Whether the zone that is up in `state` is live there. The only answer there is for
    /// a plan without frames.
    pub zone_live: bool,
}

/// Resolves the slice that begins with an encoded state.
pub fn resolve(sim: &Sim, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
    let config = &sim.config;
    let mut state = State::decode(state)?;
    let plans = plan::decode_all(plans, state.players.len(), config)?;
    let before = state.players.iter().zip(&plans);
    let banks: Vec<u16> = before
        .map(|(player, plan)| plan.banks(player.watch.is_some(), config))
        .collect();

    let mut trace = Trace::new(state.players.len() as u8, config.ticks_per_slice);
    play(sim, &mut state, &plans, |tick| {
        let players = tick.state.players.iter().enumerate();
        let shown = players.map(|(index, player)| Shown {
            player,
            aim: tick.aims[index],
            zone_live: tick.zones_live[index],
            arming: tick.armings[index],
            is_burst: tick.inputs[index].is_burst,
        });
        trace.push(
            shown,
            &tick.state.bullets,
            &tick.state.grenades,
            tick.events,
        );
    });
    for (player, banks) in state.players.iter_mut().zip(banks) {
        player.banked = banks;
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
    pub armings: &'a [Option<u8>],
    pub events: &'a [Event],
}

/// Plays all ticks of a slice by valid plans, one per player, and shows each to
/// `watch`. What else comes between two slices is left out: the dead stay dead, and nothing
/// is banked, nor does anyone get a new grenade.
///
/// Each tick has six steps, and every player is through one before the next begins:
/// all living players put up their zones or take them down, turn and throw, then they
/// move, then their zones are checked and shots fired, then the bullets that were already
/// in flight move, then their hits take effect, then the grenades move and go off.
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
    let mut armings = vec![None; player_count];
    let mut events = Vec::new();

    for tick in 0..usize::from(config.ticks_per_slice) {
        for (index, (input, plan)) in inputs.iter_mut().zip(plans).enumerate() {
            *input = begin_tick(&mut state.players[index], plan, tick, config);
            let player = &state.players[index];
            armings[index] = player.watch.as_ref().map(arm_progress);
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
        // Shots only add bullets, so the order matters for nothing but the ids and the
        // luck.
        for index in 0..player_count {
            let player = &state.players[index];
            let zone = player.watch.as_ref().map(|watch| &watch.zone);
            let cone = zone.and_then(|zone| Cone::live(player, zone, config, level));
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
        }
        combat::move_bullets(in_flight, &bounds, state, &mut events, config, level);
        grenade::advance(state, &mut events, config, level);

        watch(Tick {
            state,
            inputs: &inputs,
            aims: &aims,
            zones_live: &zones_live,
            armings: &armings,
            events: &events,
        });
        events.clear();
        let players = state.players.iter_mut();
        for watch in players.filter_map(|player| player.watch.as_mut()) {
            watch.grow_older();
        }
    }
    for (player, plan) in state.players.iter_mut().zip(plans) {
        if plan.frames.len() == usize::from(config.ticks_per_slice) {
            turn_at_the_end(player, plan);
        }
    }
}

/// Places or drops the zone of `player` if the plan does that as this tick begins.
fn change_zone(player: &mut Player, plan: &Plan, tick: usize, config: &Config) {
    if !player.is_alive() {
        player.watch = None;
        return;
    }
    let event = plan.event.filter(|event| usize::from(event.tick) == tick);
    if let Some(event) = event {
        player.watch = event.zone.map(|zone| zone::place(player, zone, config));
    }
}

/// Makes the end turn of `plan`. The dead do not turn.
fn turn_at_the_end(player: &mut Player, plan: &Plan) {
    if player.is_alive() {
        let [yaw, pitch] = plan.end_turn.map(i32::from);
        player.turn(yaw, pitch);
    }
}

/// Whatever `player` does by its plan as this tick begins, before it moves. Returns its
/// frame. The dead do and spend nothing.
fn begin_tick(player: &mut Player, plan: &Plan, tick: usize, config: &Config) -> Input {
    change_zone(player, plan, tick, config);
    if !player.is_alive() {
        return Input::default();
    }
    if tick == plan.frames.len() {
        turn_at_the_end(player, plan);
    }
    begin_frame(player, plan.frames.get(tick).copied().unwrap_or_default())
}

/// Turns `player` as a tick with this frame begins, and spends its banked time. Whoever
/// does anything but turn takes its zone down.
fn begin_frame(player: &mut Player, frame: Frame) -> Input {
    if !frame.is_idle() {
        player.watch = None;
    }
    let is_burst = frame.spend(&mut player.banked);
    player.turn(frame.yaw_delta.into(), frame.pitch_delta.into());
    Input { frame, is_burst }
}

/// What a tick of a [`Ghost`] was like.
pub struct Step {
    is_burst: bool,
    /// The [`arm_progress`] of its zone, if it had one up.
    arming: Option<u8>,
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

    /// Moves by one tick with this frame. The dead stay where they are.
    pub fn step(&mut self, frame: Frame) -> Step {
        let input = begin_frame(&mut self.player, frame);
        self.go(input)
    }

    /// Plays this tick of a plan.
    fn play_tick(&mut self, plan: &Plan, tick: usize) -> Step {
        let input = begin_tick(&mut self.player, plan, tick, &self.sim.config);
        self.go(input)
    }

    /// Moves by a tick that has begun.
    fn go(&mut self, input: Input) -> Step {
        let Sim {
            config,
            level,
            mover,
            ..
        } = self.sim;
        if !self.player.is_alive() {
            return Step {
                is_burst: false,
                arming: None,
            };
        }
        let arming = self.player.watch.as_ref().map(arm_progress);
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
        if let Some(watch) = &mut self.player.watch {
            watch.grow_older();
        }
        Step {
            is_burst: input.is_burst,
            arming,
        }
    }

    /// Plays the first `ticks` of a plan, whether or not it has frames for them.
    pub fn play(&mut self, plan: &Plan, ticks: usize) {
        for tick in 0..ticks {
            self.play_tick(plan, tick);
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
    state.player_mut(player)?;
    let plan = Plan::decode(plan, config)?;
    let throw = plan.frames.iter().position(|frame| frame.throw);
    let mut ghost = Ghost::new(sim, &state.players, player as usize);
    let Some(throw) = throw.filter(|_| ghost.player.is_alive()) else {
        return Ok(Vec::new());
    };
    ghost.play(&plan, throw);
    // It leaves before the step of its tick.
    begin_tick(&mut ghost.player, &plan, throw, config);
    Ok(grenade::path(&ghost.player, config, level).collect())
}

/// Advances the player at index `player` by exactly the frames in `plan` and its end turn.
/// Nobody fires or throws, bullets and grenades stay where they are, and the others
/// are in the way where they stand.
pub fn preview(sim: &Sim, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
    let Sim { config, level, .. } = sim;
    let mut state = State::decode(state)?;
    state.player_mut(player)?;
    let index = player as usize;
    let plan = Plan::decode(plan, config)?;
    let is_live = |player: &Player| {
        let watch = player.watch.as_ref();
        watch.is_some_and(|watch| Cone::live(player, &watch.zone, config, level).is_some())
    };
    let mut ghost = Ghost::new(sim, &state.players, index);

    // A valid plan has at most `ticks_per_slice` frames, which is a `u16`.
    let mut trace = Trace::new(1, plan.frames.len() as u16);
    for tick in 0..plan.frames.len() {
        let Step { is_burst, arming } = ghost.play_tick(&plan, tick);
        let shown = Shown {
            player: &ghost.player,
            aim: None,
            zone_live: is_live(&ghost.player),
            arming,
            is_burst,
        };
        trace.push([shown], &[], &[], &[]);
    }
    change_zone(&mut ghost.player, &plan, plan.frames.len(), config);
    turn_at_the_end(&mut ghost.player, &plan);
    let player = ghost.player;
    state.players[index] = player;
    Ok(Preview {
        zone_live: is_live(&player),
        state: state.encode(),
        trace: trace.into_bytes(),
    })
}
