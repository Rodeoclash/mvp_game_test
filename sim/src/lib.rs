//! Deterministic simulation core, shared by the server and the browser as one
//! WASM module.

pub mod abi;
pub mod angle;
mod blocking;
mod cast;
mod combat;
pub mod config;
pub mod error;
#[cfg(test)]
mod fixtures;
mod level;
pub mod map;
mod movement;
pub mod plan;
pub mod resolve;
pub mod rng;
pub mod state;
pub mod trace;
mod zone;

use crate::config::Config;
pub use crate::error::SimError;
use crate::level::Level;
use crate::map::{Map, Spawn};
use crate::movement::Mover;
pub use crate::resolve::{Preview, Resolved};
use crate::rng::Rng;
use crate::state::{Player, State};

/// A match's constants and level, ready to simulate slices.
pub struct Sim {
    config: Config,
    spawns: Vec<Spawn>,
    level: Level,
    mover: Mover,
}

impl Sim {
    pub fn new(config_json: &[u8], map_json: &[u8]) -> Result<Sim, SimError> {
        let config = Config::parse(config_json)?;
        let map = Map::parse(map_json, config.arena_scale)?;
        Ok(Sim {
            level: Level::new(map.colliders()?),
            mover: Mover::new(&config),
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

    /// Ticks that a zone of `radius` takes from the frames of its plan.
    pub fn zone_reserved_ticks(&self, radius: f32) -> Result<u32, SimError> {
        self.config.zone_reserved_ticks(radius).map(u32::from)
    }

    /// The point of the level under the crosshair of the player at index
    /// `player`, after turning its view by centidegrees as a frame would, or
    /// `None` if nothing is there. Other players do not get in the way.
    pub fn aim(
        &self,
        state: &[u8],
        player: u32,
        yaw_delta: i32,
        pitch_delta: i32,
    ) -> Result<Option<[f32; 3]>, SimError> {
        let mut state = State::decode(state)?;
        let player = state.player_mut(player)?;
        player.turn(yaw_delta, pitch_delta);
        Ok(zone::aim(player, &self.config, &self.level).map(Into::into))
    }

    /// The encoded state at match start, with player `i` standing at spawn `i`.
    /// All randomness of the match follows from `seed`.
    pub fn initial_state(&self, player_count: u32, seed: u64) -> Result<Vec<u8>, SimError> {
        let count = u8::try_from(player_count).map_err(|_| SimError::BadPlayerCount)?;
        let spawns = self
            .spawns
            .get(..usize::from(count))
            .filter(|spawns| !spawns.is_empty())
            .ok_or(SimError::BadPlayerCount)?;
        let players = spawns
            .iter()
            .map(|spawn| Player::at_spawn(spawn, self.config.player_health))
            .collect();
        Ok(State {
            slice_index: 0,
            rng: Rng(seed),
            next_bullet_id: 0,
            players,
            bullets: Vec::new(),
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
    /// equals previewing their concatenation, if both name the same zone: a zone
    /// belongs to its plan and is not remembered in the state. Each plan has to
    /// respect the budget by itself; the caller limits the total. The others
    /// block the way from where they are in `state`.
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
        let state = State::decode(&sim.initial_state(5, 42).unwrap()).unwrap();
        assert_eq!(state.slice_index, 0);
        assert_eq!(state.rng, Rng(42));
        assert_eq!(state.bullets, []);
        assert_eq!(state.players.len(), 5);
        assert_eq!(
            state.players[4],
            Player {
                pos: [-8.0, 3.0, -16.0],
                vel_y: 0.0,
                yaw: 18000,
                pitch: 0,
                grounded: true,
                health: 100,
                frags: 0,
                cooldown: 0,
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
        let state = State::decode(&sim.initial_state(1, 0).unwrap()).unwrap();
        assert_eq!(state.players[0].pos, [-32.0, 0.0, 32.0]);
    }

    #[test]
    fn player_count_is_limited_by_spawns() {
        let sim = Sim::new(CONFIG, MAP).unwrap();
        assert!(sim.initial_state(8, 0).is_ok());
        for count in [0, 9, 256, u32::MAX] {
            assert_eq!(sim.initial_state(count, 0), Err(SimError::BadPlayerCount));
        }
    }

    #[test]
    fn player_count_is_limited_to_255() {
        let mut map: Value = serde_json::from_slice(MAP).unwrap();
        map["spawns"] = vec![map["spawns"][0].clone(); 300].into();
        let sim = Sim::new(CONFIG, map.to_string().as_bytes()).unwrap();
        assert!(sim.initial_state(255, 0).is_ok());
        assert_eq!(sim.initial_state(256, 0), Err(SimError::BadPlayerCount));
    }
}
