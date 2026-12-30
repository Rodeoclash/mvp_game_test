//! Shared by the integration tests: fixtures, plan builders, trace decoding and
//! the golden scenarios.
#![allow(dead_code, reason = "each test binary uses only part of this module")]

use std::ops::Range;

use fps_sim::bot::Style;
use fps_sim::plan::{Frame, Window, Zone};
use fps_sim::rng::Rng;
use fps_sim::state::{ALIVE, Bullet, GROUNDED, Player, State};
use fps_sim::trace::{self, BURST, Event, EventKind, ZONE_LIVE, ZONE_UP};
use fps_sim::{BotPlan, Sim};
use serde_json::Value;

const CONFIG: &[u8] = include_bytes!("../../../server/priv/sim_fixtures/config.json");

/// The map that most tests play on.
pub const ARENA: &str = "arena01";
pub const OFFICE: &str = "office01";
pub const CAMPUS: &str = "campus01";
/// The office for two sides.
pub const HEADQUARTERS: &str = "office02";
pub const MAPS: [&str; 4] = [OFFICE, ARENA, CAMPUS, HEADQUARTERS];

/// Ticks in one slice under the fixture config.
pub const TICKS: usize = 60;
/// Largest view delta of a frame under the fixture config, in centidegrees.
pub const TURN_CAP: i16 = 600;
/// The same in a burst frame.
pub const BURST_TURN_CAP: i16 = 900;

pub const IDLE: Frame = Frame {
    forward: 0,
    strafe: 0,
    jump: false,
    throw: false,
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
pub const THROW: Frame = Frame {
    throw: true,
    ..IDLE
};

/// Yaws.
pub const NORTH: i32 = 0;
pub const WEST: i32 = 9000;
pub const SOUTH: i32 = 18000;
pub const EAST: i32 = 27000;

/// The file of a map.
pub fn map(name: &str) -> &'static [u8] {
    match name {
        ARENA => include_bytes!("../../../server/priv/static/maps/arena01.json"),
        OFFICE => include_bytes!("../../../server/priv/static/maps/office01.json"),
        CAMPUS => include_bytes!("../../../server/priv/static/maps/campus01.json"),
        HEADQUARTERS => include_bytes!("../../../server/priv/static/maps/office02.json"),
        other => panic!("unknown map {other}"),
    }
}

pub fn sim() -> Sim {
    sim_on(ARENA)
}

pub fn sim_on(map: &str) -> Sim {
    sim_on_with(map, &[])
}

/// The simulation with some constants of the fixture config changed.
pub fn sim_with(constants: &[(&str, f64)]) -> Sim {
    sim_on_with(ARENA, constants)
}

pub fn sim_on_with(name: &str, constants: &[(&str, f64)]) -> Sim {
    let mut config: Value = serde_json::from_slice(CONFIG).unwrap();
    for (key, value) in constants {
        assert!(!config[key].is_null(), "unknown constant {key}");
        // Integer constants refuse numbers written with a decimal point.
        config[key] = if config[key].is_u64() {
            (*value as u64).into()
        } else {
            (*value).into()
        };
    }
    Sim::new(config.to_string().as_bytes(), map(name)).unwrap()
}

/// One player's input for a slice, built frame by frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub frames: Vec<Frame>,
    pub windows: Vec<Window>,
}

impl Plan {
    /// Appends `ticks` copies of `frame`.
    pub fn hold(mut self, frame: Frame, ticks: usize) -> Plan {
        self.frames.extend(std::iter::repeat_n(frame, ticks));
        self
    }

    /// Has a zone up for the whole slice.
    pub fn watch(self, anchor: [f32; 3], radius: f32) -> Plan {
        self.watch_during(0..TICKS, anchor, radius)
    }

    /// Raises a zone in the tick at the start of the range, and lowers it at its end.
    pub fn watch_during(mut self, ticks: Range<usize>, anchor: [f32; 3], radius: f32) -> Plan {
        self.windows.push(Window {
            start: ticks.start as u16,
            end: ticks.end as u16,
            kept: false,
            zone: Zone { anchor, radius },
        });
        self
    }

