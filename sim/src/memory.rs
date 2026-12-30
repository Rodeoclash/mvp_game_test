//! What a bot remembers from slice to slice. The caller keeps it, and never looks
//! inside.
//!
//! Little-endian: `u8 version`, `u8 player_count`, `u8 seat`, the index of the player
//! that it plays, `u32 slice_index` of the state it planned for, `frags: i32` that it
//! had, `u8 looks`, how many slices in a row it has had to look around, `u8
//! goal_age`, the slices since it picked its goal, `goal: 3 x f32`, the place that it
//! walks to with nobody to go for, `visited: u64`, a bit for each of the first 64 spawn
//! points that it has been to or given up on since it had been to all, then per player:
//!
//! - `pos: 3 x f32`, `yaw: i32`, `health: u32` as it last knew that player,
//! - `age: u8`, how many slices ago that was, or 255 if it does not know anything. The
//!   record of its own seat is about itself and always 0 slices old,
//! - `is_seen: u8`, 1 if the player was in view then, or 0 if only its trail told where
//!   it was. Then the yaw is the way that it went, and the health what it was before.
//!
//! Then comes what only an adaptive or a human bot remembers, see [`crate::adaptive`] and
//! [`crate::human`]. It is empty for the others. At the end is a `u64` checksum of everything before it. A
//! memory that is damaged or belongs to something else counts as empty.

use rapier3d::prelude::Vector;

use crate::map::Spawn;
use crate::rng::Rng;
use crate::state::{Player, State, put_vector, state_hash};
use crate::trail::Trail;
use crate::zone::facing;

const VERSION: u8 = 6;
const HEADER_LEN: usize = 33;
const SIGHTING_LEN: usize = 22;
const CHECKSUM_LEN: usize = 8;
const UNKNOWN: u8 = u8::MAX;

/// A bot that is this close to a place, in metres, has been there.
const REACHED: f32 = 3.0;
/// Nobody is where they were seen this many slices ago.
const FORGOTTEN_AFTER: u8 = 8;
/// Slices after which a bot that walks gives up on a goal.
const PATIENCE: u8 = 20;
/// Slices for which one that never walks watches the same way.
const WATCH_FOR: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    pos: [f32; 3],
    yaw: i32,
    health: u32,
    age: u8,
    is_seen: bool,
}

const NOTHING: Sighting = Sighting {
    pos: [0.0; 3],
    yaw: 0,
    health: 0,
    age: UNKNOWN,
    is_seen: false,
};

impl Sighting {
    fn of(player: &Player) -> Sighting {
        Sighting {
            pos: player.pos,
            yaw: player.yaw,
            health: player.health,
            age: 0,
            is_seen: true,
        }
    }

    /// What `trail` adds to it. Somebody it knows nothing else of has `full_health`.
    fn followed(&self, trail: &Trail, full_health: u32) -> Sighting {
        if trail.died {
            return NOTHING;
        }
        Sighting {
            pos: trail.end().into(),
            yaw: facing(trail.heading()).0,
            health: if self.age == UNKNOWN {
                full_health
            } else {
                self.health
            },
            age: 0,
            is_seen: false,
        }
    }

    fn was_in_view(&self) -> bool {
        self.is_seen && self.age == 0
    }

    /// The player as it was then, standing still.
    pub fn player(&self, frags: i32) -> Player {
        Player {
            yaw: self.yaw,
            health: self.health,
            frags,
            ..Player::standing_at(self.pos)
        }
    }

    fn decode(bytes: &[u8; SIGHTING_LEN]) -> Option<Sighting> {
        let (words, tail) = bytes.as_chunks::<4>();
        let sighting = Sighting {
            pos: [0, 1, 2].map(|axis| f32::from_le_bytes(words[axis])),
            yaw: i32::from_le_bytes(words[3]),
            health: u32::from_le_bytes(words[4]),
            age: tail[0],
            is_seen: tail[1] != 0,
        };
        let is_finite = sighting.pos.iter().all(|value| value.is_finite());
        is_finite.then_some(sighting)
    }
}

/// What a bot gets to know as a slice begins.
pub struct News<'a> {
    /// What is in its view.
    pub seen: &'a State,
    /// Where the others went in the slice before, if there was one. Whoever is not
    /// among them has stood still, or was killed where it stood.
    pub trails: Option<&'a [Trail]>,
    /// Whether it would see somebody who stands at a place, and whether it would if it
    /// turned there.
    pub is_in_view: &'a dyn Fn(Vector) -> bool,
    pub is_in_sight: &'a dyn Fn(Vector) -> bool,
    pub full_health: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub seat: usize,
    pub slice_index: u32,
    pub frags: i32,
    /// How many slices in a row it has had to look around, counting this one. Not 0
    /// if somebody it does not see has just hurt it, or got past it.
    pub looks: u8,
    goal_age: u8,
    /// Where it walks, or which way it watches, with nobody to go for.
    pub goal: [f32; 3],
    /// By spawn point.
    visited: u64,
    /// By player index.
    sightings: Vec<Sighting>,
}

