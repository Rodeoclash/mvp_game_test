//! Shared by the integration tests: fixtures, plan builders, trace decoding and
//! the golden scenarios.
#![allow(dead_code, reason = "each test binary uses only part of this module")]

use fps_sim::Sim;
use fps_sim::plan::Frame;
use fps_sim::resolve::{TRACE_HEADER_LEN, TRACE_RECORD_LEN};
use fps_sim::state::{Player, State};

const CONFIG: &[u8] = include_bytes!("../../../server/priv/sim_fixtures/config.json");
const MAP: &[u8] = include_bytes!("../../../server/priv/static/maps/arena01.json");

/// Ticks in one slice under the fixture config.
pub const TICKS: usize = 60;
/// Largest view delta per tick under the fixture config, in centidegrees.
pub const TURN_CAP: i16 = 600;

pub const IDLE: Frame = Frame {
    forward: 0,
    strafe: 0,
    jump: false,
    yaw_delta: 0,
    pitch_delta: 0,
};
pub const FORWARD: Frame = Frame { forward: 1, ..IDLE };
pub const BACK: Frame = Frame {
    forward: -1,
    ..IDLE
};
pub const RIGHT: Frame = Frame { strafe: 1, ..IDLE };
pub const JUMP: Frame = Frame { jump: true, ..IDLE };

pub fn sim() -> Sim {
    Sim::new(CONFIG, MAP).unwrap()
}

/// One player's input for a slice, built frame by frame.
#[derive(Clone, Debug, Default)]
pub struct Plan(pub Vec<Frame>);

impl Plan {
    /// Appends `ticks` copies of `frame`.
    pub fn hold(mut self, frame: Frame, ticks: usize) -> Plan {
        self.0.extend(std::iter::repeat_n(frame, ticks));
        self
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = (self.0.len() as u16).to_le_bytes().to_vec();
        for frame in &self.0 {
            bytes.extend([
                frame.forward as u8,
                frame.strafe as u8,
                u8::from(frame.jump),
            ]);
            bytes.extend(frame.yaw_delta.to_le_bytes());
            bytes.extend(frame.pitch_delta.to_le_bytes());
        }
        bytes
    }
}

/// The empty plan: stand still for the whole slice.
pub fn idle() -> Plan {
    Plan::default()
}

pub fn forward(ticks: usize) -> Plan {
    idle().hold(FORWARD, ticks)
}

/// Turns left on the spot at the turn-rate cap, 6 degrees per tick.
pub fn turn_left(ticks: usize) -> Plan {
    idle().hold(
        Frame {
            yaw_delta: TURN_CAP,
            ..IDLE
        },
        ticks,
    )
}