    /// Goes on with the zone of the slice before until the tick `end`.
    pub fn keep_until(mut self, end: usize) -> Plan {
        self.windows.push(Window {
            start: 0,
            end: end as u16,
            kept: true,
            // Whatever it says here does not count.
            zone: Zone {
                anchor: [f32::NAN; 3],
                radius: 0.0,
            },
        });
        self
    }

    /// Whether a zone is up in the tick.
    pub fn is_up(&self, tick: usize) -> bool {
        let mut windows = self.windows.iter();
        windows.any(|window| (window.start.into()..window.end.into()).contains(&tick))
    }

    /// Appends a frame that does nothing but throw a grenade along the view.
    pub fn throw(self) -> Plan {
        self.hold(THROW, 1)
    }

    /// Appends the frames that turn by this much on the spot, as fast as the fixture
    /// config allows: 15 for a quarter turn.
    pub fn turn(mut self, yaw_delta: i16, pitch_delta: i16) -> Plan {
        let [yaw, pitch] = [yaw_delta, pitch_delta].map(i32::from);
        // A turn on both axes is a little slower, to leave room for rounding.
        let is_straight = yaw == 0 || pitch == 0;
        let cap = f64::from(TURN_CAP) - if is_straight { 0.0 } else { 2.0 };
        let ticks = (f64::from(yaw).hypot(f64::from(pitch)) / cap).ceil() as i32;
        for tick in 0..ticks {
            let part = |whole: i32| (whole * (tick + 1) / ticks - whole * tick / ticks) as i16;
            self.frames.push(turn(part(yaw), part(pitch)));
        }
        self
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = (self.frames.len() as u16).to_le_bytes().to_vec();
        bytes.push(self.windows.len() as u8);
        for window in &self.windows {
            bytes.extend(window.start.to_le_bytes());
            bytes.extend(window.end.to_le_bytes());
            bytes.push(window.kept.into());
            let Zone { anchor, radius } = window.zone;
            for value in anchor.into_iter().chain([radius]) {
                bytes.extend(value.to_le_bytes());
            }
        }
        for frame in &self.frames {
            let flags = u8::from(frame.jump) | u8::from(frame.throw) << 1;
            bytes.extend([frame.forward as u8, frame.strafe as u8, flags]);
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

/// A frame that only turns.
pub fn turn(yaw_delta: i16, pitch_delta: i16) -> Frame {
    Frame {
        yaw_delta,
        pitch_delta,
        ..IDLE
    }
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
    /// Yaw and pitch.
    pub aim: (i32, i32),
    pub aim_progress: u8,
    pub grounded: bool,
    pub health: u32,
    pub alive: bool,
    pub zone_live: bool,
    pub zone_up: bool,
    pub burst: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceBullet {
    pub id: u32,
    pub owner: u8,
    pub pos: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceGrenade {
    pub owner: u8,
    pub pos: [f32; 3],
    pub fuse: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub players: Vec<TracePoint>,
    pub bullets: Vec<TraceBullet>,
    pub grenades: Vec<TraceGrenade>,
    pub events: Vec<Event>,
}

/// Takes values off the front of an encoded trace.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let (value, rest) = self.0.split_first_chunk().unwrap();
        self.0 = rest;
        *value
    }

    fn u8(&mut self) -> u8 {
        self.bytes::<1>()[0]
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.bytes())
    }

    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.bytes())
    }

    fn vector(&mut self) -> [f32; 3] {
        [(); 3].map(|()| f32::from_le_bytes(self.bytes()))
    }

    fn player(&mut self) -> TracePoint {
        let (pos, yaw, pitch) = (self.vector(), self.i32(), self.i32());
        let aim = (self.i32(), self.i32());
        let aim_progress = self.u8();
        let health = self.u32();
        let flags = self.u8();
        assert_eq!(flags & !(GROUNDED | ALIVE | ZONE_LIVE | BURST | ZONE_UP), 0);
        // One that is live is up.
        assert!(flags & ZONE_LIVE == 0 || flags & ZONE_UP != 0);
        TracePoint {
            pos,
            yaw,
            pitch,
            aim,
            aim_progress,
            grounded: flags & GROUNDED != 0,
            health,
            alive: flags & ALIVE != 0,
            zone_live: flags & ZONE_LIVE != 0,
            zone_up: flags & ZONE_UP != 0,
            burst: flags & BURST != 0,
        }
    }

