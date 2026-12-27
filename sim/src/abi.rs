//! The only `extern "C"` surface of the crate.
//!
//! Hosts copy inputs into memory obtained from [`sim_alloc`] and release it with
//! [`sim_free`]. Functions returning a status give 0 on success or a
//! [`SimError`] code. Output is read from [`sim_out_ptr`] and [`sim_out_len`]
//! and stays valid until the next call. The layouts of plans, states and traces
//! are in [`crate::plan`], [`crate::state`] and [`crate::trace`].

use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::{ptr, slice};

use crate::error::SimError;
use crate::state::{State, put_vector};
use crate::{BotPlan, Burst, Preview, Resolved, Sim};

const ABI_VERSION: u32 = 8;

thread_local! {
    static SIM: RefCell<Option<Sim>> = const { RefCell::new(None) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn status(result: Result<(), SimError>) -> u32 {
    result.map_or_else(SimError::code, |()| 0)
}

fn with_sim<T>(call: impl FnOnce(&Sim) -> Result<T, SimError>) -> Result<T, SimError> {
    SIM.with_borrow(|sim| call(sim.as_ref().ok_or(SimError::NotInitialised)?))
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_abi_version() -> u32 {
    ABI_VERSION
}

/// Returns `len` uninitialised bytes owned by the caller.
#[unsafe(no_mangle)]
pub extern "C" fn sim_alloc(len: usize) -> *mut u8 {
    Box::into_raw(Box::<[u8]>::new_uninit_slice(len)).cast()
}

/// # Safety
///
/// `ptr` must come from [`sim_alloc`] called with the same `len`, and must not
/// have been freed already.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_free(ptr: *mut u8, len: usize) {
    let slice = ptr::slice_from_raw_parts_mut(ptr.cast::<MaybeUninit<u8>>(), len);
    // SAFETY: the caller guarantees this is a live `sim_alloc` allocation.
    drop(unsafe { Box::from_raw(slice) });
}

/// Loads the config and map. On failure an earlier successful init stays in
/// effect.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_init(
    config_ptr: *const u8,
    config_len: usize,
    map_ptr: *const u8,
    map_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (config, map) = unsafe {
        (
            slice::from_raw_parts(config_ptr, config_len),
            slice::from_raw_parts(map_ptr, map_len),
        )
    };
    status(Sim::new(config, map).map(|sim| SIM.set(Some(sim))))
}

/// Ticks in one slice, or 0 before a successful [`sim_init`].
#[unsafe(no_mangle)]
pub extern "C" fn sim_ticks_per_slice() -> u32 {
    SIM.with_borrow(|sim| sim.as_ref().map_or(0, Sim::ticks_per_slice))
}

/// Largest view delta in centidegrees of a timed frame that is no burst frame, or 0
/// before a successful [`sim_init`]. [`sim_burst`] tells the cap of a certain
/// frame.
#[unsafe(no_mangle)]
pub extern "C" fn sim_turn_cap() -> u32 {
    SIM.with_borrow(|sim| sim.as_ref().map_or(0, Sim::turn_cap))
}

/// Outputs, as `u32`, how many ticks a zone of `radius` reserves.
#[unsafe(no_mangle)]
pub extern "C" fn sim_zone_reserved_ticks(radius: f32) -> u32 {
    status(
        with_sim(|sim| sim.zone_reserved_ticks(radius))
            .map(|ticks| OUTPUT.set(ticks.to_le_bytes().to_vec())),
    )
}

/// Ticks that throwing a grenade reserves, or 0 before a successful
/// [`sim_init`].
#[unsafe(no_mangle)]
pub extern "C" fn sim_grenade_reserved_ticks() -> u32 {
    SIM.with_borrow(|sim| sim.as_ref().map_or(0, Sim::grenade_reserved_ticks))
}

/// Outputs the encoded state at match start.
#[unsafe(no_mangle)]
pub extern "C" fn sim_initial_state(player_count: u32, seed: u64) -> u32 {
    status(with_sim(|sim| sim.initial_state(player_count, seed)).map(|state| OUTPUT.set(state)))
}

/// Outputs the point of the level under a player's crosshair as `3 x f32`, or
/// nothing if there is none. The view is first turned by the given centidegrees.
///
/// # Safety
///
/// `state_ptr` must be valid for reads of `state_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_aim(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    yaw_delta: i32,
    pitch_delta: i32,
) -> u32 {
    // SAFETY: the caller guarantees the range is readable.
    let state = unsafe { slice::from_raw_parts(state_ptr, state_len) };
    status(
        with_sim(|sim| sim.aim(state, player, yaw_delta, pitch_delta)).map(|point| {
            let mut output = Vec::new();
            if let Some(point) = point {
                put_vector(&mut output, point);
            }
            OUTPUT.set(output);
        }),
    )
}

