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
use crate::plan::{self, Frame, Input, Plan, next_tick};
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
        player.banked = plan.banks(config)?;
    }
    // Whoever respawns has nothing banked.
    combat::respawn_dead(&mut state.players, &sim.spawns, config);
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
    pub zones_live: &'a [bool],
    pub events: &'a [Event],
}

/// Plays all ticks of a slice by valid plans, one per player, and shows each to
/// `watch`. What comes between two slices is left out: the dead stay dead, and
/// nothing is banked, nor does anyone get a new grenade.
///
/// Each tick has six steps, and every player is through one before the next begins:
/// all living players turn and throw, then they move, then their zones are checked and shots fired, then the bullets that were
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

    let mut frames: Vec<&[Frame]> = plans.iter().map(|plan| &plan.frames[..]).collect();

    for _ in 0..config.ticks_per_slice {
        for (index, (input, frames)) in inputs.iter_mut().zip(&mut frames).enumerate() {
            let player = &mut state.players[index];
            // The dead do and spend nothing.
            if !player.is_alive() {
                *input = Input::default();
                continue;
            }
            let (instant, timed) = next_tick(frames);
            let start = begin_tick(player, instant, timed, config);
            *input = start.input;
            if let Some((thrower, power)) = start.throw {
                grenade::throw(index, &thrower, power, state, config);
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
        // Shots only add bullets, so the order matters for nothing but the draws
        // from the generator and the ids.
        for (index, plan) in plans.iter().enumerate() {
            let player = &state.players[index];
            let cone = plan
                .zone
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

/// What a player does as a tick begins.
struct Start {
    input: Input,
    /// The power, and the player as it stands and looks at that moment.
    throw: Option<(Player, u8)>,
}

/// Turns `player` by the `instant` frames and the `timed` one, if there is one. In
/// the air, all of that together is limited like the turn of a single frame, and what
/// is too much is lost.
fn begin_tick(
    player: &mut Player,
    instant: &[Frame],
    timed: Option<Frame>,
    config: &Config,
) -> Start {
    let frame = timed.unwrap_or_default();
    let cap = config.next_turn_cap(if frame.is_idle() { 0 } else { player.banked });
    let is_burst = frame.spend(&mut player.banked);
    let before = *player;
    let (mut yaw, mut pitch) = (0, 0);
    let mut throw = None;
    for frame in instant.iter().chain(&timed) {
        if before.grounded {
            player.turn(frame.yaw_delta.into(), frame.pitch_delta.into());
        } else {
            yaw += i64::from(frame.yaw_delta);
            pitch += i64::from(frame.pitch_delta);
            let (yaw, pitch) = shorten(yaw, pitch, cap);
            (player.yaw, player.pitch) = (before.yaw, before.pitch);
            player.turn(yaw, pitch);
        }
        if frame.power > 0 {
            throw = Some((*player, frame.power));
        }
    }
    let input = Input { frame, is_burst };
    Start { input, throw }
}

/// The same turn, but at most `cap` centidegrees long.
fn shorten(yaw: i64, pitch: i64, cap: i64) -> (i32, i32) {
    let square = yaw * yaw + pitch * pitch;
    if square <= cap.saturating_mul(cap) {
        return (yaw as i32, pitch as i32);
    }
    let share = cap as f64 / libm::sqrt(square as f64);
    // Towards zero, so it is never longer than the cap.
    ((yaw as f64 * share) as i32, (pitch as f64 * share) as i32)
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

    /// Plays one tick, which begins with the `instant` frames. The dead stay where they
    /// are.
    fn tick(&mut self, instant: &[Frame], timed: Option<Frame>) -> Start {
        let Sim {
            config,
            level,
            mover,
            ..
        } = self.sim;
        if !self.player.is_alive() {
            return Start {
                input: Input::default(),
                throw: None,
            };
        }
        let start = begin_tick(&mut self.player, instant, timed, config);
        let is_crowded =
            blocking::is_crowded(mover, &self.player, self.index, self.players, config);
        let obstacles = if is_crowded {
            self.crowd
                .get_or_init(|| Crowd::new(level, self.players, config))
                .around(self.index)
        } else {
            level.queries()
        };
        mover.step(&obstacles, &mut self.player, start.input);
        start
    }

    /// Moves by one tick with this timed frame.
    pub fn step(&mut self, frame: Frame) {
        self.tick(&[], Some(frame));
    }

    /// Makes the `instant` turns ahead of the next tick.
    pub fn turn(&mut self, instant: &[Frame]) {
        if self.player.is_alive() {
            begin_tick(&mut self.player, instant, None, &self.sim.config);
        }
    }

    /// Plays the first `ticks` of a plan, whether or not it has frames for them.
    pub fn play(&mut self, mut frames: &[Frame], ticks: usize) {
        for _ in 0..ticks {
            let (instant, timed) = next_tick(&mut frames);
            self.tick(instant, timed);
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
    let banked = state.player_mut(player)?.banked;
    let plan = Plan::decode(plan, banked, config)?;
    let mut ghost = Ghost::new(sim, &state.players, player as usize);
    let mut frames = &plan.frames[..];
    while !frames.is_empty() {
        let (instant, timed) = next_tick(&mut frames);
        if let Some((thrower, power)) = ghost.tick(instant, timed).throw {
            return Ok(grenade::path(&thrower, power, config, level).collect());
        }
    }
    Ok(Vec::new())
}

/// Advances the player at index `player` by exactly the frames in `plan`. Turns at
/// its end are made, but no tick is added for them. Nobody fires or throws, bullets
/// and grenades stay where they are, and the others are in the way where they stand.
pub fn preview(sim: &Sim, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
    let Sim { config, level, .. } = sim;
    let mut state = State::decode(state)?;
    let banked = state.player_mut(player)?.banked;
    let index = player as usize;
    let plan = Plan::decode(plan, banked, config)?;
    let is_live = |player: &_| {
        plan.zone
            .is_some_and(|zone| Cone::live(player, &zone, config, level).is_some())
    };
    let mut ghost = Ghost::new(sim, &state.players, index);

    // A valid plan has at most `ticks_per_slice` timed frames, which is a `u16`.
    let mut trace = Trace::new(1, plan.timed().count() as u16);
    let mut frames = &plan.frames[..];
    while !frames.is_empty() {
        let (instant, timed) = next_tick(&mut frames);
        if timed.is_none() {
            ghost.turn(instant);
            break;
        }
        let start = ghost.tick(instant, timed);
        let shown = Shown {
            player: &ghost.player,
            zone_live: is_live(&ghost.player),
            is_burst: start.input.is_burst,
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