    fn bullet(&mut self) -> TraceBullet {
        TraceBullet {
            id: self.u32(),
            owner: self.u8(),
            pos: self.vector(),
        }
    }

    fn grenade(&mut self) -> TraceGrenade {
        TraceGrenade {
            owner: self.u8(),
            pos: self.vector(),
            fuse: self.i32(),
        }
    }

    fn bool(&mut self) -> bool {
        match self.u8() {
            0 => false,
            1 => true,
            other => panic!("{other} is not a boolean"),
        }
    }

    fn event(&mut self) -> Event {
        let kind = self.u8();
        Event {
            owner: self.u8(),
            point: self.vector(),
            kind: match kind {
                trace::SHOT => EventKind::Shot {
                    bullet: self.u32(),
                    direction: self.vector(),
                },
                trace::HIT => EventKind::Hit {
                    bullet: self.u32(),
                    victim: self.u8(),
                    killed: self.bool(),
                },
                trace::IMPACT => EventKind::Impact { bullet: self.u32() },
                trace::BLAST => EventKind::Blast,
                trace::BLAST_HIT => EventKind::BlastHit {
                    victim: self.u8(),
                    damage: self.u32(),
                    killed: self.bool(),
                },
                other => panic!("unknown event {other}"),
            },
        }
    }
}

pub fn decode_trace(trace: &[u8]) -> Vec<Tick> {
    let mut reader = Reader(trace);
    let player_count = reader.u8();
    let tick_count = u16::from_le_bytes(reader.bytes());
    let ticks = (0..tick_count)
        .map(|_| Tick {
            players: (0..player_count).map(|_| reader.player()).collect(),
            bullets: (0..reader.u32()).map(|_| reader.bullet()).collect(),
            grenades: (0..reader.u8()).map(|_| reader.grenade()).collect(),
            events: (0..reader.u32()).map(|_| reader.event()).collect(),
        })
        .collect();
    assert!(reader.0.is_empty());
    ticks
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
    let mut state = sim.initial_state(spawn as u32 + 1, 0).unwrap();
    let mut trace = Vec::new();
    for plan in slices {
        let mut plans = vec![idle(); spawn + 1];
        plans[spawn] = plan.clone();
        let resolved = sim.resolve(&state, &encode_plans(&plans)).unwrap();
        trace.extend(
            decode_trace(&resolved.trace)
                .iter()
                .map(|tick| tick.players[spawn]),
        );
        state = resolved.state;
    }
    Run {
        end: State::decode(&state).unwrap().players[spawn],
        trace,
    }
}

pub fn length(vector: [f32; 3]) -> f32 {
    vector.iter().map(|value| value * value).sum::<f32>().sqrt()
}

pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    length([0, 1, 2].map(|axis| a[axis] - b[axis]))
}

/// Distance between two bodies of the fixture size, negative if they overlap:
/// upright capsules, 0.8 wide, around axes that are 1 m long.
pub fn separation(a: [f32; 3], b: [f32; 3]) -> f32 {
    let above = ((a[1] - b[1]).abs() - 1.0).max(0.0);
    length([a[0] - b[0], above, a[2] - b[2]]) - 0.8
}

/// A player of full health who stands at `pos`.
pub fn player(pos: [f32; 3], yaw: i32) -> Player {
    Player {
        pos,
        vel_y: 0.0,
        yaw,
        pitch: 0,
        grounded: true,
        health: 100,
        frags: 0,
        cooldown: 0,
        banked: 0,
        focus: None,
        watch: None,
    }
}

pub fn match_of(players: &[Player]) -> State {
    State {
        slice_index: 0,
        rng: Rng(0),
        next_bullet_id: 0,
        players: players.to_vec(),
        bullets: vec![],
        grenades: vec![],
    }
}