/// Outputs where the grenade that a plan throws would be after each tick up to its
/// blast, whether or not the player has one: `u32 count`, then `count` times `3 x
/// f32`, little-endian. The first position is one tick after it left the eye, the
/// last is that of the blast. The count is 0 if the plan has no throw. What the plan
/// does before the throw counts, what comes after it does not.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_grenade_path(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    plan_ptr: *const u8,
    plan_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, plan) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(plan_ptr, plan_len),
        )
    };
    status(
        with_sim(|sim| sim.grenade_path(state, player, plan)).map(|path| {
            let mut output = Vec::with_capacity(4 + 12 * path.len());
            output.extend((path.len() as u32).to_le_bytes());
            for position in path {
                put_vector(&mut output, position);
            }
            OUTPUT.set(output);
        }),
    )
}

/// Outputs, as `4 x u32`, little-endian, what a plan so far makes of the time that
/// the player has banked, and how far its next frame may turn:
///
/// - the banked ticks that it has not spent,
/// - the largest view delta of its next frame if that walks or jumps, in
///   centidegrees,
/// - the same if it only turns: `0xffff_ffff` for no cap while the player stands on
///   the ground, and what a tick allows in the air, where more is lost,
/// - the ticks that it would bank for the next slice if nothing were added.
///
/// A plan without frames asks about the state
/// itself, which may also come from [`sim_preview`].
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_burst(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    plan_ptr: *const u8,
    plan_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, plan) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(plan_ptr, plan_len),
        )
    };
    status(with_sim(|sim| sim.burst(state, player, plan)).map(|burst| {
        let Burst {
            left,
            turn_cap,
            standing_turn_cap,
            banks,
        } = burst;
        let values = [left, turn_cap, standing_turn_cap, banks];
        OUTPUT.set(values.map(u32::to_le_bytes).concat());
    }))
}

/// Outputs what a bot that plays the player at index `player` does: `u32
/// plan_len`, little-endian, its encoded plan, then its new memory, which goes on
/// to the end. `style` is 0 for a camper, 1 for a rusher, 2 for a strafer, 3 for a
/// peeker, 4 for a sieger and 5 for an adaptive one. The plan is always valid.
///
/// The memory is opaque. The caller keeps it for the bot and passes it in with the
/// next state, and none (`memory_len` 0) at first. One that makes no sense counts
/// as none. Only an adaptive bot has a memory; that of the others is always empty.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_bot_plan(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    style: u32,
    memory_ptr: *const u8,
    memory_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, memory) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(memory_ptr, memory_len),
        )
    };
    status(
        with_sim(|sim| sim.bot_plan(state, player, style.try_into()?, memory)).map(|answer| {
            let BotPlan { plan, memory } = answer;
            let mut output = Vec::with_capacity(4 + plan.len() + memory.len());
            output.extend((plan.len() as u32).to_le_bytes());
            output.extend(plan);
            output.extend(memory);
            OUTPUT.set(output);
        }),
    )
}

/// Checks a plan of the player at index `player` for the slice that begins with
/// the given state. The state matters, because banked time allows faster turns.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_validate_plan(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    plan_ptr: *const u8,
    plan_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, plan) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(plan_ptr, plan_len),
        )
    };
    status(with_sim(|sim| sim.validate_plan(state, player, plan)))
}

/// Plays one slice. Outputs, little-endian: `u64 hash`, `u32 state_len`, the
/// encoded state, then the trace.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_resolve(
    state_ptr: *const u8,
    state_len: usize,
    plans_ptr: *const u8,
    plans_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, plans) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(plans_ptr, plans_len),
        )
    };
    status(with_sim(|sim| sim.resolve(state, plans)).map(|resolved| {
        let Resolved { state, trace, hash } = resolved;
        let mut output = Vec::with_capacity(8 + 4 + state.len() + trace.len());
        output.extend(hash.to_le_bytes());
        output.extend((state.len() as u32).to_le_bytes());
        output.extend(state);
        output.extend(trace);
        OUTPUT.set(output);
    }))
}

