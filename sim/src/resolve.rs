//! Resolves one slice: every player's plan, tick by tick. Also previews part of
//! one player's slice with the same movement.

use std::cell::OnceCell;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::blocking::{self, Crowd};
use crate::combat;
use crate::error::SimError;
use crate::grenade;
use crate::plan::{self, Action, Frame, Input, Plan};
use crate::state::{Player, State, state_hash};
use crate::trace::{Event, Shown, Trace};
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
    /// has banked is what the plan left of it.
    pub state: Vec<u8>,
    /// That player after each tick, as a one-player trace without bullets and
    /// grenades.
    pub trace: Vec<u8>,
    /// Whether the plan's zone is live in `state`. The only answer there is for
    /// a plan without frames.
    pub zone_live: bool,
}

/// Resolves the slice that begins with an encoded state.
pub fn resolve(sim: &Sim, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
    let config = &sim.config;
    let mut state = State::decode(state)?;
    let banked = state.players.iter().map(|player| player.banked);
    let plans = plan::decode_all(plans, banked, config)?;

    let mut trace = Trace::new(state.players.len() as u8, config.ticks_per_slice);
    play(sim, &mut state, &plans, |tick| {
        let players = tick.state.players.iter().enumerate();
        let shown = players.map(|(index, player)| Shown {
            player,
            zone_live: tick.zones_live[index],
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
        let spent = plan.frames.iter().filter(|frame| !frame.is_idle()).count();
        player.banked = plan.action.banks(spent as u16, config)?;
    }
    // Whoever respawns has nothing banked.
    combat::respawn_dead(&mut state.players, &sim.spawns, config);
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
    pub zones_live: &'a [bool],
    pub events: &'a [Event],
}

/// Plays all ticks of a slice by valid plans, one per player, and shows each to
/// `watch`. What comes between two slices is left out: the dead stay dead, and
/// nothing is banked.
///
/// Before the first tick, grenades are thrown. Each tick has five steps, and
/// every player is through one before the next begins: all living players move,
/// then their zones are checked and shots fired, then the bullets that were
/// already in flight move, then their hits take effect, then the grenades move
/// and go off.
pub fn play(sim: &Sim, state: &mut State, plans: &[Plan], mut watch: impl FnMut(Tick)) {
    let Sim {
        config,
        level,
        mover,
        spawns: _,
        nav: _,
    } = sim;
    let player_count = state.players.len();
    let bounds = combat::bullet_bounds(level, config);
    let mut inputs = vec![Input::default(); player_count];
    let mut velocities = vec![Vector::ZERO; player_count];
    let mut zones_live = vec![false; player_count];
    let mut events = Vec::new();

    for (index, plan) in plans.iter().enumerate() {
        if let Action::Throw(target) = plan.action {
            grenade::throw(index, target, state, config);
        }
    }

    for tick in 0..usize::from(config.ticks_per_slice) {
        for ((input, player), plan) in inputs.iter_mut().zip(&mut state.players).zip(plans) {
            // The dead spend nothing.
            let frame = plan.frames.get(tick).filter(|_| player.is_alive());
            let frame = frame.copied().unwrap_or_default();
            let is_burst = frame.spend(&mut player.banked);
            *input = Input { frame, is_burst };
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
        // Shots only add bullets, so the order matters for nothing but the draws
        // from the generator and the ids.
        for (index, plan) in plans.iter().enumerate() {
            let player = &state.players[index];
            let cone = plan
                .action
                .zone()
                .and_then(|zone| Cone::live(player, &zone, config, level));
            zones_live[index] = cone.is_some();
            combat::shoot(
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
            zones_live: &zones_live,
            events: &events,
        });
        events.clear();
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

    /// Moves by one tick. The dead stay where they are. Returns whether that was a
    /// burst frame.
    pub fn step(&mut self, frame: Frame) -> bool {
        let Sim {
            config,
            level,
            mover,
            ..
        } = self.sim;
        if !self.player.is_alive() {
            return false;
        }
        let is_burst = frame.spend(&mut self.player.banked);
        let is_crowded =
            blocking::is_crowded(mover, &self.player, self.index, self.players, config);
        let obstacles = if is_crowded {
            self.crowd
                .get_or_init(|| Crowd::new(level, self.players, config))
                .around(self.index)
        } else {
            level.queries()
        };
        mover.step(&obstacles, &mut self.player, Input { frame, is_burst });
        is_burst
    }
}

/// Advances the player at index `player` by exactly the frames in `plan`.
/// Nobody fires or throws, bullets and grenades stay where they are, and the
/// others are in the way where they stand.
pub fn preview(sim: &Sim, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
    let Sim { config, level, .. } = sim;
    let mut state = State::decode(state)?;
    let banked = state.player_mut(player)?.banked;
    let index = player as usize;
    let (action, frames) = plan::decode(plan, banked, config)?;
    let zone = action.zone();
    let is_live =
        |player: &_| zone.is_some_and(|zone| Cone::live(player, &zone, config, level).is_some());
    let mut ghost = Ghost::new(sim, &state.players, index);

    // A valid plan has at most `ticks_per_slice` frames, which is a `u16`.
    let mut trace = Trace::new(1, frames.len() as u16);
    for frame in frames {
        let is_burst = ghost.step(frame?);
        let shown = Shown {
            player: &ghost.player,
            zone_live: is_live(&ghost.player),
            is_burst,
        };
        trace.push([shown], &[], &[], &[]);
    }
    let player = ghost.player;
    state.players[index] = player;
    Ok(Preview {
        zone_live: is_live(&player),
        state: state.encode(),
        trace: trace.into_bytes(),
    })
}