/// A bullet of the match's usual speed, flying towards `target`.
pub fn bullet(id: u32, owner: u8, pos: [f32; 3], target: [f32; 3]) -> Bullet {
    let offset = [0, 1, 2].map(|axis| target[axis] - pos[axis]);
    let length = length(offset);
    Bullet {
        id,
        pos,
        vel: offset.map(|value| value / length * 60.0),
        owner,
    }
}

/// Resolves one slice.
pub fn play(sim: &Sim, state: &State, plans: &[Plan]) -> (State, Vec<Tick>) {
    let resolved = sim.resolve(&state.encode(), &encode_plans(plans)).unwrap();
    (
        State::decode(&resolved.state).unwrap(),
        decode_trace(&resolved.trace),
    )
}

/// A match recorded in `golden.json`.
pub struct Scenario {
    pub name: &'static str,
    pub map: &'static str,
    pub seed: u64,
    /// Per slice, one plan per player.
    pub slices: Vec<Vec<Plan>>,
}

pub fn scenarios() -> [Scenario; 10] {
    [
        Scenario {
            name: "solo_walk_turn_jump",
            map: ARENA,
            seed: 0,
            slices: solo_walk_turn_jump(),
        },
        Scenario {
            name: "ramp_and_step",
            map: ARENA,
            seed: 0,
            slices: ramp_and_step(),
        },
        Scenario {
            name: "six_players_mixed",
            map: ARENA,
            seed: 0,
            slices: six_players_mixed(),
        },
        Scenario {
            name: "combat",
            map: ARENA,
            // Above 2^53, where a host that reads it as a double would lose bits.
            seed: 0xfedc_ba98_7654_3211,
            slices: combat(),
        },
        Scenario {
            name: "blocking",
            map: ARENA,
            seed: 0,
            slices: blocking(),
        },
        Scenario {
            name: "grenades",
            map: ARENA,
            seed: 0,
            slices: grenades(),
        },
        Scenario {
            name: "bots",
            map: OFFICE,
            seed: 7,
            slices: bots(7),
        },
        Scenario {
            name: "burst",
            map: ARENA,
            seed: 11,
            slices: burst(),
        },
        Scenario {
            name: "adaptive",
            map: CAMPUS,
            seed: 5,
            slices: adaptive(5),
        },
        Scenario {
            name: "human",
            map: OFFICE,
            seed: 9,
            slices: human(9),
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
        vec![idle().turn(9000, 0).hold(BACK, 45)],
        // The turn at the end begins in mid-air.
        vec![
            idle()
                .hold(running_jump, 1)
                .hold(look_up, 20)
                .turn(12000, -3000),
        ],
        vec![idle().hold(RIGHT, 30).turn(-17000, 100).hold(JUMP, 1)],
    ]
}

/// Players 0 and 1 cross the step from both sides, facing east; player 2 climbs
/// the west ramp onto the deck.
fn ramp_and_step() -> Vec<Vec<Plan>> {
    // The step is 2 m closer to the centre than spawns 0 and 1.
    let approach = forward(17).turn(-9000, 0);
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
    let mut plan = || Plan {
        frames: (0..TICKS).map(|_| random.frame()).collect(),
        windows: vec![],
    };
    (0..5).map(|_| (0..6).map(|_| plan()).collect()).collect()
}

/// Players 0 and 1 kill players 2 and 3 along the side walls. Those respawn at
/// the ends of the middle aisle, 34 m apart, and fight there across slices.
fn combat() -> Vec<Vec<Plan>> {
    let strafe_left = Frame { strafe: -1, ..IDLE };
    let north = [0.0, 0.9, -16.0];
    let south = [0.0, 0.9, 18.0];
    vec![
        vec![
            idle().watch([-16.0, 0.9, 2.0], 1.0),
            forward(20).watch([16.0, 0.9, 2.0], 2.5),
            idle(),
            idle().turn(9000, 0),
        ],
        // Player 0 keeps its zone, and lowers it in the slice after. Player 2 lowers its own
        // for a few steps.
        vec![
            idle().keep_until(60),
            idle().turn(9000, 0),
            idle().watch(south, 3.0),
            idle().hold(RIGHT, 20).watch(north, 1.5),
        ],
        vec![
            forward(60).keep_until(20),
            forward(20),
            forward(10)
                .watch_during(10..30, south, 4.0)
                .watch_during(30..45, south, 1.0)
                .watch_during(50..60, south, 3.0),
            idle().hold(strafe_left, 20).watch(north, 1.5),
        ],
        vec![
            idle(),
            idle().hold(JUMP, 1),
            forward(10).watch_during(15..60, south, 3.0),
            idle().watch(north, 1.5),
        ],
    ]
}

/// Players 0 and 2 meet along the west wall and players 1 and 3 along the east
/// wall, the latter in mid-air. Then players 0 and 1 push on, player 0 a little
/// to the side, so that it gets past.
fn blocking() -> Vec<Vec<Plan>> {
    let leap = |frame| {
        let jump = Frame {
            jump: true,
            ..frame
        };
        idle().hold(frame, 45).hold(jump, 1).hold(frame, 14)
    };
    let back = idle().hold(BACK, 60);
    vec![
        vec![forward(60), leap(FORWARD), back.clone(), leap(BACK)],
        vec![
            idle().hold(RIGHT, 4).hold(FORWARD, 56),
            forward(60),
            idle(),
            idle(),
        ],
        vec![back.clone(), forward(60), forward(60), back],
    ]
}

/// Player 0 walks, looks up to throw a grenade at player 2, looks back and goes on
/// under a zone. Player 1 throws one against the east wall in the middle of a jump.
/// Player 0 tries again two slices in a row, too early, and in the third it can.
/// Player 2 throws one while it walks.
fn grenades() -> Vec<Vec<Plan>> {
    let mut slices = vec![vec![idle(); 4]; 6];
    let lob = |plan: Plan| plan.turn(0, 1500).throw().turn(0, -1500);
    slices[0][0] = lob(forward(20)).hold(FORWARD, 20).watch(AT_2, 1.0);
    slices[0][1] = idle()
        .turn(-6000, 0)
        .hold(JUMP, 1)
        .hold(IDLE, 9)
        .turn(0, 500)
        .throw();
    slices[1][0] = lob(idle());
    slices[1][3] = forward(60);
    slices[2][0] = lob(idle());
    slices[3][0] = lob(idle().hold(BACK, 30));
    let walking = Frame {
        throw: true,
        yaw_delta: TURN_CAP,
        ..RIGHT
    };
    slices[3][2] = idle().turn(3000, 2000).hold(RIGHT, 20).hold(walking, 1);
    slices
}

/// The middle of player 2's body as it starts on the arena.
const AT_2: [f32; 3] = [-16.0, 0.9, 2.0];

/// Player 0 banks a whole slice and runs up to player 2 in a burst, turning faster
/// than it otherwise could. Player 1 banks the ticks without its zone and spends them
/// on jumps and turns. Player 2 shoots at both, and player 3 banks beside a throw.
fn burst() -> Vec<Vec<Plan>> {
    let curve = |yaw_delta| Frame {
        yaw_delta,
        ..FORWARD
    };
    let north = [16.0, 0.9, 2.0];
    vec![
        vec![
            idle(),
            idle().watch_during(24..48, north, 2.25),
            idle(),
            idle().turn(9000, 3000).throw(),
        ],
        vec![
            idle()
                .hold(IDLE, 5)
                .hold(FORWARD, 30)
                .hold(curve(BURST_TURN_CAP), 20)
                .hold(curve(-TURN_CAP), 5),
            idle()
                .hold(JUMP, 1)
                .hold(curve(-BURST_TURN_CAP), 10)
                .hold(curve(BURST_TURN_CAP), 10)
                .hold(RIGHT, 20),
            idle().hold(BACK, 30),
            idle().hold(BACK, 24).hold(FORWARD, 30),
        ],
        vec![
            forward(60),
            forward(20).watch(north, 1.0),
            idle().turn(18000, 0).watch([-16.0, 0.9, 16.0], 0.5),
            forward(40),
        ],
        vec![idle().hold(BACK, 60), forward(60), forward(60), idle()],
    ]
}

/// Two adaptive bots, a camper and a rusher outside, inside and upstairs.
fn adaptive(seed: u64) -> Vec<Vec<Plan>> {
    let styles = [
        Style::Adaptive,
        Style::Camper,
        Style::Rusher,
        Style::Adaptive,
    ];
    played_by(&styles, &sim_on(CAMPUS), seed, 16)
}

/// Two bots that play like people, an adaptive one and a camper.
fn human(seed: u64) -> Vec<Vec<Plan>> {
    let styles = [Style::Human, Style::Camper, Style::Human, Style::Adaptive];
    played_by(&styles, &sim_on(OFFICE), seed, 16)
}

/// One bot of each plain style.
fn bots(seed: u64) -> Vec<Vec<Plan>> {
    played_by(&Style::ALL[..5], &sim_on(OFFICE), seed, 16)
}

/// The plans of bots in a match, each with the trace of the last slice and the memory of
/// its last plan. They are
/// recorded like anyone's.
fn played_by(styles: &[Style], sim: &Sim, seed: u64, slices: usize) -> Vec<Vec<Plan>> {
    let mut state = sim.initial_state(styles.len() as u32, seed).unwrap();
    let mut memories = vec![vec![]; styles.len()];
    let mut trace = vec![];
    (0..slices)
        .map(|_| {
            let plans: Vec<Plan> = (0..)
                .zip(styles)
                .zip(&mut memories)
                .map(|((player, style), memory)| {
                    let (plan, new_memory) =
                        informed_plan(sim, &state, &trace, player, *style, memory);
                    *memory = new_memory;
                    plan
                })
                .collect();
            let resolved = sim.resolve(&state, &encode_plans(&plans)).unwrap();
            (state, trace) = (resolved.state, resolved.trace);
            plans
        })
        .collect()
}

/// The plan of a bot without a memory or a trace, which has to be valid.
pub fn bot_plan(sim: &Sim, state: &[u8], player: u32, style: Style) -> Plan {
    remembering_plan(sim, state, player, style, &[]).0
}

/// The plan of a bot that is not told where anyone went, and its new memory.
pub fn remembering_plan(
    sim: &Sim,
    state: &[u8],
    player: u32,
    style: Style,
    memory: &[u8],
) -> (Plan, Vec<u8>) {
    informed_plan(sim, state, &[], player, style, memory)
}

/// A bot's plan, which has to be valid, and its new memory. `trace` is that of the slice
/// before.
pub fn informed_plan(
    sim: &Sim,
    state: &[u8],
    trace: &[u8],
    player: u32,
    style: Style,
    memory: &[u8],
) -> (Plan, Vec<u8>) {
    let answer = sim.bot_plan(state, trace, player, style, memory);
    let BotPlan { plan, memory } = answer.unwrap();
    let is_valid = sim.validate_plan(state, player, &plan);
    assert_eq!(is_valid, Ok(()), "{player} {style:?}");
    (decode_plan(&plan), memory)
}

pub fn decode_plan(bytes: &[u8]) -> Plan {
    let mut reader = Reader(bytes);
    let count = u16::from_le_bytes(reader.bytes());
    let windows = (0..reader.u8())
        .map(|_| Window {
            start: u16::from_le_bytes(reader.bytes()),
            end: u16::from_le_bytes(reader.bytes()),
            kept: reader.bool(),
            zone: Zone {
                anchor: reader.vector(),
                radius: f32::from_le_bytes(reader.bytes()),
            },
        })
        .collect();
    let frames = (0..count)
        .map(|_| {
            let [forward, strafe, flags, yaw0, yaw1, pitch0, pitch1] = reader.bytes();
            assert_eq!(flags & !3, 0);
            Frame {
                forward: forward as i8,
                strafe: strafe as i8,
                jump: flags & 1 != 0,
                throw: flags & 2 != 0,
                yaw_delta: i16::from_le_bytes([yaw0, yaw1]),
                pitch_delta: i16::from_le_bytes([pitch0, pitch1]),
            }
        })
        .collect();
    assert!(reader.0.is_empty());
    Plan { windows, frames }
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
            throw: false,
            yaw_delta: self.range(-500, 500),
            pitch_delta: self.range(-300, 300),
        }
    }
}
