//! Deterministic simulation core, shared by the server and the browser as one
//! WASM module.

pub mod abi;
mod adaptive;
pub mod angle;
mod belief;
mod blocking;
pub mod bot;
mod cast;
mod combat;
pub mod config;
pub mod error;
#[cfg(test)]
mod fixtures;
mod grenade;
mod human;
mod level;
pub mod map;
mod memory;
mod movement;
mod nav;
#[cfg(test)]
mod office02;
mod physics;
pub mod plan;
pub mod resolve;
pub mod rng;
pub mod skill;
mod spawning;
pub mod state;
pub mod trace;
mod trail;
mod zone;

use crate::bot::Style;
use crate::config::{Aiming, Config};
pub use crate::error::SimError;
use crate::level::Level;
use crate::map::{Map, Spawn};
use crate::movement::Mover;
use crate::nav::Nav;
use crate::plan::{Plan, Zone};
pub use crate::resolve::{Preview, Resolved};
use crate::rng::Rng;
use crate::skill::Skill;
use crate::state::State;
pub use crate::trail::Trail;

/// For how many ticks a zone has to be on the same target before it fires. See
/// [`Sim::aim_ticks`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AimTicks {
    /// For a zone that goes up now, a shooter who stands, and a target in the middle of
    /// the view.
    pub now: u32,
    /// The same for a shooter who walks, slowed by the zone.
    pub walking: u32,
    /// The same as `now` for a zone that the whole slice is given to.
    pub whole: u32,
    /// For the largest zone, far away and put up in the last tick, a shooter who walks, and
    /// a target at the edge of the view. Not less than `walking`.
    pub worst: u32,
    /// The ticks of the slice that are left to a zone that goes up now.
    pub dedicated: u32,
    /// From the eye to the anchor, in metres.
    pub distance: f32,
}

/// How far away the zone is that takes longest to aim, for a scale, in metres.
const WORST_DISTANCE: f32 = 50.0;

