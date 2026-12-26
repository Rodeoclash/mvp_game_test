//! Resolves one slice: every player's plan, tick by tick.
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

pub fn resolve(sim: &Sim, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
    let mut state = State::decode(state)?;
    let plans = decode_plans(plans, state.players.len(), &sim.config)?;

    let ticks = sim.config.ticks_per_slice;
    let record_count = usize::from(ticks) * state.players.len();
    let mut trace = Vec::with_capacity(TRACE_HEADER_LEN + TRACE_RECORD_LEN * record_count);
    trace.push(state.players.len() as u8);
    trace.extend(ticks.to_le_bytes());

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
