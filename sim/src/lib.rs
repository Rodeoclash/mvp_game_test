//! Deterministic simulation core, shared by the server and the browser as one
//! WASM module.

pub mod abi;
mod adaptive;
pub mod angle;
mod blocking;
pub mod bot;
mod cast;
mod combat;
pub mod config;
pub mod error;
#[cfg(test)]
mod fixtures;
mod grenade;
mod level;
pub mod map;
mod movement;
mod nav;
mod physics;
pub mod plan;
pub mod resolve;
pub mod rng;
pub mod state;
pub mod trace;
mod zone;

use crate::bot::Style;
use crate::config::Config;
pub use crate::error::SimError;
use crate::level::Level;
use crate::map::{Map, Spawn};
use crate::movement::Mover;
use crate::nav::Nav;
use crate::plan::Plan;
use crate::resolve::Ghost;
pub use crate::resolve::{Preview, Resolved};
use crate::rng::Rng;
use crate::state::{Player, State};

/// What a plan so far makes of a player's banked time. See [`Sim::burst`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Burst {
    /// Banked ticks that the plan has not spent.
    pub left: u32,
    /// Largest view delta of the plan's next frame if that walks or jumps, in
    /// centidegrees.
    pub turn_cap: u32,
    /// The same if it only turns: `u32::MAX`, for no cap, on the ground, and what a
    /// tick allows in the air.
    pub standing_turn_cap: u32,
    /// Ticks that the plan would bank for the next slice if nothing were added.
    pub banks: u32,
}

/// A bot's answer to a state. See [`Sim::bot_plan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotPlan {
    /// Encoded, and always valid for that state.
    pub plan: Vec<u8>,
    /// To be passed in with the next state.
    pub memory: Vec<u8>,
}

/// A match's constants and level, ready to simulate slices.
pub struct Sim {
    config: Config,
    spawns: Vec<Spawn>,
    level: Level,
    mover: Mover,
    nav: Nav,
}

impl Sim {
    pub fn new(config_json: &[u8], map_json: &[u8]) -> Result<Sim, SimError> {
        let config = Config::parse(config_json)?;
        let map = Map::parse(map_json, config.arena_scale)?;
        let level = Level::new(map.colliders()?);
        Ok(Sim {
            nav: Nav::new(&map, &level.bounds(), &config),
            level,
            mover: Mover::new(&config),
            spawns: map.spawns,
            config,
        })
    }

    /// Ticks in one slice, and so the most timed frames a plan can have.
    pub fn ticks_per_slice(&self) -> u32 {
        self.config.ticks_per_slice.into()
    }

    /// Largest view delta of a timed frame that is no burst frame, in centidegrees. See
    /// [`Sim::burst`] for the cap of a certain frame.
    pub fn turn_cap(&self) -> u32 {
        saturated(self.config.turn_cap)
    }

    /// What the encoded `plan` so far makes of the time that the player at index
    /// `player` has banked in `state`, and how far its next frame may turn.
    pub fn burst(&self, state: &[u8], player: u32, plan: &[u8]) -> Result<Burst, SimError> {
        let mut state = State::decode(state)?;
        let banked = state.player_mut(player)?.banked;
        let plan = Plan::decode(plan, banked, &self.config)?;
        let mut ghost = Ghost::new(self, &state.players, player as usize);
        ghost.play(&plan.frames, plan.timed().count());
        let left = ghost.player.banked;
        Ok(Burst {
            left: left.into(),
            turn_cap: saturated(self.config.next_turn_cap(left)),
            standing_turn_cap: if ghost.player.grounded {
                u32::MAX
            } else {
                self.turn_cap()
            },
            banks: plan.banks(&self.config)?.into(),
        })
    }

    /// Ticks that a zone of `radius` takes from the timed frames of its plan.
    pub fn zone_reserved_ticks(&self, radius: f32) -> Result<u32, SimError> {
        self.config.zone_reserved_ticks(radius).map(u32::from)
    }

    /// Ticks that a throw takes from the timed frames of its plan.
    pub fn grenade_reserved_ticks(&self) -> u32 {
        self.config.grenade_reserved_ticks().into()
    }

    /// Where the grenade that the encoded `plan` of the player at index `player`
    /// throws would be after each tick up to its blast, whether or not the player
    /// has one. The first position is one tick after it left the eye, the last is that
    /// of the blast. Empty if the plan has no throw.
    pub fn grenade_path(
        &self,
        state: &[u8],
        player: u32,
        plan: &[u8],
    ) -> Result<Vec<[f32; 3]>, SimError> {
        resolve::grenade_path(self, state, player, plan)
    }

    /// The encoded plan of a bot that plays the player at index `player` in this
    /// `style`. Always valid, and always the same for the same arguments. A dead
    /// player and one without living enemies get the empty plan.
    ///
    /// `memory` is what the bot's last plan came with, or empty for a bot that has
    /// played nothing yet. One that is damaged, or from another version, player or
    /// match size, counts as empty. Only [`Style::Adaptive`] remembers anything; the
    /// others ignore it and return an empty one.
    pub fn bot_plan(
        &self,
        state: &[u8],
        player: u32,
        style: Style,
        memory: &[u8],
    ) -> Result<BotPlan, SimError> {
        let mut state = State::decode(state)?;
        state.player_mut(player)?;
        let (plan, memory) = bot::plan(self, &state, player as usize, style, memory);
        Ok(BotPlan {
            plan: plan.encode(),
            memory,
        })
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
            grenades: Vec::new(),
        }
        .encode())
    }

    /// Checks an encoded plan of the player at index `player` for the slice that
    /// begins with `state`.
    pub fn validate_plan(&self, state: &[u8], player: u32, plan: &[u8]) -> Result<(), SimError> {
        let banked = State::decode(state)?.player_mut(player)?.banked;
        Plan::decode(plan, banked, &self.config).map(drop)
    }

    /// Plays one slice from an encoded `state`. `plans` holds every player's
    /// encoded plan back to back, in player order.
    pub fn resolve(&self, state: &[u8], plans: &[u8]) -> Result<Resolved, SimError> {
        resolve::resolve(self, state, plans)
    }

    /// Advances only the player at index `player` by exactly the frames in its
    /// encoded `plan`, without ending the slice. Previewing two plans in turn
    /// equals previewing their concatenation, if both name the same zone: a zone
    /// belongs to its plan and is not remembered in the state. In the air, that holds
    /// only if a turn that takes no tick is not cut off from the frame after it, as
    /// they share one cap. Each plan has to
    /// respect the budget by itself; the caller limits the total. The state that
    /// comes back holds what is left of the banked time. The others
    /// block the way from where they are in `state`. A throw is only checked; see
    /// [`Sim::grenade_path`].
    pub fn preview(&self, state: &[u8], player: u32, plan: &[u8]) -> Result<Preview, SimError> {
        resolve::preview(self, state, player, plan)
    }
}

/// Saturates at `i32::MAX`, far above any delta that a plan can encode.
fn saturated(turn_cap: i64) -> u32 {
    turn_cap.min(i32::MAX.into()) as u32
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
                banked: 0,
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