impl Memory {
    /// Of a bot that has seen nothing before `seen`, which is what it sees now.
    pub fn new(seen: &State, seat: usize) -> Memory {
        let mut sightings = vec![NOTHING; seen.players.len()];
        sightings[seat] = Sighting::of(&seen.players[seat]);
        Memory {
            seat,
            slice_index: seen.slice_index,
            frags: seen.players[seat].frags,
            looks: 0,
            goal_age: u8::MAX,
            goal: [0.0; 3],
            visited: 0,
            sightings,
        }
    }

    /// Itself in the state that its last plan was for.
    pub fn own(&self) -> Player {
        self.sightings[self.seat].player(self.frags)
    }

    /// The player at `index`, if it was in view in that state.
    pub fn in_view(&self, index: usize) -> Option<Player> {
        let sighting = &self.sightings[index];
        sighting.was_in_view().then(|| sighting.player(0))
    }

    /// Where the player at `index` was last, as far as it knows, and how many slices ago.
    pub fn last_seen_at(&self, index: usize) -> Option<([f32; 3], u8)> {
        let (sighting, age) = self.sighting(index)?;
        Some((sighting.pos, age))
    }

    /// The player at `index` as it knew it last, and how many slices ago.
    pub fn sighting(&self, index: usize) -> Option<(Sighting, u8)> {
        let sighting = self.sightings[index];
        (sighting.age != UNKNOWN).then_some((sighting, sighting.age))
    }

    /// Whether it knows where the player at `index` is now or was a slice ago.
    pub fn is_fresh(&self, index: usize) -> bool {
        self.sightings[index].age <= 1
    }

    /// The enemy whose place it learned last, and the nearest to `pos` of several.
    pub fn last_seen(&self, pos: [f32; 3]) -> Option<(usize, Sighting)> {
        let away = |sighting: &Sighting| distance(sighting.pos, pos);
        let sightings = self.sightings.iter().copied().enumerate();
        sightings
            .filter(|(index, sighting)| *index != self.seat && sighting.age != UNKNOWN)
            .min_by(|(_, a), (_, b)| a.age.cmp(&b.age).then(away(a).total_cmp(&away(b))))
    }

    /// Takes in what the bot gets to know at the beginning of a slice. The same again
    /// changes nothing.
    pub fn update(&mut self, news: &News, spawns: &[Spawn], walks: bool) {
        let News { seen, trails, .. } = *news;
        let elapsed = seen.slice_index.wrapping_sub(self.slice_index);
        let elapsed = u8::try_from(elapsed).unwrap_or(u8::MAX);
        let own = seen.players[self.seat];
        let is_hurt = own.health < self.sightings[self.seat].health;
        let has_scored = own.frags > self.frags;
        let mut is_passed = false;
        let mut has_lead = false;
        for (index, (sighting, player)) in self.sightings.iter_mut().zip(&seen.players).enumerate()
        {
            if index == self.seat || player.is_alive() {
                *sighting = Sighting::of(player);
                has_lead |= index != self.seat;
                continue;
            }
            let mut all = trails.unwrap_or_default().iter();
            if let Some(trail) = all.find(|trail| trail.player == index) {
                *sighting = sighting.followed(trail, news.full_health);
                // Whoever is in sight from here may be the one who has hurt it.
                has_lead |= !trail.died && (news.is_in_sight)(trail.end());
                continue;
            }
            if sighting.age == UNKNOWN {
                continue;
            }
            let was_in_view = sighting.was_in_view();
            sighting.age = sighting.age.saturating_add(elapsed);
            let is_near = distance(sighting.pos, own.pos) < REACHED;
            // Without a trail it is still there, unless the bot looks at the place.
            let is_gone = if trails.is_some() {
                (news.is_in_view)(sighting.pos.into())
            } else {
                is_near
            };
            // Whoever it has just killed is somewhere else.
            let is_killed = was_in_view && has_scored;
            is_passed |= was_in_view && is_near && !is_killed;
            if is_gone || is_killed || sighting.age > FORGOTTEN_AFTER {
                *sighting = NOTHING;
            }
            has_lead |= sighting.is_seen && sighting.age <= 1;
        }
        if elapsed > 0 {
            self.looks = if (is_hurt || is_passed) && !has_lead {
                self.looks.saturating_add(1)
            } else {
                0
            };
            self.goal_age = self.goal_age.saturating_add(elapsed);
        }
        self.slice_index = seen.slice_index;
        self.frags = own.frags;

        let most = if walks { PATIENCE } else { WATCH_FOR };
        if self.goal_age >= most || distance(self.goal, own.pos) < REACHED {
            self.pick_goal(own.pos, spawns);
        }
    }