/// Encodes one slice's plans back to back, as `Sim::resolve` takes them.
pub fn encode_plans(plans: &[Plan]) -> Vec<u8> {
    plans.iter().flat_map(Plan::encode).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TracePoint {
    pub pos: [f32; 3],
    pub yaw: i32,
    pub pitch: i32,
    pub grounded: bool,
}

/// Decodes a trace into one list of points per tick, indexed by player.
pub fn decode_trace(trace: &[u8]) -> Vec<Vec<TracePoint>> {
    let (header, body) = trace.split_first_chunk::<TRACE_HEADER_LEN>().unwrap();
    let [player_count, ticks0, ticks1] = *header;
    let (records, rest) = body.as_chunks::<TRACE_RECORD_LEN>();
    assert!(rest.is_empty());
    let ticks: Vec<_> = records
        .chunks_exact(usize::from(player_count))
        .map(|tick| tick.iter().map(decode_point).collect())
        .collect();
    assert_eq!(
        ticks.len(),
        usize::from(u16::from_le_bytes([ticks0, ticks1]))
    );
    assert_eq!(records.len(), ticks.len() * usize::from(player_count));
    ticks
}

fn decode_point(record: &[u8; TRACE_RECORD_LEN]) -> TracePoint {
    let (words, tail) = record.as_chunks::<4>();
    assert!(tail[0] <= 1);
    TracePoint {
        pos: [0, 1, 2].map(|axis| f32::from_le_bytes(words[axis])),
        yaw: i32::from_le_bytes(words[3]),
        pitch: i32::from_le_bytes(words[4]),
        grounded: tail[0] == 1,
    }
}

/// One player's path through consecutive slices.
pub struct Run {
    pub end: Player,
    /// One point per tick, over all slices.
    pub trace: Vec<TracePoint>,
}

impl Run {
    pub fn max_y(&self) -> f32 {
        self.trace
            .iter()
            .map(|point| point.pos[1])
            .fold(f32::MIN, f32::max)
    }
}

/// Plays one plan per slice for the player at `spawn`, everyone else idle.
pub fn run(spawn: usize, slices: &[Plan]) -> Run {
    let sim = sim();
    let mut state = sim.initial_state(spawn as u32 + 1).unwrap();
    let mut trace = Vec::new();
    for plan in slices {
        let mut plans = vec![idle(); spawn + 1];
        plans[spawn] = plan.clone();
        let resolved = sim.resolve(&state, &encode_plans(&plans)).unwrap();
        trace.extend(
            decode_trace(&resolved.trace)
                .iter()
                .map(|players| players[spawn]),
        );
        state = resolved.state;
    }
    Run {
        end: State::decode(&state).unwrap().players[spawn],
        trace,
    }
}

/// A match recorded in `golden.json`.
pub struct Scenario {
    pub name: &'static str,
    /// Per slice, one plan per player.
    pub slices: Vec<Vec<Plan>>,
}

pub fn scenarios() -> [Scenario; 3] {
    [
        Scenario {
            name: "solo_walk_turn_jump",
            slices: solo_walk_turn_jump(),
        },
        Scenario {
            name: "ramp_and_step",
            slices: ramp_and_step(),
        },
        Scenario {
            name: "six_players_mixed",
            slices: six_players_mixed(),
        },
    ]
}

fn solo_walk_turn_jump() -> Vec<Vec<Plan>> {
    let look_up = Frame {
        pitch_delta: 300,
        ..FORWARD
    };
    let running_jump = Frame {
        jump: true,
        ..FORWARD
    };
    vec![
        vec![forward(60)],
        vec![turn_left(15).hold(BACK, 45)],
        vec![idle().hold(running_jump, 1).hold(look_up, 40)],
        vec![idle().hold(RIGHT, 30).hold(JUMP, 1)],
    ]
}

/// Players 0 and 1 cross the step from both sides, facing east; player 2 climbs
/// the west ramp onto the deck.
fn ramp_and_step() -> Vec<Vec<Plan>> {
    let turn_right = Frame {
        yaw_delta: -TURN_CAP,
        ..IDLE
    };
    // The step is 2 m closer to the centre than spawns 0 and 1.
    let approach = forward(17).hold(turn_right, 15);
    let slice = |player0, player1| vec![player0, player1, forward(60)];
    let back = |ticks| idle().hold(BACK, ticks);
    vec![
        slice(approach.clone().hold(FORWARD, 28), approach.hold(BACK, 28)),
        slice(forward(60), back(60)),
        slice(forward(60), back(60)),
    ]
}

fn six_players_mixed() -> Vec<Vec<Plan>> {
    let mut random = Lcg(1);
    let mut plan = || Plan((0..TICKS).map(|_| random.frame()).collect());
    (0..5).map(|_| (0..6).map(|_| plan()).collect()).collect()
}

/// 64-bit linear congruential generator, so the recorded plans depend on no
/// library's random stream.
struct Lcg(u64);

impl Lcg {
    fn range(&mut self, min: i16, max: i16) -> i16 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let span = (max - min + 1) as u64;
        min + ((self.0 >> 32) % span) as i16
    }

    fn frame(&mut self) -> Frame {
        Frame {
            forward: self.range(-1, 1) as i8,
            strafe: self.range(-1, 1) as i8,
            jump: self.range(0, 29) == 0,
            yaw_delta: self.range(-500, 500),
            pitch_delta: self.range(-300, 300),
        }
    }
}
