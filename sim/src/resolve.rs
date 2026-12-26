//! Resolves one slice: every player's plan, tick by tick. Also previews part of
//! one player's slice with the same movement.
//!
//! The trace is little-endian: `u8 player_count`, `u16 tick_count`, then for
//! each tick and each player in index order `pos: 3 x f32` (feet), `yaw: i32`,
//! `pitch: i32`, `grounded: u8`.

use crate::Sim;
use crate::config::Config;
use crate::error::SimError;
use crate::plan::{self, Frame};
use crate::state::{Player, State, state_hash};

pub const TRACE_HEADER_LEN: usize = 3;
pub const TRACE_RECORD_LEN: usize = 21;

/// The outcome of one slice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Encoded state after the slice.
    pub state: Vec<u8>,
    /// Every player's position and view after each tick.
    pub trace: Vec<u8>,
    /// [`state_hash`] of `state`.
    pub hash: u64,
}

/// The outcome of moving one player ahead of the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// Encoded state with only that player moved, still in the same slice.
    pub state: Vec<u8>,
    /// That player's position and view after each tick, as a one-player trace.
    pub trace: Vec<u8>,
}

pub fn resolve(sim: &Sim, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
    let mut state = State::decode(state)?;
    let plans = decode_plans(plans, state.players.len(), &sim.config)?;

    let ticks = sim.config.ticks_per_slice;
    let mut trace = new_trace(state.players.len() as u8, ticks);

    for tick in 0..usize::from(ticks) {
        for (player, frames) in state.players.iter_mut().zip(&plans) {
            let frame = frames.get(tick).copied().unwrap_or_default();
            sim.mover.step(player, frame);
            record(player, &mut trace);
        }
    }
    state.slice_index = state.slice_index.wrapping_add(1);

    let state = state.encode();
    Ok(Resolved {
        hash: state_hash(&state),
        state,
        trace,
    })
}

/// Advances the player at index `player` by exactly the frames in `plan`.
pub fn preview(sim: &Sim, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
    let mut state = State::decode(state)?;
    let player = state
        .players
        .get_mut(player as usize)
        .ok_or(SimError::BadPlayerIndex)?;
    let frames = plan::decode(plan, &sim.config)?;

    // A valid plan has at most `ticks_per_slice` frames, which is a `u16`.
    let mut trace = new_trace(1, frames.len() as u16);
    for frame in frames {
        sim.mover.step(player, frame?);
        record(player, &mut trace);
    }
    Ok(Preview {
        state: state.encode(),
        trace,
    })
}

/// A trace holding only its header, with room for every record.
fn new_trace(player_count: u8, ticks: u16) -> Vec<u8> {
    let record_count = usize::from(ticks) * usize::from(player_count);
    let mut trace = Vec::with_capacity(TRACE_HEADER_LEN + TRACE_RECORD_LEN * record_count);
    trace.push(player_count);
    trace.extend(ticks.to_le_bytes());
    trace
}

/// Decodes exactly `count` plans stored back to back.
fn decode_plans(
    mut bytes: &[u8],
    count: usize,
    config: &Config,
) -> Result<Vec<Vec<Frame>>, SimError> {
    let mut plans = Vec::with_capacity(count);
    for _ in 0..count {
        let (frames, rest) = plan::split_first(bytes)?;
        plans.push(plan::decode_frames(frames, config)?.collect::<Result<_, _>>()?);
        bytes = rest;
    }
    if bytes.is_empty() {
        Ok(plans)
    } else {
        Err(SimError::BadPlanEncoding)
    }
}

fn record(player: &Player, trace: &mut Vec<u8>) {
    for value in player.pos {
        trace.extend(value.to_le_bytes());
    }
    trace.extend(player.yaw.to_le_bytes());
    trace.extend(player.pitch.to_le_bytes());
    trace.push(u8::from(player.grounded));
}
