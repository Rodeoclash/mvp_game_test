//! World state between slices.
//!
//! Little-endian: `u16 version`, `u8 player_count`, `u32 slice_index`, then per
//! player `pos: 3 x f32` (feet), `vel_y: f32`, `yaw: i32`, `pitch: i32`,
//! `grounded: u8`. Hosts store and return these bytes untouched.

use crate::angle::{PITCH_RANGE, YAW_RANGE};
use crate::error::SimError;

pub const VERSION: u16 = 1;
pub const HEADER_LEN: usize = 7;
pub const PLAYER_LEN: usize = 25;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub slice_index: u32,
    /// Between 1 and 255 players.
    pub players: Vec<Player>,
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
}

impl State {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN + PLAYER_LEN * self.players.len());
        bytes.extend(VERSION.to_le_bytes());
        bytes.push(self.players.len() as u8);
        bytes.extend(self.slice_index.to_le_bytes());
        for player in &self.players {
            for value in player.pos {
                bytes.extend(value.to_le_bytes());
            }
            bytes.extend(player.vel_y.to_le_bytes());
            bytes.extend(player.yaw.to_le_bytes());
            bytes.extend(player.pitch.to_le_bytes());
            bytes.push(u8::from(player.grounded));
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<State, SimError> {
        let (header, body) = bytes
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(SimError::BadState)?;
        let [v0, v1, player_count, s0, s1, s2, s3] = *header;
        let (players, rest) = body.as_chunks::<PLAYER_LEN>();
        if u16::from_le_bytes([v0, v1]) != VERSION
            || player_count == 0
            || players.len() != usize::from(player_count)
            || !rest.is_empty()
        {
            return Err(SimError::BadState);
        }
        Ok(State {
            slice_index: u32::from_le_bytes([s0, s1, s2, s3]),
            players: players
                .iter()
                .map(Player::decode)
                .collect::<Result<_, _>>()?,
        })
    }
}

impl Player {
    fn decode(bytes: &[u8; PLAYER_LEN]) -> Result<Player, SimError> {
        let (words, tail) = bytes.as_chunks::<4>();
        let float = |index: usize| f32::from_le_bytes(words[index]);
        let int = |index: usize| i32::from_le_bytes(words[index]);
        let player = Player {
            pos: [float(0), float(1), float(2)],
            vel_y: float(3),
            yaw: int(4),
            pitch: int(5),
            grounded: tail[0] == 1,
        };
        let valid = player.pos.iter().all(|value| value.is_finite())
            && player.vel_y.is_finite()
            && YAW_RANGE.contains(&player.yaw)
            && PITCH_RANGE.contains(&player.pitch)
            && tail[0] <= 1;
        if valid {
            Ok(player)
        } else {
            Err(SimError::BadState)
        }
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
            players: vec![
                Player {
                    pos: [1.5, -2.25, 1e-3],
                    vel_y: -9.5,
                    yaw: 35999,
                    pitch: -8900,
                    grounded: false,
                },
                Player {
                    pos: [-0.0, 3.0, 16.0],
                    vel_y: 0.0,
                    yaw: 0,
                    pitch: 8900,
                    grounded: true,
                },
            ],
        }
    }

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
        assert_eq!(bytes.len(), 7 + 25 * 2);
        assert_eq!(bytes[..7], [1, 0, 2, 4, 3, 2, 1]);
        assert_eq!(bytes[7..11], 1.5f32.to_le_bytes());
        assert_eq!(bytes[19..23], (-9.5f32).to_le_bytes());
        assert_eq!(bytes[23..27], 35999i32.to_le_bytes());
        assert_eq!(bytes[27..31], (-8900i32).to_le_bytes());
        assert_eq!(bytes[31], 0);
        assert_eq!(bytes[56], 1);
    }

    #[test]
    fn wrong_length_is_rejected() {
        let mut bytes = state().encode();
        assert_eq!(State::decode(&[]), Err(SimError::BadState));
        assert_eq!(
            State::decode(&bytes[..bytes.len() - 1]),
            Err(SimError::BadState)
        );
        assert_eq!(
            State::decode(&bytes[..HEADER_LEN + PLAYER_LEN]),
            Err(SimError::BadState)
        );
        bytes.push(0);
        assert_eq!(State::decode(&bytes), Err(SimError::BadState));
    }

    #[test]
    fn wrong_version_is_rejected() {
        assert_eq!(decode_with(0, &[2, 0]), Err(SimError::BadState));
    }

    #[test]
    fn zero_players_are_rejected() {
        assert_eq!(
            State::decode(&[1, 0, 0, 0, 0, 0, 0]),
            Err(SimError::BadState)
        );
    }

    #[test]
    fn non_finite_floats_are_rejected() {
        for offset in [7, 11, 15, 19] {
            for value in [f32::NAN, f32::INFINITY] {
                assert_eq!(
                    decode_with(offset, &value.to_le_bytes()),
                    Err(SimError::BadState)
                );
            }
        }
    }

    #[test]
    fn yaw_out_of_range_is_rejected() {
        for yaw in [-1i32, 36000] {
            assert_eq!(decode_with(23, &yaw.to_le_bytes()), Err(SimError::BadState));
        }
    }

    #[test]
    fn pitch_out_of_range_is_rejected() {
        for pitch in [-8901i32, 8901] {
            assert_eq!(
                decode_with(27, &pitch.to_le_bytes()),
                Err(SimError::BadState)
            );
        }
    }

    #[test]
    fn grounded_must_be_a_boolean() {
        assert_eq!(decode_with(31, &[2]), Err(SimError::BadState));
    }

    #[test]
    fn hash_matches_fnv1a_vectors() {
        assert_eq!(state_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(state_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(state_hash(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
