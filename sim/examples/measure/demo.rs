//! Recorded matches: the files that rooms write when a match ends.

use std::path::Path;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use fps_sim::bot::Style;
use fps_sim::state::{self, State};
use fps_sim::{Sim, abi};
use serde::{Deserialize, Serialize};

use super::{Constants, Who, name, style_named};
use crate::common::{self, Plan, Tick};

/// Files of version 1 have no `build` and no `state_version`.
const VERSION: u32 = 2;
/// The build of demos that no room has recorded.
const SELFPLAY: &str = "selfplay";
/// Somebody who sends this many empty plans in a row has gone, or does not play.
const AWAY_AFTER: usize = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Demo {
    pub version: u32,
    pub abi_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_version: Option<u16>,
    /// The git commit of the image that recorded it, or a word where there was none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// `<room uuid>-<match number>`, and the name of its file.
    pub id: String,
    /// ISO 8601 in UTC.
    pub ended_at: String,
    pub map: String,
    pub config: Constants,
    /// Decimal, because JSON numbers lose bits in JavaScript.
    pub seed: String,
    /// In the order of their slots, from 0 and without gaps.
    pub players: Vec<DemoPlayer>,
    pub slices: Vec<DemoSlice>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DemoPlayer {
    pub slot: usize,
    pub kind: Kind,
    /// Of a bot.
    pub style: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Human,
    Bot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DemoSlice {
    /// Each player's encoded plan, in hex.
    pub plans: Vec<String>,
    /// Of the state after it, as 16 lowercase hex digits.
    pub hash: String,
}

/// A slice of a demo as it is played again.
pub struct Replayed<'a> {
    pub before: &'a State,
    /// `before`, encoded.
    pub state: &'a [u8],
    /// The trace of the slice before, empty for the first.
    pub last_trace: &'a [u8],
    /// As they are recorded, by player.
    pub encoded: &'a [Vec<u8>],
    pub plans: &'a [Plan],
    pub ticks: &'a [Tick],
    /// Who is not there, by player.
    pub away: &'a [bool],
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let byte = |[high, low]: &[u8; 2]| Some((digit(*high)? << 4 | digit(*low)?) as u8);
    let bytes: Option<_> = pairs.iter().map(byte).collect();
    bytes.filter(|_| rest.is_empty())
}

pub fn recorded(plans: &[Vec<u8>], hash: u64) -> DemoSlice {
    DemoSlice {
        plans: plans.iter().map(|plan| to_hex(plan)).collect(),
        hash: format!("{hash:016x}"),
    }
}

/// The time now, to the second.
pub fn now() -> String {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let seconds = since.unwrap_or(Duration::ZERO).as_secs();
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let (mut day, mut year) = (seconds / 86400, 1970);
    while day >= 365 + u64::from(is_leap(year)) {
        day -= 365 + u64::from(is_leap(year));
        year += 1;
    }
    let february = 28 + u64::from(is_leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    let [hour, minute, second] = [seconds / 3600 % 24, seconds / 60 % 60, seconds % 60];
    let day = day + 1;
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

impl Demo {
    /// A demo of a match between bots, without its slices.
    pub fn of_bots(id: String, map: &str, config: &Constants, seed: u64, styles: &[Style]) -> Demo {
        let player = |(slot, style): (usize, &_)| DemoPlayer {
            slot,
            kind: Kind::Bot,
            style: Some(name(*style)),
        };
        Demo {
            version: VERSION,
            abi_version: abi::sim_abi_version(),
            state_version: Some(state::VERSION),
            build: Some(SELFPLAY.to_owned()),
            id,
            ended_at: now(),
            map: map.to_owned(),
            config: config.clone(),
            seed: seed.to_string(),
            players: styles.iter().enumerate().map(player).collect(),
            slices: Vec::new(),
        }
    }

    pub fn read(path: &Path) -> Result<Demo, String> {
        let json = fs::read(path).map_err(|error| error.to_string())?;
        let demo: Demo = serde_json::from_slice(&json).map_err(|error| error.to_string())?;
        if !(1..=VERSION).contains(&demo.version) {
            let version = demo.version;
            return Err(format!("version {version} instead of 1 to {VERSION}"));
        }
        Ok(demo)
    }

    /// The build that recorded it.
    pub fn build(&self) -> &str {
        self.build.as_deref().unwrap_or("unknown")
    }

    /// Why it cannot be played again here, with the versions that have changed since it was
    /// recorded, and where it can.
    pub fn left_out(&self, problem: &str) -> String {
        let mut text = problem.to_owned();
        let (abi, state) = (abi::sim_abi_version(), state::VERSION);
        if self.abi_version != abi {
            text += &format!("; recorded with ABI {}, this is {abi}", self.abi_version);
        }
        if let Some(then) = self.state_version.filter(|then| *then != state) {
            text += &format!("; recorded with state version {then}, this is {state}");
        }
        let build = self.build();
        let is_commit = build.len() == 40 && build.bytes().all(|byte| byte.is_ascii_hexdigit());
        text + &if is_commit {
            format!(
                "; recorded by build {build}: it replays with that commit checked out \
                 (`git checkout {build}`, then `just demostats ...`)"
            )
        } else if self.build.is_some() {
            format!("; recorded by build {build}, which names no commit to replay it with")
        } else {
            "; the build that recorded it is unknown".to_owned()
        }
    }

    /// Writes it to its file in `directory`.
    pub fn write(&self, directory: &Path) -> io::Result<()> {
        let path = directory.join(format!("{}.json", self.id));
        fs::write(path, serde_json::to_vec(self)?)
    }

    /// Who plays, by slot.
    pub fn seats(&self) -> Result<Vec<Who>, String> {
        let seat = |(slot, player): (usize, &DemoPlayer)| {
            if player.slot != slot {
                return Err(format!("slot {} instead of {slot}", player.slot));
            }
            match (player.kind, &player.style) {
                (Kind::Human, _) => Ok(Who::Person),
                (Kind::Bot, Some(style)) => style_named(style).map(Who::Bot),
                (Kind::Bot, None) => Err(format!("a bot without a style in slot {slot}")),
            }
        };
        self.players.iter().enumerate().map(seat).collect()
    }

    /// Plays the match again and shows each slice to `watch`. Ends with an error at
    /// the first whose hash is not the recorded one.
    pub fn replay(
        &self,
        sim: &Sim,
        seats: &[Who],
        mut watch: impl FnMut(Replayed),
    ) -> Result<(), String> {
        let seed = self.seed.parse().map_err(|_| "the seed is no number")?;
        let start = sim.initial_state(self.players.len() as u32, seed);
        let mut state = start.map_err(|error| format!("{error:?}"))?;
        let mut before = State::decode(&state).expect("made by the core");
        let away = self.away(seats);
        let mut last_trace = Vec::new();
        for (number, slice) in self.slices.iter().enumerate() {
            let failed = |problem: &str| format!("slice {number}: {problem}");
            let encoded: Option<Vec<Vec<u8>>> =
                slice.plans.iter().map(|plan| from_hex(plan)).collect();
            let encoded = encoded.ok_or_else(|| failed("a plan is not in hex"))?;
            if encoded.len() != seats.len() {
                return Err(failed("not one plan for each player"));
            }
            let resolved = sim
                .resolve(&state, &encoded.concat())
                .map_err(|error| failed(&format!("{error:?}")))?;
            if format!("{:016x}", resolved.hash) != slice.hash {
                return Err(failed("another hash than recorded"));
            }
            // The core has accepted them.
            let plans: Vec<Plan> = encoded
                .iter()
                .map(|plan| common::decode_plan(plan))
                .collect();
            watch(Replayed {
                before: &before,
                state: &state,
                last_trace: &last_trace,
                encoded: &encoded,
                plans: &plans,
                ticks: &common::decode_trace(&resolved.trace),
                away: &away[number],
            });
            (state, last_trace) = (resolved.state, resolved.trace);
            before = State::decode(&state).expect("made by the core");
        }
        Ok(())
    }

    /// By slice and slot, which people are away: rooms resolve an empty plan for
    /// whoever sends none.
    fn away(&self, seats: &[Who]) -> Vec<Vec<bool>> {
        let mut away = vec![vec![false; seats.len()]; self.slices.len()];
        let people = seats.iter().enumerate();
        for (slot, _) in people.filter(|(_, who)| **who == Who::Person) {
            let is_empty = |slice: &DemoSlice| {
                let plan = slice.plans.get(slot).and_then(|plan| from_hex(plan));
                plan.is_some_and(|plan| plan == common::idle().encode())
            };
            let mut start = 0;
            for run in self.slices.chunk_by(|a, b| is_empty(a) == is_empty(b)) {
                if run.len() >= AWAY_AFTER && is_empty(&run[0]) {
                    for away in &mut away[start..start + run.len()] {
                        away[slot] = true;
                    }
                }
                start += run.len();
            }
        }
        away
    }
}
