//! Recorded matches and the state hash after each slice. Every host of the
//! simulation replays the same file. `just sim-bless` rewrites it.

mod common;

use common::{Plan, encode_plans, scenarios, sim_on};
use serde::{Deserialize, Serialize};

const PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/priv/sim_fixtures/golden.json"
);

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Golden {
    scenarios: Vec<GoldenScenario>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GoldenScenario {
    name: String,
    /// The level's file name without its extension.
    map: String,
    player_count: usize,
    /// 16 lowercase hex digits, because JSON numbers lose bits in JavaScript.
    seed: String,
    slices: Vec<GoldenSlice>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GoldenSlice {
    /// Each player's encoded plan, in hex.
    plans: Vec<String>,
    /// 16 lowercase hex digits.
    hash: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn replay() -> Golden {
    let scenarios = scenarios()
        .into_iter()
        .map(|scenario| {
            let sim = sim_on(scenario.map);
            let player_count = scenario.slices[0].len();
            let mut state = sim
                .initial_state(player_count as u32, scenario.seed)
                .unwrap();
            let slices = scenario
                .slices
                .iter()
                .map(|plans| {
                    let resolved = sim.resolve(&state, &encode_plans(plans)).unwrap();
                    state = resolved.state;
                    GoldenSlice {
                        plans: plans
                            .iter()
                            .map(|plan: &Plan| hex(&plan.encode()))
                            .collect(),
                        hash: format!("{:016x}", resolved.hash),
                    }
                })
                .collect();
            GoldenScenario {
                name: scenario.name.to_owned(),
                map: scenario.map.to_owned(),
                player_count,
                seed: format!("{:016x}", scenario.seed),
                slices,
            }
        })
        .collect();
    Golden { scenarios }
}

#[test]
fn replaying_the_golden_scenarios_reproduces_every_hash() {
    let actual = replay();
    if std::env::var_os("BLESS").is_some_and(|value| value == "1") {
        let json = serde_json::to_string_pretty(&actual).unwrap() + "\n";
        std::fs::write(PATH, json).unwrap();
        return;
    }
    let json = std::fs::read(PATH)
        .unwrap_or_else(|error| panic!("{PATH}: {error}; run `just sim-bless` first"));
    let golden: Golden = serde_json::from_slice(&json).unwrap();
    assert_eq!(actual, golden);
}
