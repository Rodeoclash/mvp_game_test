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
use crate::{Preview, Resolved, Sim};

const ABI_VERSION: u32 = 5;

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

/// Largest view delta per tick in centidegrees, or 0 before a successful
/// [`sim_init`].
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

/// Outputs where a grenade that the player threw at the point `x`, `y`, `z` as
/// the next slice begins would be after each tick up to its blast, whether or not
/// the player has one: `u32 count`, then `count` times `3 x f32`, little-endian.
/// The first position is one tick after it left the eye, the last is that of the
/// blast.
///
/// # Safety
///
/// `state_ptr` must be valid for reads of `state_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_grenade_path(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    x: f32,
    y: f32,
    z: f32,
) -> u32 {
    // SAFETY: the caller guarantees the range is readable.
    let state = unsafe { slice::from_raw_parts(state_ptr, state_len) };
    status(
        with_sim(|sim| sim.grenade_path(state, player, [x, y, z])).map(|path| {
            let mut output = Vec::with_capacity(4 + 12 * path.len());
            output.extend((path.len() as u32).to_le_bytes());
            for position in path {
                put_vector(&mut output, position);
            }
            OUTPUT.set(output);
        }),
    )
}

/// Outputs the encoded plan of a bot that plays the player at index `player`.
/// `style` is 0 for a camper, 1 for a rusher, 2 for a strafer, 3 for a peeker and
/// 4 for a sieger. The plan is always valid.
///
/// # Safety
///
/// `state_ptr` must be valid for reads of `state_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_bot_plan(
    state_ptr: *const u8,
    state_len: usize,
    player: u32,
    style: u32,
) -> u32 {
    // SAFETY: the caller guarantees the range is readable.
    let state = unsafe { slice::from_raw_parts(state_ptr, state_len) };
    status(
        with_sim(|sim| sim.bot_plan(state, player, style.try_into()?)).map(|plan| OUTPUT.set(plan)),
    )
}

/// # Safety
///
/// `plan_ptr` must be valid for reads of `plan_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_validate_plan(plan_ptr: *const u8, plan_len: usize) -> u32 {
    // SAFETY: the caller guarantees the range is readable.
    let plan = unsafe { slice::from_raw_parts(plan_ptr, plan_len) };
    status(with_sim(|sim| sim.validate_plan(plan)))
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

