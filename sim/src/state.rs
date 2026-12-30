//! World state between slices.
//!
//! Little-endian: `u16 version`, `u8 player_count`, `u32 slice_index`,
//! `u64 rng`, `u32 next_bullet_id`, `u32 bullet_count`, `u8 grenade_count`,
//! then:
//!
//! - per player `pos: 3 x f32` (feet), `vel_y: f32`, `yaw: i32`, `pitch: i32`,
//!   `health: u32`, `frags: i32`, `cooldown: u16` in ticks, `banked: u16` in
//!   ticks, `focus_ticks: u16`, `focus_target: u8`, `flags: u8` (bit 0 =
//!   grounded, bit 1 = alive, which is set exactly when `health` is not 0, bit 2 =
//!   it has fired at its focus, bit 3 = it had a zone up in the last tick),
//!   `zone_anchor: 3 x f32`, `zone_radius: f32`, `zone_dedicated: u16` in ticks. The focus
//!   is the player that its zone was on in the last tick, or 255 for nobody, and for how
//!   many ticks in a row without a shot at it. The first shot stops the count and sets
//!   bit 2. With nobody, both are 0. The zone stays up until its player drops it or places
//!   another one. The ticks dedicated to it are those that were left of the slice when it
//!   went up, or the whole slice once it has been carried over. All that is 0 without a
//!   zone,
//! - per bullet in flight, oldest first, `id: u32`, `pos: 3 x f32`,
//!   `vel: 3 x f32`, `owner: u8`,
//! - per grenade, oldest first, `owner: u8`, `pos: 3 x f32`, `vel: 3 x f32`,
//!   `angvel: 3 x f32` in radians per second, `fuse: i32`, `at_rest: u8` (0 or
//!   1), `wait: u8`. The fuse is the ticks until it goes off. From then on it is 0
//!   or negative, and the grenade stays listed, where it went off, until its owner
//!   may throw again: once `wait` more slices have ended. So
//!   there is at most one per player, and a player without one can throw. A grenade
//!   at rest never moves again.
//!
//! Hosts store and return these bytes untouched.

use std::ops::RangeInclusive;

use crate::angle::{PITCH_RANGE, YAW_RANGE};
use crate::error::SimError;
use crate::map::Spawn;
use crate::plan::Zone;
use crate::rng::Rng;

pub const VERSION: u16 = 10;
pub const HEADER_LEN: usize = 24;
pub const PLAYER_LEN: usize = 58;
pub const BULLET_LEN: usize = 29;
pub const GRENADE_LEN: usize = 43;
/// Of one player in [`State::scores`].
pub const SCORE_LEN: usize = 9;

pub const GROUNDED: u8 = 1;
pub const ALIVE: u8 = 2;
const HAS_FIRED: u8 = 4;
const WATCHES: u8 = 8;

/// Where the index of a player is expected, as there are at most 255.
const NOBODY: u8 = u8::MAX;

/// The longest fuse that a config can hold. After the blast it stops counting at the
/// other end.
pub const FUSE_RANGE: RangeInclusive<i32> = -(u16::MAX as i32)..=u16::MAX as i32;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub slice_index: u32,
    pub rng: Rng,
    /// The next shot's id. Ids tell bullets apart from tick to tick.
    pub next_bullet_id: u32,
    /// Between 1 and 255 players.
    pub players: Vec<Player>,
    /// In flight, in the order they were fired.
    pub bullets: Vec<Bullet>,
    /// In the order they were thrown, those of one tick in player order. At most
    /// one per player.
    pub grenades: Vec<Grenade>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Player {
    /// Feet position.
    pub pos: [f32; 3],
    pub vel_y: f32,
    /// Centidegrees, 0..=35999.
    pub yaw: i32,
    /// Centidegrees, -8900..=8900.
    pub pitch: i32,
    pub grounded: bool,
    /// 0 means dead.
    pub health: u32,
    pub frags: i32,
    /// The player can fire once this many more ticks have begun.
    pub cooldown: u16,
    /// How many of its next frames that are not idle are burst frames.
    pub banked: u16,
    /// Whom its zone is on.
    pub focus: Option<Focus>,
    /// The zone that it has up.
    pub watch: Option<Watch>,
}

