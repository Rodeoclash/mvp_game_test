//! Deterministic simulation core, shared by the server and the browser as one
//! WASM module.

pub mod abi;
pub mod angle;
mod cast;
pub mod config;
pub mod error;
#[cfg(test)]
mod fixtures;
pub mod map;
mod movement;
pub mod plan;
pub mod resolve;
pub mod state;

use crate::config::Config;
pub use crate::error::SimError;
use crate::map::{Map, Spawn};
use crate::movement::Mover;
pub use crate::resolve::{Preview, Resolved};
use crate::state::{Player, State};

/// A match's constants and level, ready to simulate slices.
pub struct Sim {
    config: Config,
    spawns: Vec<Spawn>,
    mover: Mover,
}

impl Sim {
    pub fn new(config_json: &[u8], map_json: &[u8]) -> Result<Sim, SimError> {
        let config = Config::parse(config_json)?;
        let map = Map::parse(map_json, config.arena_scale)?;
        Ok(Sim {
            mover: Mover::new(&config, map.colliders()?),
            spawns: map.spawns,
            config,
        })
    }

    /// Ticks in one slice, and so the most frames a plan can have.
    pub fn ticks_per_slice(&self) -> u32 {
        self.config.ticks_per_slice.into()
    }

    /// Largest view delta per tick, in centidegrees. Saturates at `i32::MAX`,
    /// far above any delta a plan can encode.
    pub fn turn_cap(&self) -> u32 {
        self.config.turn_cap.min(i32::MAX.into()) as u32
    }

    /// The encoded state at match start, with player `i` standing at spawn `i`.
    pub fn initial_state(&self, player_count: u32) -> Result<Vec<u8>, SimError> {
        let count = u8::try_from(player_count).map_err(|_| SimError::BadPlayerCount)?;
        let spawns = self
            .spawns
            .get(..usize::from(count))
            .filter(|spawns| !spawns.is_empty())
            .ok_or(SimError::BadPlayerCount)?;
        let players = spawns
            .iter()
            .map(|spawn| Player {
                pos: spawn.pos,
                vel_y: 0.0,
                yaw: spawn.yaw_cdeg,
                pitch: 0,
                grounded: true,
            })
            .collect();
        Ok(State {
            slice_index: 0,
            players,
        }
        .encode())
    }

    /// Checks one player's encoded plan.
    pub fn validate_plan(&self, plan: &[u8]) -> Result<(), SimError> {
        plan::validate(plan, &self.config)
    }

    /// Plays one slice from an encoded `state`. `plans` holds every player's
    /// encoded plan back to back, in player order.
    pub fn resolve(&self, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
        resolve::resolve(self, state, plans)
    }

    /// Advances only the player at index `player` by exactly the frames in its
    /// encoded `plan`, without ending the slice. Previewing two plans in turn
    /// equals previewing their concatenation; the caller limits the total.
    pub fn preview(&self, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
        resolve::preview(self, state, player, plan)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::fixtures::{CONFIG, MAP, config_with};

    #[test]
    fn initial_state_places_players_at_their_spawns() {
        let sim = Sim::new(CONFIG, MAP).unwrap();
        let state = State::decode(&sim.initial_state(5).unwrap()).unwrap();
        assert_eq!(state.slice_index, 0);
        assert_eq!(state.players.len(), 5);
        assert_eq!(
            state.players[4],
            Player {
                pos: [-8.0, 3.0, -16.0],
                vel_y: 0.0,
                yaw: 18000,
                pitch: 0,
                grounded: true,
            }
        );
    }

    #[test]
    fn derived_config_is_readable() {
        let sim = Sim::new(CONFIG, MAP).unwrap();
        assert_eq!(sim.ticks_per_slice(), 60);
        assert_eq!(sim.turn_cap(), 600);
        let unlimited = config_with("turn_rate_deg_per_s", json!(1e38));
        let sim = Sim::new(&unlimited, MAP).unwrap();
        assert_eq!(sim.turn_cap(), i32::MAX as u32);
    }

    #[test]
    fn arena_scale_moves_spawns() {
        let sim = Sim::new(&config_with("arena_scale", json!(2.0)), MAP).unwrap();
        let state = State::decode(&sim.initial_state(1).unwrap()).unwrap();
        assert_eq!(state.players[0].pos, [-32.0, 0.0, 32.0]);
    }

    #[test]
    fn player_count_is_limited_by_spawns() {
        let sim = Sim::new(CONFIG, MAP).unwrap();
        assert!(sim.initial_state(8).is_ok());
        for count in [0, 9, 256, u32::MAX] {
            assert_eq!(sim.initial_state(count), Err(SimError::BadPlayerCount));
        }
    }

    #[test]
    fn player_count_is_limited_to_255() {
        let mut map: Value = serde_json::from_slice(MAP).unwrap();
        map["spawns"] = vec![map["spawns"][0].clone(); 300].into();
        let sim = Sim::new(CONFIG, map.to_string().as_bytes()).unwrap();
        assert!(sim.initial_state(255).is_ok());
        assert_eq!(sim.initial_state(256), Err(SimError::BadPlayerCount));
    }
}