/// What a plan so far makes of a player's banked time. See [`Sim::burst`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst {
    /// Banked ticks that the plan has not spent.
    pub left: u32,
    /// Largest view delta of the plan's next frame, in centidegrees.
    pub turn_cap: u32,
    /// Ticks that the plan would bank for the next slice if nothing were added.
    pub banks: u32,
    /// How fast the plan's next frame walks, in metres per second.
    pub speed: f32,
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
    /// Where bots of each side go with nobody to go for, see [`spawning::patrol`].
    patrol: [Vec<[f32; 3]>; 2],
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
            patrol: [0, 1].map(|side| spawning::patrol(&map, side)),
            spawns: map.spawns,
            config,
        })
    }

    /// Ticks in one slice, and so the most frames a plan can have.
    pub fn ticks_per_slice(&self) -> u32 {
        self.config.ticks_per_slice.into()
    }

    /// Largest view delta of a frame that is no burst frame, in centidegrees. See
    /// [`Sim::burst`] for the cap of a certain frame.
    pub fn turn_cap(&self) -> u32 {
        saturated(self.config.turn_cap)
    }

    /// What the encoded `plan` so far makes of the time that the player at index
    /// `player` has banked in `state`, how far its next frame may turn, and how fast it
    /// walks.
    pub fn burst(&self, state: &[u8], player: u32, plan: &[u8]) -> Result<Burst, SimError> {
        let player = *State::decode(state)?.player_mut(player)?;
        let mut left = player.banked;
        let plan = Plan::decode(plan, left, &self.config)?;
        for frame in &plan.frames {
            frame.spend(&mut left);
        }
        let is_watching = match plan.event {
            Some(event) if usize::from(event.tick) <= plan.frames.len() => event.zone.is_some(),
            _ => player.watch.is_some(),
        };
        Ok(Burst {
            speed: self.config.speed(left > 0, is_watching),
            left: left.into(),
            turn_cap: saturated(self.config.next_turn_cap(left)),
            banks: plan.banks(player.watch.is_some(), &self.config).into(),
        })
    }

    /// How long `zone` takes to aim for the player at index `player` from where it is in
    /// `state`, if it goes up after so many `frames` of a plan, and how long at best and at
    /// worst. One that is carried over from the slice before is like one after no frames.
    pub fn aim_ticks(
        &self,
        state: &[u8],
        player: u32,
        frames: u32,
        zone: &Zone,
    ) -> Result<AimTicks, SimError> {
        let config = &self.config;
        let player = *State::decode(state)?.player_mut(player)?;
        if !zone.is_valid(config) {
            return Err(SimError::PlanBadZone);
        }
        let whole = config.ticks_per_slice;
        let dedicated = u32::from(whole)
            .checked_sub(frames)
            .filter(|dedicated| *dedicated > 0)
            .ok_or(SimError::PlanNoTimeForZone)?;
        let distance = zone::eye(&player, config).distance(zone.anchor.into());
        let speed = config.speed(false, true);
        let now = Aiming {
            radius: zone.radius,
            distance,
            dedicated: dedicated as u16,
            speed: 0.0,
            off_centre: 0.0,
        };
        let walking = config.aim_ticks(Aiming { speed, ..now });
        let worst = config.aim_ticks(Aiming {
            radius: config.zone_max_radius,
            distance: WORST_DISTANCE,
            dedicated: 1,
            speed,
            off_centre: config.half_fov(),
        });
        let whole = Aiming {
            dedicated: whole,
            ..now
        };
        Ok(AimTicks {
            now: config.aim_ticks(now).into(),
            walking: walking.into(),
            whole: config.aim_ticks(whole).into(),
            worst: worst.max(walking).into(),
            dedicated,
            distance,
        })
    }

    /// Where the others went in the slice of an encoded `trace`, as far as the player
    /// at index `player` is shown that.
    pub fn trails(&self, trace: &[u8], player: u32) -> Result<Vec<Trail>, SimError> {
        trail::trails(trace, player as usize, &self.config, &self.level)
    }

    /// Where the grenade that the encoded `plan` of the player at index `player`
    /// throws would be after each tick up to its blast, whether or not the player
    /// has one. The first position is one tick after it left the eye, the last is that
    /// of the blast. Empty if the plan has no throw, or the player is dead.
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
    /// player gets the empty plan.
    ///
    /// `trace` is that of the slice that ended with `state`, or empty in the first slice
    /// of a match. The bot acts on what is in its view in `state`, on its
    /// [`Sim::trails`], and on its memory, never on anything else that the state and the
    /// trace hold.
    ///
    /// `memory` is what the bot's last plan came with, or empty for a bot that has
    /// played nothing yet. One that is damaged, or from another version, player or
    /// match size, counts as empty. Bots of every style have one, never empty.
    pub fn bot_plan(
        &self,
        state: &[u8],
        trace: &[u8],
        player: u32,
        style: Style,
        memory: &[u8],
    ) -> Result<BotPlan, SimError> {
        self.bot_plan_with(state, trace, player, style, &Skill::AVERAGE, memory)
    }

    /// The same for a bot of a certain `skill`, which only the style `human` has. For
    /// the others it changes nothing.
    pub fn bot_plan_with(
        &self,
        state: &[u8],
        trace: &[u8],
        player: u32,
        style: Style,
        skill: &Skill,
        memory: &[u8],
    ) -> Result<BotPlan, SimError> {
        let mut state = State::decode(state)?;
        state.player_mut(player)?;
        let trails = if trace.is_empty() {
            Vec::new()
        } else if usize::from(trace[0]) == state.players.len() {
            self.trails(trace, player)?
        } else {
            return Err(SimError::BadTrace);
        };
        let index = player as usize;
        let (plan, memory) = bot::plan(self, &state, &trails, index, style, skill, memory);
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
    ) -> Result<[f32; 3], SimError> {
        let mut state = State::decode(state)?;
        let player = state.player_mut(player)?;
        player.turn(yaw_delta, pitch_delta);
        Ok(zone::aim(player, &self.config, &self.level).into())
    }

    /// Whether the map has a side for each player, that of the player at index `i` being
    /// `i % 2`.
    pub fn has_sides(&self) -> bool {
        spawning::has_sides(&self.spawns)
    }

    /// The encoded state at match start. Player `i` stands at spawn `i`, or on a map with
    /// sides at one of its side that `seed` picks. All randomness of the match follows
    /// from `seed`.
    pub fn initial_state(&self, player_count: u32, seed: u64) -> Result<Vec<u8>, SimError> {
        let count = u8::try_from(player_count)
            .ok()
            .filter(|count| *count > 0)
            .ok_or(SimError::BadPlayerCount)?;
        let mut rng = Rng(seed);
        let players = spawning::start(&self.spawns, count.into(), &mut rng, &self.config)
            .ok_or(SimError::BadPlayerCount)?;
        Ok(State {
            slice_index: 0,
            rng,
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
    /// equals previewing their concatenation, if the second has no event of its own: the
    /// zone that is up is in the state. Each plan has to respect the budget by itself; the
    /// caller limits the total. The state that
    /// comes back holds what is left of the banked time. The others block the way
    /// from where they are in `state`. A throw is only checked; see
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
    use crate::state::Player;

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
                focus: None,
                watch: None,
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