    /// Picks one of the spawn points, which are all over a map, but not where it is,
    /// nor one that it has been to before it has been to all of them.
    fn pick_goal(&mut self, own_pos: [f32; 3], spawns: &[Spawn]) {
        let is_far = |spawn: &Spawn| distance(spawn.pos, own_pos) >= REACHED;
        // Also the goal so far, whether it has got there or given up.
        for (index, spawn) in spawns.iter().enumerate().take(64) {
            self.visited |= u64::from(!is_far(spawn) || spawn.pos == self.goal) << index;
        }
        let left = |visited: u64| {
            let spawns = spawns.iter().enumerate();
            spawns.filter(move |(index, spawn)| {
                is_far(spawn) && (*index >= 64 || visited >> index & 1 == 0)
            })
        };
        if left(self.visited).next().is_none() {
            self.visited = 0;
        }
        let [a, b, c, d] = self.slice_index.to_le_bytes();
        let mut random = Rng(state_hash(&[a, b, c, d, self.seat as u8]));
        let count = left(self.visited).count();
        let pick = (random.unit() * count as f32) as usize;
        let goal = left(self.visited).nth(pick);
        self.goal = goal.map_or(own_pos, |(_, spawn)| spawn.pos);
        self.goal_age = 0;
    }

    /// With what else there is to remember at the end.
    pub fn encode(&self, more: &[u8]) -> Vec<u8> {
        let len = HEADER_LEN + SIGHTING_LEN * self.sightings.len() + more.len() + CHECKSUM_LEN;
        let mut bytes = Vec::with_capacity(len);
        bytes.extend([VERSION, self.sightings.len() as u8, self.seat as u8]);
        bytes.extend(self.slice_index.to_le_bytes());
        bytes.extend(self.frags.to_le_bytes());
        bytes.extend([self.looks, self.goal_age]);
        put_vector(&mut bytes, self.goal);
        bytes.extend(self.visited.to_le_bytes());
        for sighting in &self.sightings {
            put_vector(&mut bytes, sighting.pos);
            bytes.extend(sighting.yaw.to_le_bytes());
            bytes.extend(sighting.health.to_le_bytes());
            bytes.extend([sighting.age, sighting.is_seen.into()]);
        }
        bytes.extend(more);
        bytes.extend(state_hash(&bytes).to_le_bytes());
        bytes
    }

    /// The memory of the bot at `seat` among `player_count`, and what else it held.
    pub fn decode(bytes: &[u8], seat: usize, player_count: usize) -> Option<(Memory, &[u8])> {
        let (bytes, checksum) = bytes.split_last_chunk::<CHECKSUM_LEN>()?;
        if state_hash(bytes) != u64::from_le_bytes(*checksum) {
            return None;
        }
        let (header, bytes) = bytes.split_first_chunk::<HEADER_LEN>()?;
        let ([version, count, own, slice0, slice1, slice2, slice3], rest) =
            header.split_first_chunk()?;
        let (frags, rest) = rest.split_first_chunk()?;
        let ([looks, goal_age], rest) = rest.split_first_chunk()?;
        let (goal, visited) = rest.split_first_chunk::<12>()?;
        if *version != VERSION || usize::from(*count) != player_count || usize::from(*own) != seat {
            return None;
        }
        let (sightings, more) = bytes.split_at_checked(SIGHTING_LEN * player_count)?;
        let (goal, _) = goal.as_chunks::<4>();
        let goal = [0, 1, 2].map(|axis| f32::from_le_bytes(goal[axis]));
        let (sightings, _) = sightings.as_chunks();
        let memory = Memory {
            seat,
            slice_index: u32::from_le_bytes([*slice0, *slice1, *slice2, *slice3]),
            frags: i32::from_le_bytes(*frags),
            looks: *looks,
            goal_age: *goal_age,
            goal,
            visited: u64::from_le_bytes(visited.try_into().ok()?),
            sightings: sightings
                .iter()
                .map(Sighting::decode)
                .collect::<Option<_>>()?,
        };
        goal.iter()
            .all(|value| value.is_finite())
            .then_some((memory, more))
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    Vector::from(a).distance(b.into())
}