/// Advances one player by exactly the frames in its plan. Outputs,
/// little-endian: `u32 state_len`, the encoded state, `u8` 0 or 1 for whether the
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

    fn validate_plan(plan: &[u8]) -> u32 {
        // SAFETY: the slice is readable.
        unsafe { sim_validate_plan(plan.as_ptr(), plan.len()) }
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
            assert_eq!(validate_plan(&bytes), 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_resolve(ptr, len, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_preview(ptr, len, 0, ptr, len) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_grenade_path(ptr, len, 0, 0.0, 0.0, 0.0) }, 1);
            // SAFETY: `ptr` is valid for `len` bytes.
            assert_eq!(unsafe { sim_bot_plan(ptr, len, 0, 0) }, 1);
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
            assert_eq!(sim_out_len(), 24 + 35);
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
            let plans = [1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(resolve(&state, &plans), 0);

            let expected = sim.resolve(&state, &plans).unwrap();
            let output = output();
            let state_end = 12 + 24 + 35 * 2;
            assert_eq!(output[..8], expected.hash.to_le_bytes());
            assert_eq!(output[8..12], (24 + 35 * 2u32).to_le_bytes());
            assert_eq!(output[12..state_end], expected.state);
            assert_eq!(output[state_end..], expected.trace);
            assert_eq!(expected.trace.len(), 3 + (25 * 2 + 9) * 60);
            assert_eq!(expected.trace[..3], [2, 60, 0]);

            assert_eq!(resolve(&state[1..], &plans), 4);
            assert_eq!(resolve(&state, &plans[..11]), 5);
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
            let plan = [1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            assert_eq!(preview(&state, 1, &plan), 0);

            let expected = sim.preview(&state, 1, &plan).unwrap();
            let output = output();
            let state_end = 4 + 24 + 35 * 2;
            assert_eq!(output[..4], (24 + 35 * 2u32).to_le_bytes());
            assert_eq!(output[4..state_end], expected.state);
            assert_eq!(output[state_end], 0);
            assert_eq!(output[state_end + 1..], expected.trace);

            assert_eq!(preview(&state[1..], 1, &plan), 4);
            assert_eq!(preview(&state, 1, &plan[..9]), 5);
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
            assert_eq!(sim_grenade_reserved_ticks(), 36);
        });
    }

    #[test]
    fn grenade_path_is_output_with_its_length() {
        with_fresh_instance(|| {
            let path = |state: &[u8], player, x| {
                // SAFETY: the slice is readable.
                unsafe { sim_grenade_path(state.as_ptr(), state.len(), player, x, 0.0, 6.0) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(1, 0).unwrap();
            assert_eq!(path(&state, 0, -16.0), 0);
            let expected = sim.grenade_path(&state, 0, [-16.0, 0.0, 6.0]).unwrap();
            assert_eq!(expected.len(), 90);
            let output = output();
            assert_eq!(output[..4], 90u32.to_le_bytes());
            let positions = expected.as_flattened().iter();
            let positions: Vec<u8> = positions.flat_map(|value| value.to_le_bytes()).collect();
            assert_eq!(output[4..], positions);

            assert_eq!(path(&state, 0, f32::NAN), 14);
            assert_eq!(path(&state, 1, 0.0), 11);
            assert_eq!(path(&state[1..], 0, 0.0), 4);
        });
    }

    #[test]
    fn bot_plan_is_output_for_every_style() {
        with_fresh_instance(|| {
            let bot_plan = |state: &[u8], player, style| {
                // SAFETY: the slice is readable.
                unsafe { sim_bot_plan(state.as_ptr(), state.len(), player, style) }
            };
            assert_eq!(init(CONFIG, MAP), 0);
            let sim = Sim::new(CONFIG, MAP).unwrap();
            let state = sim.initial_state(2, 0).unwrap();
            for (number, style) in (0..5).zip(crate::bot::Style::ALL) {
                assert_eq!(bot_plan(&state, 0, number), 0);
                let plan = output();
                assert_eq!(plan, sim.bot_plan(&state, 0, style).unwrap());
                assert_eq!(validate_plan(&plan), 0);
            }
            assert_eq!(bot_plan(&state, 0, 5), 15);
            assert_eq!(bot_plan(&state, 2, 0), 11);
            assert_eq!(bot_plan(&state[1..], 0, 0), 4);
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
            let mut too_long = vec![61, 0, 0];
            too_long.resize(3 + 7 * 61, 0);
            // A zone of radius 0, then one of the largest radius with 13 frames.
            let mut bad_zone = vec![0, 0, 1];
            bad_zone.resize(3 + 16, 0);
            let mut over_budget = vec![13, 0, 1];
            over_budget.resize(3 + 16 + 7 * 13, 0);
            over_budget[15..19].copy_from_slice(&4f32.to_le_bytes());
            assert_eq!(validate_plan(&[0, 0, 0]), 0);
            assert_eq!(validate_plan(&[1, 0, 0]), 5);
            assert_eq!(validate_plan(&too_long), 7);
            assert_eq!(validate_plan(&[1, 0, 0, 2, 0, 0, 0, 0, 0, 0]), 8);
            assert_eq!(validate_plan(&[1, 0, 0, 0, 0, 2, 0, 0, 0, 0]), 9);
            assert_eq!(validate_plan(&[1, 0, 0, 0, 0, 0, 0xff, 0x7f, 0, 0]), 10);
            assert_eq!(validate_plan(&bad_zone), 12);
            assert_eq!(validate_plan(&over_budget), 13);
        });
    }
}