/// A zone that is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watch {
    pub zone: Zone,
    /// The ticks of a slice that its player gave to it.
    pub dedicated: u16,
}

/// The target of a zone from tick to tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    /// Index of a player.
    pub target: u8,
    /// For how many ticks in a row it has been the target, up to the first shot at it.
    /// That is how far the aim has got.
    pub ticks: u16,
    /// Whether it has been shot at since it became the target. Then there is nothing
    /// left to aim.
    pub has_fired: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bullet {
    pub id: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    /// Index of the player who fired it.
    pub owner: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grenade {
    /// Index of the player who threw it.
    pub owner: u8,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    /// Radians per second around each axis.
    pub angvel: [f32; 3],
    /// Ticks until it goes off. Not positive once it has.
    pub fuse: i32,
    /// Whether it has stopped for good.
    pub at_rest: bool,
    /// Slices to end before it is forgotten and its owner has the next one.
    pub wait: u8,
}

impl State {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            HEADER_LEN
                + PLAYER_LEN * self.players.len()
                + BULLET_LEN * self.bullets.len()
                + GRENADE_LEN * self.grenades.len(),
        );
        bytes.extend(VERSION.to_le_bytes());
        bytes.push(self.players.len() as u8);
        bytes.extend(self.slice_index.to_le_bytes());
        bytes.extend(self.rng.0.to_le_bytes());
        bytes.extend(self.next_bullet_id.to_le_bytes());
        bytes.extend((self.bullets.len() as u32).to_le_bytes());
        bytes.push(self.grenades.len() as u8);
        for player in &self.players {
            put_vector(&mut bytes, player.pos);
            bytes.extend(player.vel_y.to_le_bytes());
            bytes.extend(player.yaw.to_le_bytes());
            bytes.extend(player.pitch.to_le_bytes());
            bytes.extend(player.health.to_le_bytes());
            bytes.extend(player.frags.to_le_bytes());
            bytes.extend(player.cooldown.to_le_bytes());
            bytes.extend(player.banked.to_le_bytes());
            let (target, ticks, has_fired) = match player.focus {
                Some(Focus {
                    target,
                    ticks,
                    has_fired,
                }) => (target, ticks, has_fired),
                None => (NOBODY, 0, false),
            };
            bytes.extend(ticks.to_le_bytes());
            bytes.push(target);
            let grounded = if player.grounded { GROUNDED } else { 0 };
            let alive = if player.is_alive() { ALIVE } else { 0 };
            let has_fired = if has_fired { HAS_FIRED } else { 0 };
            let watches = if player.watch.is_some() { WATCHES } else { 0 };
            bytes.push(grounded | alive | has_fired | watches);
            let (anchor, radius, dedicated) = player.watch.map_or(([0.0; 3], 0.0, 0), |watch| {
                (watch.zone.anchor, watch.zone.radius, watch.dedicated)
            });
            put_vector(&mut bytes, anchor);
            bytes.extend(radius.to_le_bytes());
            bytes.extend(dedicated.to_le_bytes());
        }
        for bullet in &self.bullets {
            bytes.extend(bullet.id.to_le_bytes());
            put_vector(&mut bytes, bullet.pos);
            put_vector(&mut bytes, bullet.vel);
            bytes.push(bullet.owner);
        }
        for grenade in &self.grenades {
            bytes.push(grenade.owner);
            put_vector(&mut bytes, grenade.pos);
            put_vector(&mut bytes, grenade.vel);
            put_vector(&mut bytes, grenade.angvel);
            bytes.extend(grenade.fuse.to_le_bytes());
            bytes.extend([u8::from(grenade.at_rest), grenade.wait]);
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<State, SimError> {
        State::try_decode(bytes).ok_or(SimError::BadState)
    }

    fn try_decode(bytes: &[u8]) -> Option<State> {
        let (version, bytes) = bytes.split_first_chunk()?;
        let (&player_count, bytes) = bytes.split_first()?;
        let (slice_index, bytes) = bytes.split_first_chunk()?;
        let (rng, bytes) = bytes.split_first_chunk()?;
        let (next_bullet_id, bytes) = bytes.split_first_chunk()?;
        let (bullet_count, bytes) = bytes.split_first_chunk()?;
        let (&grenade_count, bytes) = bytes.split_first()?;
        if u16::from_le_bytes(*version) != VERSION || player_count == 0 {
            return None;
        }
        let (players, bytes) = bytes.split_at_checked(PLAYER_LEN * usize::from(player_count))?;
        let grenades_at = bytes
            .len()
            .checked_sub(GRENADE_LEN * usize::from(grenade_count))?;
        let (bullets, grenades) = bytes.split_at(grenades_at);
        let (bullets, rest) = bullets.as_chunks::<BULLET_LEN>();
        if u32::try_from(bullets.len()) != Ok(u32::from_le_bytes(*bullet_count)) || !rest.is_empty()
        {
            return None;
        }
        let grenades = grenades
            .as_chunks()
            .0
            .iter()
            .map(|grenade| Grenade::decode(grenade, player_count))
            .collect::<Option<Vec<_>>>()?;
        let is_second = |(index, grenade): (usize, &Grenade)| {
            grenades[..index]
                .iter()
                .any(|earlier| earlier.owner == grenade.owner)
        };
        if grenades.iter().enumerate().any(is_second) {
            return None;
        }
        Some(State {
            slice_index: u32::from_le_bytes(*slice_index),
            rng: Rng(u64::from_le_bytes(*rng)),
            next_bullet_id: u32::from_le_bytes(*next_bullet_id),
            players: players
                .as_chunks()
                .0
                .iter()
                .enumerate()
                .map(|(index, player)| Player::decode(player, index, player_count))
                .collect::<Option<_>>()?,
            bullets: bullets
                .iter()
                .map(|bullet| Bullet::decode(bullet, player_count))
                .collect::<Option<_>>()?,
            grenades,
        })
    }

    /// The scoreboard: per player `frags: i32`, `health: u32`, `alive: u8` (0 or
    /// 1), little-endian.
    pub fn scores(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(SCORE_LEN * self.players.len());
        for player in &self.players {
            bytes.extend(player.frags.to_le_bytes());
            bytes.extend(player.health.to_le_bytes());
            bytes.push(u8::from(player.is_alive()));
        }
        bytes
    }

    /// Whether the player at `index` has a grenade to throw.
    pub fn can_throw(&self, index: usize) -> bool {
        self.players[index].is_alive()
            && !self
                .grenades
                .iter()
                .any(|grenade| usize::from(grenade.owner) == index)
    }

    pub fn player_mut(&mut self, index: u32) -> Result<&mut Player, SimError> {
        self.players
            .get_mut(index as usize)
            .ok_or(SimError::BadPlayerIndex)
    }
}

impl Player {
    /// A player who just entered the match.
    pub fn at_spawn(spawn: &Spawn, health: u32) -> Player {
        Player {
            yaw: spawn.yaw_cdeg,
            health,
            ..Player::standing_at(spawn.pos)
        }
    }

    /// Somebody with the feet at `pos` of whom nothing else is known, not even whether
    /// it lives.
    pub fn standing_at(pos: [f32; 3]) -> Player {
        Player {
            pos,
            vel_y: 0.0,
            yaw: 0,
            pitch: 0,
            grounded: true,
            health: 0,
            frags: 0,
            cooldown: 0,
            banked: 0,
            focus: None,
            watch: None,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.health > 0
    }

    /// Turns the view by centidegrees. Yaw wraps, pitch stops at its limits.
    pub fn turn(&mut self, yaw_delta: i32, pitch_delta: i32) {
        let full_turn = YAW_RANGE.end() + 1;
        self.yaw = (self.yaw + yaw_delta % full_turn).rem_euclid(full_turn);
        self.pitch = self
            .pitch
            .saturating_add(pitch_delta)
            .clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    }

    fn decode(bytes: &[u8; PLAYER_LEN], index: usize, player_count: u8) -> Option<Player> {
        let (words, dedicated) = bytes.as_chunks::<4>();
        let float = |index: usize| f32::from_le_bytes(words[index]);
        let int = |index: usize| i32::from_le_bytes(words[index]);
        let [cooldown0, cooldown1, banked0, banked1] = words[8];
        let [ticks0, ticks1, target, flags] = words[9];
        let ticks = u16::from_le_bytes([ticks0, ticks1]);
        let has_fired = flags & HAS_FIRED != 0;
        let focus = match target {
            NOBODY if ticks == 0 && !has_fired => None,
            _ if target < player_count && usize::from(target) != index => Some(Focus {
                target,
                ticks,
                has_fired,
            }),
            _ => return None,
        };
        let watch = if flags & WATCHES != 0 {
            let zone = Zone {
                anchor: [float(10), float(11), float(12)],
                radius: float(13),
            };
            let is_finite = zone.anchor.iter().all(|value| value.is_finite());
            if !is_finite || !zone.radius.is_finite() {
                return None;
            }
            let dedicated = u16::from_le_bytes([dedicated[0], dedicated[1]]);
            Some(Watch { zone, dedicated })
        } else if bytes[40..].iter().all(|byte| *byte == 0) {
            None
        } else {
            return None;
        };
        let player = Player {
            pos: [float(0), float(1), float(2)],
            vel_y: float(3),
            yaw: int(4),
            pitch: int(5),
            health: u32::from_le_bytes(words[6]),
            frags: int(7),
            cooldown: u16::from_le_bytes([cooldown0, cooldown1]),
            banked: u16::from_le_bytes([banked0, banked1]),
            focus,
            watch,
            grounded: flags & GROUNDED != 0,
        };
        let valid = player.pos.iter().all(|value| value.is_finite())
            && player.vel_y.is_finite()
            && YAW_RANGE.contains(&player.yaw)
            && PITCH_RANGE.contains(&player.pitch)
            && flags & !(GROUNDED | ALIVE | HAS_FIRED | WATCHES) == 0
            && (flags & ALIVE != 0) == player.is_alive();
        valid.then_some(player)
    }
}

impl Bullet {
    fn decode(bytes: &[u8; BULLET_LEN], player_count: u8) -> Option<Bullet> {
        let (words, tail) = bytes.as_chunks::<4>();
        let float = |index: usize| f32::from_le_bytes(words[index]);
        let bullet = Bullet {
            id: u32::from_le_bytes(words[0]),
            pos: [float(1), float(2), float(3)],
            vel: [float(4), float(5), float(6)],
            owner: tail[0],
        };
        let finite = |vector: [f32; 3]| vector.iter().all(|value| value.is_finite());
        (finite(bullet.pos) && finite(bullet.vel) && bullet.owner < player_count).then_some(bullet)
    }
}

impl Grenade {
    /// Whether it is still to go off.
    pub fn is_live(&self) -> bool {
        self.fuse > 0
    }

    fn decode(bytes: &[u8; GRENADE_LEN], player_count: u8) -> Option<Grenade> {
        let [owner, words @ .., at_rest, wait] = bytes;
        let (words, _) = words.as_chunks::<4>();
        let float = |index: usize| f32::from_le_bytes(words[index]);
        let grenade = Grenade {
            owner: *owner,
            pos: [float(0), float(1), float(2)],
            vel: [float(3), float(4), float(5)],
            angvel: [float(6), float(7), float(8)],
            fuse: i32::from_le_bytes(words[9]),
            at_rest: *at_rest == 1,
            wait: *wait,
        };
        let finite = |vector: [f32; 3]| vector.iter().all(|value| value.is_finite());
        let valid = grenade.owner < player_count
            && finite(grenade.pos)
            && finite(grenade.vel)
            && finite(grenade.angvel)
            && FUSE_RANGE.contains(&grenade.fuse)
            && *at_rest <= 1;
        valid.then_some(grenade)
    }
}

/// Appends three little-endian floats.
pub fn put_vector(bytes: &mut Vec<u8>, vector: [f32; 3]) {
    for value in vector {
        bytes.extend(value.to_le_bytes());
    }
}

/// FNV-1a 64 over an encoded state.
pub fn state_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            slice_index: 0x0102_0304,
            rng: Rng(0x1112_1314_1516_1718),
            next_bullet_id: 0x2122_2324,
            players: vec![
                Player {
                    pos: [1.5, -2.25, 1e-3],
                    vel_y: -9.5,
                    yaw: 35999,
                    pitch: -8900,
                    grounded: false,
                    health: 75,
                    frags: -2,
                    cooldown: 0x0506,
                    banked: 0x0708,
                    focus: Some(Focus {
                        target: 1,
                        ticks: 0x090a,
                        has_fired: true,
                    }),
                    watch: Some(Watch {
                        zone: Zone {
                            anchor: [0.5, 1.5, 2.5],
                            radius: 3.5,
                        },
                        dedicated: 0x0b0c,
                    }),
                },
                Player {
                    pos: [-0.0, 3.0, 16.0],
                    vel_y: 0.0,
                    yaw: 0,
                    pitch: 8900,
                    grounded: true,
                    health: 0,
                    frags: 3,
                    cooldown: 0,
                    banked: 0,
                    focus: None,
                    watch: None,
                },
            ],
            bullets: vec![Bullet {
                id: 0x3132_3334,
                pos: [4.0, 5.0, 6.0],
                vel: [-60.0, 0.5, 0.25],
                owner: 1,
            }],
            grenades: vec![
                Grenade {
                    owner: 1,
                    pos: [7.0, 8.0, 9.0],
                    vel: [-1.0, -2.0, -3.0],
                    angvel: [10.0, 20.0, 30.0],
                    fuse: -239,
                    at_rest: false,
                    wait: 3,
                },
                Grenade {
                    owner: 0,
                    pos: [-7.0, 0.1, -9.0],
                    vel: [0.0; 3],
                    angvel: [0.0; 3],
                    fuse: 30,
                    at_rest: true,
                    wait: 1,
                },
            ],
        }
    }

    /// Where the parts of that state begin once it is encoded.
    const BULLETS: usize = 24 + 58 * 2;
    const GRENADES: usize = BULLETS + 29;

    /// The encoded state with `value` written over the bytes at `offset`.
    fn decode_with(offset: usize, value: &[u8]) -> Result<State, SimError> {
        let mut bytes = state().encode();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        State::decode(&bytes)
    }

    #[test]
    fn encoding_round_trips() {
        let bytes = state().encode();
        let decoded = State::decode(&bytes).unwrap();
        assert_eq!(decoded, state());
        assert_eq!(decoded.encode(), bytes);
    }

    #[test]
    fn layout_is_fixed() {
        let bytes = state().encode();
        assert_eq!(bytes.len(), GRENADES + 43 * 2);
        assert_eq!(bytes[..7], [10, 0, 2, 4, 3, 2, 1]);
        assert_eq!(bytes[7..15], 0x1112_1314_1516_1718u64.to_le_bytes());
        assert_eq!(bytes[15..19], 0x2122_2324u32.to_le_bytes());
        assert_eq!(bytes[19..23], 1u32.to_le_bytes());
        assert_eq!(bytes[23], 2);
        assert_eq!(bytes[24..28], 1.5f32.to_le_bytes());
        assert_eq!(bytes[36..40], (-9.5f32).to_le_bytes());
        assert_eq!(bytes[40..44], 35999i32.to_le_bytes());
        assert_eq!(bytes[44..48], (-8900i32).to_le_bytes());
        assert_eq!(bytes[48..52], 75u32.to_le_bytes());
        assert_eq!(bytes[52..56], (-2i32).to_le_bytes());
        // Cooldown, banked, the focus on player 1, then alive but not grounded, and it
        // has fired and watches. Then the zone. The other player has no focus and no zone,
        // and is dead.
        assert_eq!(bytes[56..64], [6, 5, 8, 7, 0x0a, 9, 1, 0b1110]);
        let zone = [0.5f32, 1.5, 2.5, 3.5].map(f32::to_le_bytes);
        assert_eq!(bytes[64..80], *zone.as_flattened());
        assert_eq!(bytes[80..82], [0x0c, 0x0b]);
        assert_eq!(bytes[118..122], [0, 0, 255, 0b01]);
        assert_eq!(bytes[122..140], [0; 18]);
        assert_eq!(bytes[BULLETS..BULLETS + 4], 0x3132_3334u32.to_le_bytes());
        assert_eq!(bytes[BULLETS + 4..BULLETS + 8], 4f32.to_le_bytes());
        assert_eq!(bytes[BULLETS + 16..BULLETS + 20], (-60f32).to_le_bytes());
        assert_eq!(bytes[BULLETS + 28], 1);
        assert_eq!(bytes[GRENADES], 1);
        assert_eq!(bytes[GRENADES + 1..GRENADES + 5], 7f32.to_le_bytes());
        assert_eq!(bytes[GRENADES + 9..GRENADES + 13], 9f32.to_le_bytes());
        assert_eq!(bytes[GRENADES + 13..GRENADES + 17], (-1f32).to_le_bytes());
        assert_eq!(bytes[GRENADES + 25..GRENADES + 29], 10f32.to_le_bytes());
        assert_eq!(bytes[GRENADES + 37..GRENADES + 41], (-239i32).to_le_bytes());
        // Still moving and 3 slices to wait, then the next one, of player 0.
        assert_eq!(bytes[GRENADES + 41..GRENADES + 44], [0, 3, 0]);
        assert_eq!(bytes[GRENADES + 84..], [1, 1]);
    }

    #[test]
    fn wrong_length_is_rejected() {
        let mut bytes = state().encode();
        let lengths = [0, 22, 23, 24, 24 + 58, BULLETS, GRENADES, GRENADES + 43];
        for len in lengths.into_iter().chain([bytes.len() - 1]) {
            assert_eq!(State::decode(&bytes[..len]), Err(SimError::BadState));
        }
        bytes.push(0);
        assert_eq!(State::decode(&bytes), Err(SimError::BadState));
        for count in [0u32, 2, u32::MAX] {
            assert_eq!(
                decode_with(19, &count.to_le_bytes()),
                Err(SimError::BadState)
            );
        }
        for count in [0, 1, 3, u8::MAX] {
            assert_eq!(decode_with(23, &[count]), Err(SimError::BadState));
        }
    }

    #[test]
    fn wrong_version_is_rejected() {
        assert_eq!(decode_with(0, &[9, 0]), Err(SimError::BadState));
    }

    #[test]
    fn zero_players_are_rejected() {
        let mut bytes = [0; HEADER_LEN];
        bytes[0] = 10;
        assert_eq!(State::decode(&bytes), Err(SimError::BadState));
    }

    #[test]
    fn non_finite_floats_are_rejected() {
        // Of a player and its zone, of the bullet, then of a grenade.
        let bullet = [4, 8, 12, 16, 20, 24].map(|offset| BULLETS + offset);
        let grenade = (0..9).map(|value| GRENADES + 1 + 4 * value);
        let player = [24, 28, 32, 36, 64, 68, 72, 76];
        for offset in player.into_iter().chain(bullet).chain(grenade) {
            for value in [f32::NAN, f32::INFINITY] {
                assert_eq!(
                    decode_with(offset, &value.to_le_bytes()),
                    Err(SimError::BadState)
                );
            }
        }
    }

    #[test]
    fn angles_out_of_range_are_rejected() {
        for (offset, angle) in [(40, -1i32), (40, 36000), (44, -8901), (44, 8901)] {
            assert_eq!(
                decode_with(offset, &angle.to_le_bytes()),
                Err(SimError::BadState)
            );
        }
    }

    #[test]
    fn flags_must_be_known_and_agree_with_the_health() {
        assert!(decode_with(63, &[0b1011]).is_ok());
        for flags in [0b1000, 0b1001, 0b11010] {
            assert_eq!(decode_with(63, &[flags]), Err(SimError::BadState));
        }
        assert_eq!(decode_with(48, &[0; 4]), Err(SimError::BadState));
        assert_eq!(decode_with(121, &[0b11]), Err(SimError::BadState));
    }

    #[test]
    fn without_a_zone_there_is_nothing_in_its_place() {
        assert_eq!(decode_with(63, &[0b110]), Err(SimError::BadState));
        assert!(decode_with(121, &[0b1001]).is_ok());
        for offset in [122, 134, 138] {
            assert_eq!(decode_with(offset, &[1]), Err(SimError::BadState));
        }
    }

    #[test]
    fn focus_must_be_on_another_player_or_on_nobody_for_no_ticks() {
        assert!(decode_with(60, &[0, 0, 1]).is_ok());
        assert!(decode_with(60, &[0, 0, 255, 0b1010]).is_ok());
        for focus in [[1, 0, 255], [0, 1, 255], [1, 0, 0], [1, 0, 2]] {
            assert_eq!(decode_with(60, &focus), Err(SimError::BadState));
        }
        // Nor can it have fired at nobody.
        assert_eq!(
            decode_with(60, &[0, 0, 255, 0b1110]),
            Err(SimError::BadState)
        );
    }

    #[test]
    fn bullet_owner_must_be_a_player() {
        assert!(decode_with(BULLETS + 28, &[0]).is_ok());
        assert_eq!(decode_with(BULLETS + 28, &[2]), Err(SimError::BadState));
    }

    #[test]
    fn a_player_owns_at_most_one_grenade() {
        for owner in [0, 2] {
            assert_eq!(decode_with(GRENADES, &[owner]), Err(SimError::BadState));
        }
    }

    #[test]
    fn grenade_values_out_of_range_are_rejected() {
        assert_eq!(decode_with(GRENADES + 41, &[2]), Err(SimError::BadState));
        let with_fuse = |fuse: i32| decode_with(GRENADES + 37, &fuse.to_le_bytes());
        for fuse in [-65535, 65535] {
            assert!(with_fuse(fuse).is_ok());
        }
        for fuse in [i32::MIN, -65536, 65536] {
            assert_eq!(with_fuse(fuse), Err(SimError::BadState));
        }
    }

    #[test]
    fn turning_wraps_yaw_and_clamps_pitch() {
        let mut player = state().players[0];
        player.turn(2, -1);
        assert_eq!((player.yaw, player.pitch), (1, -8900));
        player.turn(i32::MIN, i32::MAX);
        // 1 - 2147483648 = -59653 * 36000 + 24353
        assert_eq!((player.yaw, player.pitch), (24353, 8900));
    }

    #[test]
    fn scores_list_frags_health_and_life() {
        let expected = [
            [0xfe, 0xff, 0xff, 0xff, 75, 0, 0, 0, 1],
            [3, 0, 0, 0, 0, 0, 0, 0, 0],
        ];
        assert_eq!(state().scores(), expected.concat());
    }

    #[test]
    fn hash_matches_fnv1a_vectors() {
        assert_eq!(state_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(state_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(state_hash(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