/// Advances one player by exactly the frames in its plan. Turns at its end are made
/// in the state, but take no tick, so the trace does not show them. Outputs,
/// little-endian: `u32 state_len`, the encoded state, in which the player has
/// banked what the plan left of it, `u8` 0 or 1 for whether the
/// plan's zone is live in that state, then that player's trace.
///
/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_preview(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    plan_ptr: *const u8,
    plan_len: usize,
) -> u32 {
    // SAFETY: the caller guarantees both ranges are readable.
    let (state, plan) = unsafe {
        (
            slice::from_raw_parts(state_ptr, state_len),
            slice::from_raw_parts(plan_ptr, plan_len),
        )
    };
    status(
        with_sim(|sim| sim.preview(state, player, plan)).map(|preview| {
            let Preview {
                state,
                trace,
                zone_live,
            } = preview;
            let mut output = Vec::with_capacity(4 + state.len() + 1 + trace.len());
            output.extend((state.len() as u32).to_le_bytes());
            output.extend(state);
            output.push(u8::from(zone_live));
            output.extend(trace);
            OUTPUT.set(output);
        }),
    )
}

/// Outputs, little-endian, per player in index order: `i32 frags`, `u32 health`,
/// `u8 alive` (0 or 1). Works without [`sim_init`].
///
/// # Safety
///
/// `state_ptr` must be valid for reads of `state_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_scores(state_ptr: *const u8, state_len: usize) -> u32 {
    // SAFETY: the caller guarantees the range is readable.
    let state = unsafe { slice::from_raw_parts(state_ptr, state_len) };
    status(State::decode(state).map(|state| OUTPUT.set(state.scores())))
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_out_ptr() -> *const u8 {
    OUTPUT.with_borrow(|output| output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_out_len() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::Style;
    use crate::fixtures::{CONFIG, MAP};

    #[test]
    fn allocations_hold_their_full_length() {
        for len in [0, 1, 4096] {
            let ptr = sim_alloc(len);
            assert!(!ptr.is_null());
            // SAFETY: `ptr` is a live allocation of `len` bytes, freed once.
            unsafe {
                ptr.write_bytes(0xa5, len);
                let bytes = std::slice::from_raw_parts(ptr, len);
                assert!(bytes.iter().all(|byte| *byte == 0xa5));
                sim_free(ptr, len);
            }
        }
    }

    /// Runs `test` on its own thread, so it starts with no context or output
    /// however the test runner schedules tests.
    fn with_fresh_instance(test: fn()) {
        std::thread::spawn(test).join().unwrap();
    }

    fn init(config: &[u8], map: &[u8]) -> u32 {
        // SAFETY: both slices are readable.
        unsafe { sim_init(config.as_ptr(), config.len(), map.as_ptr(), map.len()) }
    }

    fn validate_plan(state: &[u8], player: u32, plan: &[u8]) -> u32 {
        let (state_ptr, plan_ptr) = (state.as_ptr(), plan.as_ptr());
        // SAFETY: both slices are readable.
        unsafe { sim_validate_plan(state_ptr, state.len(), player, plan_ptr, plan.len()) }
    }

    /// The state at match start, with ticks banked by the first player.
    fn state_with_banked(player_count: u32, banked: u16) -> Vec<u8> {
        let sim = Sim::new(CONFIG, MAP).unwrap();
        let state = sim.initial_state(player_count, 0).unwrap();
        let mut state = State::decode(&state).unwrap();
        state.players[0].banked = banked;
        state.encode()
    }

    fn output() -> Vec<u8> {
        // SAFETY: the output buffer is untouched since the last call.
        unsafe { slice::from_raw_parts(sim_out_ptr(), sim_out_len()) }.to_vec()
    }

    #[test]
    fn calls_before_init_report_not_initialised() {
        with_fresh_instance(|| {
            let bytes = [0u8; 2];
            let (ptr, len) = (bytes.as_ptr(), bytes.len());
            assert_eq!(sim_initial_state(1, 0), 1);
            assert_eq!(sim_zone_reserved_ticks(1.0), 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_aim(ptr, len, 0, 0, 0) }, 1);
            assert_eq!(validate_plan(&bytes, 0, &bytes), 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_resolve(ptr, len, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_preview(ptr, len, 0, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_grenade_path(ptr, len, 0, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_bot_plan(ptr, len, 0, 0, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_burst(ptr, len, 0, ptr, len) }, 1);
            assert_eq!(sim_grenade_reserved_ticks(), 0);
            assert_eq!(sim_ticks_per_slice(), 0);
            assert_eq!(sim_turn_cap(), 0);
            assert_eq!(sim_out_len(), 0);
        });
    }

    #[test]
    fn failed_init_leaves_the_instance_uninitialised() {
        with_fresh_instance(|| {
            assert_eq!(init(b"{}", MAP), 2);
            assert_eq!(init(CONFIG, b"{}"), 3);
            assert_eq!(sim_initial_state(1, 0), 1);
        });
    }

    #[test]
    fn initial_state_fills_the_output() {
        with_fresh_instance(|| {
            assert_eq!(init(CONFIG, MAP), 0);
            assert_eq!(sim_out_len(), 0);
            assert_eq!(sim_initial_state(6, u64::MAX), 0);
            let state = output();
            let expected = Sim::new(CONFIG, MAP).unwrap().initial_state(6, u64::MAX);
            let expected = expected.unwrap();
            assert_eq!(state, expected);

            assert_eq!(sim_initial_state(9, 0), 6);
            assert_eq!(sim_initial_state(1, 0), 0);
            assert_eq!(sim_out_len(), 24 + 37);
        });
    }

    #[test]
    fn resolve_outputs_hash_state_and_trace() {
        with_fresh_instance(|| {
            let resolve = |state: &[u8], plans: &[u8]| {
                // SAFETY: both slices are readable.
                unsafe { sim_resolve(state.as_ptr(), state.len(), plans.as_ptr(), plans.len()) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(2, 0).unwrap();
            // Player 0 moves forward for one tick, player 1 idles.
            let plans = [1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(resolve(&state, &plans), 0);

            let expected = sim.resolve(&state, &plans).unwrap();
            let output = output();
            let state_end = 12 + 24 + 37 * 2;
            assert_eq!(output[..8], expected.hash.to_le_bytes());
            assert_eq!(output[8..12], (24 + 37 * 2u32).to_le_bytes());
            assert_eq!(output[12..state_end], expected.state);
            assert_eq!(output[state_end..], expected.trace);
            assert_eq!(expected.trace.len(), 3 + (25 * 2 + 9) * 60);
            assert_eq!(expected.trace[..3], [2, 60, 0]);

            assert_eq!(resolve(&state[1..], &plans), 4);
            assert_eq!(resolve(&state, &plans[..12]), 5);
        });
    }

    #[test]
    fn preview_outputs_state_and_trace() {
        with_fresh_instance(|| {
            let preview = |state: &[u8], player: u32, plan: &[u8]| {
                // SAFETY: both slices are readable.
                unsafe {
                    sim_preview(
                        state.as_ptr(),
                        state.len(),
                        player,
                        plan.as_ptr(),
                        plan.len(),
                    )
                }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(2, 0).unwrap();
            let plan = [1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(preview(&state, 1, &plan), 0);

            let expected = sim.preview(&state, 1, &plan).unwrap();
            let output = output();
            let state_end = 4 + 24 + 37 * 2;
            assert_eq!(output[..4], (24 + 37 * 2u32).to_le_bytes());
            assert_eq!(output[4..state_end], expected.state);
            assert_eq!(output[state_end], 0);
            assert_eq!(output[state_end + 1..], expected.trace);

            assert_eq!(preview(&state[1..], 1, &plan), 4);
            assert_eq!(preview(&state, 1, &plan[..10]), 5);
            assert_eq!(preview(&state, 2, &plan), 11);
        });
    }

    #[test]
    fn scores_are_output_per_player() {
        with_fresh_instance(|| {
            // SAFETY: the slice is readable.
            let scores = |state: &[u8]| unsafe { sim_scores(state.as_ptr(), state.len()) };
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(2, 0).unwrap();
            assert_eq!(scores(&state), 0);
            assert_eq!(output(), [0, 0, 0, 0, 100, 0, 0, 0, 1].repeat(2));
            assert_eq!(scores(&state[1..]), 4);
        });
    }

    #[test]
    fn derived_config_is_readable_after_init() {
        with_fresh_instance(|| {
            assert_eq!(init(CONFIG, MAP), 0);
            assert_eq!(sim_ticks_per_slice(), 60);
            assert_eq!(sim_turn_cap(), 600);
            assert_eq!(sim_grenade_reserved_ticks(), 0);
        });
    }

    #[test]
    fn grenade_path_is_output_with_its_length() {
        with_fresh_instance(|| {
            let path = |state: &[u8], player, plan: &[u8]| {
                let (state_ptr, plan_ptr) = (state.as_ptr(), plan.as_ptr());
                // SAFETY: both slices are readable.
                unsafe { sim_grenade_path(state_ptr, state.len(), player, plan_ptr, plan.len()) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(1, 0).unwrap();
            // 45 degrees up with half the power.
            let throw = [1, 0, 0, 0, 0, 0, 50, 0, 0, 0x94, 0x11];
            assert_eq!(path(&state, 0, &throw), 0);
            let expected = sim.grenade_path(&state, 0, &throw).unwrap();
            assert_eq!(expected.len(), 90);
            let output = output();
            assert_eq!(output[..4], 90u32.to_le_bytes());
            let positions = expected.as_flattened().iter();
            let positions: Vec<u8> = positions.flat_map(|value| value.to_le_bytes()).collect();
            assert_eq!(output[4..], positions);

            assert_eq!(path(&state, 0, &[0, 0, 0]), 0);
            // SAFETY: the output buffer is untouched since the last call.
            let nothing = unsafe { slice::from_raw_parts(sim_out_ptr(), sim_out_len()) };
            assert_eq!(nothing, [0; 4]);
            assert_eq!(path(&state, 0, &throw[..10]), 5);
            assert_eq!(path(&state, 1, &throw), 11);
            assert_eq!(path(&state[1..], 0, &throw), 4);
        });
    }

    #[test]
    fn bot_plan_is_output_for_every_style() {
        with_fresh_instance(|| {
            let bot_plan = |state: &[u8], player, style, memory: &[u8]| {
                let (state_ptr, memory_ptr) = (state.as_ptr(), memory.as_ptr());
                // SAFETY: both slices are readable.
                unsafe {
                    sim_bot_plan(
                        state_ptr,
                        state.len(),
                        player,
                        style,
                        memory_ptr,
                        memory.len(),
                    )
                }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(2, 0).unwrap();
            for (number, style) in (0..6).zip(Style::ALL) {
                let mut memory = vec![];
                // The second time with the memory of the first.
                for _ in 0..2 {
                    assert_eq!(bot_plan(&state, 0, number, &memory), 0);
                    let output = output();
                    let (len, rest) = output.split_first_chunk().unwrap();
                    let (plan, new_memory) = rest.split_at(u32::from_le_bytes(*len) as usize);
                    let expected = sim.bot_plan(&state, 0, style, &memory).unwrap();
                    assert_eq!(plan, expected.plan);
                    assert_eq!(new_memory, expected.memory);
                    assert_eq!(new_memory.is_empty(), style != Style::Adaptive);
                    assert_eq!(validate_plan(&state, 0, plan), 0);
                    memory = new_memory.to_vec();
                }
            }
            assert_eq!(bot_plan(&state, 0, 6, &[]), 15);
            assert_eq!(bot_plan(&state, 2, 0, &[]), 11);
            assert_eq!(bot_plan(&state[1..], 0, 0, &[]), 4);
        });
    }

    #[test]
    fn zone_reservation_is_output_as_u32() {
        with_fresh_instance(|| {
            assert_eq!(init(CONFIG, MAP), 0);
            assert_eq!(sim_zone_reserved_ticks(4.0), 0);
            assert_eq!(output(), 48u32.to_le_bytes());
            assert_eq!(sim_zone_reserved_ticks(4.5), 12);
        });
    }

    #[test]
    fn aim_outputs_a_point_or_nothing() {
        with_fresh_instance(|| {
            let aim = |state: &[u8], player, pitch_delta| {
                // SAFETY: the slice is readable.
                unsafe { sim_aim(state.as_ptr(), state.len(), player, 0, pitch_delta) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(1, 0).unwrap();
            assert_eq!(aim(&state, 0, -4500), 0);
            let point = sim.aim(&state, 0, 0, -4500).unwrap().unwrap();
            assert_eq!(output(), point.map(f32::to_le_bytes).concat());
            assert_eq!(aim(&state, 0, 8900), 0);
            assert_eq!(sim_out_len(), 0);
            assert_eq!(aim(&state, 1, 0), 11);
            assert_eq!(aim(&state[1..], 0, 0), 4);
        });
    }

    #[test]
    fn validate_plan_returns_the_plan_error_code() {
        with_fresh_instance(|| {
            assert_eq!(init(CONFIG, MAP), 0);
            let frames = |header: &[u8], count: usize, frame: [u8; 8]| {
                [header, frame.repeat(count).as_slice()].concat()
            };
            let zone = |count, radius: f32| {
                let anchor_and_radius = [0.0, 0.0, 0.0, radius].map(f32::to_le_bytes);
                [&[count, 0, 1], anchor_and_radius.as_flattened()].concat()
            };
            // 900 centidegrees to the left while walking.
            let fast = [1, 0, 0, 1, 0, 0, 0, 0x84, 0x03, 0, 0];
            let state = state_with_banked(2, 1);
            for (plan, code) in [
                (&[0, 0, 0][..], 0),
                (&[1, 0, 0], 5),
                (&frames(&[61, 0, 0], 61, [0; 8]), 7),
                (&[1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0], 8),
                (&[1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0], 9),
                (&[1, 0, 0, 1, 0, 0, 0, 0xff, 0x7f, 0, 0], 10),
                // The same without walking.
                (&[1, 0, 0, 0, 0, 0, 0, 0xff, 0x7f, 0, 0], 0),
                (&zone(0, 0.0), 12),
                (&frames(&zone(13, 4.0), 13, [0; 8]), 13),
                (&[1, 0, 0, 0, 0, 0, 101, 0, 0, 0, 0], 14),
                (&fast, 0),
            ] {
                assert_eq!(validate_plan(&state, 0, plan), code, "{plan:?}");
            }
            // The other player has nothing banked.
            assert_eq!(validate_plan(&state, 1, &fast), 10);
            assert_eq!(validate_plan(&state, 2, &fast), 11);
            assert_eq!(validate_plan(&state[1..], 0, &fast), 4);
        });
    }

    #[test]
    fn burst_outputs_what_is_left_the_cap_and_what_is_banked() {
        with_fresh_instance(|| {
            let burst = |state: &[u8], player, plan: &[u8]| {
                let (state_ptr, plan_ptr) = (state.as_ptr(), plan.as_ptr());
                // SAFETY: both slices are readable.
                unsafe { sim_burst(state_ptr, state.len(), player, plan_ptr, plan.len()) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let state = state_with_banked(2, 2);
            let walk = [1, 0, 0, 0, 0, 0, 0, 0];
            let jump = [0, 0, 1, 0, 0, 0, 0, 0];
            let plan =
                |frames: &[[u8; 8]]| [&[frames.len() as u8, 0, 0], frames.as_flattened()].concat();
            for (player, frames, expected) in [
                (0, &[][..], [2u32, 900, u32::MAX, 60]),
                (0, &[walk, [0; 8]], [1, 900, u32::MAX, 59]),
                // Off the ground.
                (0, &[jump], [1, 900, 600, 59]),
                (0, &[walk; 3], [0, 600, u32::MAX, 57]),
                (1, &[walk], [0, 600, u32::MAX, 59]),
            ] {
                assert_eq!(burst(&state, player, &plan(frames)), 0);
                assert_eq!(output(), expected.map(u32::to_le_bytes).concat());
            }
            assert_eq!(burst(&state, 0, &[1, 0, 0]), 5);
            assert_eq!(burst(&state, 2, &plan(&[])), 11);
            assert_eq!(burst(&state[1..], 0, &plan(&[])), 4);
        });
    }
}
