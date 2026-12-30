//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `has_zone: u8` (0 or 1), then with a zone
//! `anchor: 3 x f32` and `radius: f32`, then the frames.
//!
//! A frame is `forward: i8`, `strafe: i8`, `flags: u8` (bit 0 = jump, bit 1 = throw a
//! grenade), `yaw_delta: i16`, `pitch_delta: i16` in centidegrees. Positive yaw turns
//! left seen from above, positive pitch looks up. A grenade leaves along the view that
//! its frame turns to. At most one frame of a plan throws.
//!
//! Every frame takes one tick, and its turn is capped. Frames missing up to the end of
//! the slice mean "stand still".
//!
//! The zone ends the plan: it goes up in the tick after the last frame, which has to be
//! one of the slice, and stays up. It outlasts the slice, until a later plan has a frame
//! that is not idle, or a zone of its own. So a plan of nothing holds the zone that is up.
//!
//! A frame of zeros is idle. The state says how many ticks a player has banked by
//! being idle without a zone in the slice before, and that many frames of its plan, the
//! first ones that are not idle, are burst frames: they walk faster and may turn farther.
//! So whether a plan is valid depends on the state it is for.

use crate::config::Config;
use crate::error::SimError;
use crate::state::put_vector;

pub const HEADER_LEN: usize = 3;
pub const ZONE_LEN: usize = 16;
pub const FRAME_LEN: usize = 7;

const JUMP: u8 = 1;
const THROW: u8 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub forward: i8,
    pub strafe: i8,
    pub jump: bool,
    /// Whether it throws a grenade.
    pub throw: bool,
    pub yaw_delta: i16,
    pub pitch_delta: i16,
}

/// A frame as it is played. The turn has already been made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Input {
    pub frame: Frame,
    pub is_burst: bool,
}

/// A circle in the world to watch from wherever the player stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub anchor: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub zone: Option<Zone>,
    pub frames: Vec<Frame>,
}

impl Frame {
    /// Whether nothing is asked for, neither walking nor jumping nor turning nor
    /// throwing.
    pub fn is_idle(&self) -> bool {
        *self == Frame::default()
    }

    /// Whether this is a burst frame for a player with `banked` ticks left. If so, it
    /// takes one of them.
    pub fn spend(&self, banked: &mut u16) -> bool {
        let is_burst = *banked > 0 && !self.is_idle();
        *banked -= u16::from(is_burst);
        is_burst
    }

    /// Decodes a frame, checking its turn against `turn_cap` centidegrees.
    fn decode(bytes: &[u8; FRAME_LEN], turn_cap: i64) -> Result<Frame, SimError> {
        let [forward, strafe, flags, yaw0, yaw1, pitch0, pitch1] = *bytes;
        let frame = Frame {
            forward: forward as i8,
            strafe: strafe as i8,
            jump: flags & JUMP != 0,
            throw: flags & THROW != 0,
            yaw_delta: i16::from_le_bytes([yaw0, yaw1]),
            pitch_delta: i16::from_le_bytes([pitch0, pitch1]),
        };
        if !(-1..=1).contains(&frame.forward) || !(-1..=1).contains(&frame.strafe) {
            return Err(SimError::PlanBadMove);
        }
        if flags & !(JUMP | THROW) != 0 {
            return Err(SimError::PlanBadFlags);
        }
        let (yaw, pitch) = (i64::from(frame.yaw_delta), i64::from(frame.pitch_delta));
        // Saturates because the configured turn rate has no upper bound.
        if yaw * yaw + pitch * pitch > turn_cap.saturating_mul(turn_cap) {
            return Err(SimError::PlanTurnRate);
        }
        Ok(frame)
    }
}

/// Reads `N` floats from the start of `bytes`, which has to be long enough.
fn floats<const N: usize>(bytes: &[u8]) -> [f32; N] {
    let (words, _) = bytes.as_chunks::<4>();
    std::array::from_fn(|index| f32::from_le_bytes(words[index]))
}

impl Plan {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN + ZONE_LEN + FRAME_LEN * self.frames.len());
        bytes.extend((self.frames.len() as u16).to_le_bytes());
        bytes.push(self.zone.is_some().into());
        if let Some(Zone { anchor, radius }) = self.zone {
            put_vector(&mut bytes, anchor);
            bytes.extend(radius.to_le_bytes());
        }
        for frame in &self.frames {
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            let flags = flag(frame.jump, JUMP) | flag(frame.throw, THROW);
            bytes.extend([frame.forward as u8, frame.strafe as u8, flags]);
            bytes.extend(frame.yaw_delta.to_le_bytes());
            bytes.extend(frame.pitch_delta.to_le_bytes());
        }
        bytes
    }

    /// Splits the plan at the start of `bytes` from the bytes after it, and checks it
    /// for a player with `banked` ticks.
    fn split_first<'a>(
        bytes: &'a [u8],
        mut banked: u16,
        config: &Config,
    ) -> Result<(Plan, &'a [u8]), SimError> {
        let encoding = SimError::BadPlanEncoding;
        let (header, body) = bytes.split_first_chunk::<HEADER_LEN>().ok_or(encoding)?;
        let [count0, count1, has_zone] = *header;
        let (zone, body) = match has_zone {
            0 => (None, body),
            1 => {
                let (zone, rest) = body.split_first_chunk::<ZONE_LEN>().ok_or(encoding)?;
                let [x, y, z, radius] = floats(zone);
                let anchor = [x, y, z];
                (Some(Zone { anchor, radius }), rest)
            }
            _ => return Err(encoding),
        };
        let count = usize::from(u16::from_le_bytes([count0, count1]));
        let (frames, rest) = body.split_at_checked(FRAME_LEN * count).ok_or(encoding)?;
        let (frames, _) = frames.as_chunks();
        let ticks = usize::from(config.ticks_per_slice);
        if count > ticks {
            return Err(SimError::PlanTooLong);
        }
        if let Some(Zone { anchor, radius }) = zone {
            let is_finite = anchor.iter().all(|value| value.is_finite());
            if !is_finite || !config.is_zone_radius(radius) {
                return Err(SimError::PlanBadZone);
            }
            if count == ticks {
                return Err(SimError::PlanNoTimeForZone);
            }
        }
        let mut plan = Plan {
            zone,
            frames: Vec::with_capacity(count),
        };
        let mut throws = false;
        for bytes in frames {
            let frame = Frame::decode(bytes, config.next_turn_cap(banked))?;
            if frame.throw && throws {
                return Err(SimError::PlanBadThrow);
            }
            throws |= frame.throw;
            frame.spend(&mut banked);
            plan.frames.push(frame);
        }
        Ok((plan, rest))
    }

    /// Decodes and validates `bytes` as exactly one plan of a player with `banked`
    /// ticks.
    pub fn decode(bytes: &[u8], banked: u16, config: &Config) -> Result<Plan, SimError> {
        let (plan, rest) = Plan::split_first(bytes, banked, config)?;
        if rest.is_empty() {
            Ok(plan)
        } else {
            Err(SimError::BadPlanEncoding)
        }
    }

    /// The ticks that a valid plan banks for the next slice: those in which its player
    /// neither does anything nor has a zone up. `is_watching` says whether one is up as
    /// the slice begins.
    pub fn banks(&self, is_watching: bool, config: &Config) -> u16 {
        let is_busy = |frame: &Frame| !frame.is_idle();
        let begins = if is_watching {
            // It has that zone up until then.
            self.frames.iter().position(is_busy)
        } else {
            Some(0)
        };
        let Some(begins) = begins else {
            return 0;
        };
        let rest = &self.frames[begins..];
        let idle = rest.len() - rest.iter().filter(|frame| is_busy(frame)).count();
        let left = if self.zone.is_none() {
            usize::from(config.ticks_per_slice) - self.frames.len()
        } else {
            0
        };
        (idle + left) as u16
    }
}

/// Decodes and validates one plan for each player, stored back to back, given the
/// ticks that each has banked.
pub fn decode_all(
    mut bytes: &[u8],
    banked: impl ExactSizeIterator<Item = u16>,
    config: &Config,
) -> Result<Vec<Plan>, SimError> {
    let mut plans = Vec::with_capacity(banked.len());
    for banked in banked {
        let (plan, rest) = Plan::split_first(bytes, banked, config)?;
        plans.push(plan);
        bytes = rest;
    }
    if bytes.is_empty() {
        Ok(plans)
    } else {
        Err(SimError::BadPlanEncoding)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::{CONFIG, config_with};

    const IDLE: Frame = Frame {
        forward: 0,
        strafe: 0,
        jump: false,
        throw: false,
        yaw_delta: 0,
        pitch_delta: 0,
    };
    const WALK: Frame = Frame { forward: 1, ..IDLE };
    const JUMP: Frame = Frame { jump: true, ..IDLE };
    const THROW: Frame = Frame {
        throw: true,
        ..IDLE
    };

    /// Only turns.
    fn turn(yaw_delta: i16, pitch_delta: i16) -> Frame {
        Frame {
            yaw_delta,
            pitch_delta,
            ..IDLE
        }
    }

    fn plan(frames: &[Frame]) -> Vec<u8> {
        let frames = frames.to_vec();
        Plan { zone: None, frames }.encode()
    }

    fn plan_with_zone(frames: &[Frame], anchor: [f32; 3], radius: f32) -> Vec<u8> {
        let zone = Some(Zone { anchor, radius });
        let frames = frames.to_vec();
        Plan { zone, frames }.encode()
    }

    fn check(bytes: &[u8]) -> Result<(), SimError> {
        check_with(0, bytes)
    }

    fn check_with(banked: u16, bytes: &[u8]) -> Result<(), SimError> {
        Plan::decode(bytes, banked, &Config::parse(CONFIG).unwrap()).map(drop)
    }

    #[test]
    fn layout_is_fixed() {
        let frame = Frame {
            forward: 1,
            strafe: -1,
            jump: true,
            throw: false,
            yaw_delta: 258,
            pitch_delta: -2,
        };
        let bytes = [1, 0, 0, 1, 0xff, 1, 0x02, 0x01, 0xfe, 0xff];
        assert_eq!(plan(&[frame]), bytes);
        assert_eq!(plan(&[THROW]), [1, 0, 0, 0, 0, 2, 0, 0, 0, 0]);
        let zone = plan_with_zone(&[], [1.0, -2.0, 3.5], 0.75);
        let floats = [1f32, -2.0, 3.5, 0.75].map(f32::to_le_bytes);
        assert_eq!(zone, [&[0, 0, 1], floats.as_flattened()].concat());
    }

    #[test]
    fn length_must_match_the_frame_count() {
        let whole = plan(&[IDLE, IDLE]);
        let trailing = [&whole[..], &[0]].concat();
        let extra_frame = [&whole[..], &[0; FRAME_LEN]].concat();
        let with_zone = plan_with_zone(&[IDLE; 2], [1.0; 3], 1.0);
        let relabelled = |bytes: &[u8], has_zone| {
            let mut bytes = bytes.to_vec();
            bytes[2] = has_zone;
            bytes
        };
        for bytes in [
            &[],
            &whole[..1],
            &whole[..whole.len() - 1],
            &whole[..HEADER_LEN + FRAME_LEN],
            &trailing,
            &extra_frame,
            &with_zone[..HEADER_LEN + ZONE_LEN - 1],
            &with_zone[..with_zone.len() - 1],
            &relabelled(&with_zone, 2),
            &relabelled(&whole, 1),
        ] {
            assert_eq!(check(bytes), Err(SimError::BadPlanEncoding));
        }
        // Without its zone, those bytes are read as frames.
        assert!(check(&relabelled(&with_zone, 0)).is_err());
    }

    #[test]
    fn plans_are_decoded_in_order() {
        let config = Config::parse(CONFIG).unwrap();
        let zone = Zone {
            anchor: [1.0, -2.0, 3.5],
            radius: 0.75,
        };
        let plans = [
            Plan {
                zone: Some(zone),
                frames: vec![turn(-600, 0), WALK, THROW],
            },
            Plan::default(),
            Plan {
                zone: None,
                frames: vec![turn(258, -2)],
            },
        ];
        let bytes = plans.clone().map(|plan| plan.encode()).concat();
        let decode = |count| decode_all(&bytes, vec![0; count].into_iter(), &config);
        assert_eq!(decode(3).unwrap(), plans);
        for count in [2, 4] {
            assert_eq!(decode(count), Err(SimError::BadPlanEncoding));
        }
    }

    #[test]
    fn zone_must_be_finite_and_within_the_radius_range() {
        for radius in [0.5, 4.0] {
            assert_eq!(check(&plan_with_zone(&[], [1e30; 3], radius)), Ok(()));
        }
        for (anchor, radius) in [
            ([0.0, f32::NAN, 0.0], 1.0),
            ([0.0, 0.0, f32::INFINITY], 1.0),
            ([0.0; 3], 0.49),
            ([0.0; 3], 4.01),
            ([0.0; 3], f32::NAN),
        ] {
            assert_eq!(
                check(&plan_with_zone(&[], anchor, radius)),
                Err(SimError::PlanBadZone)
            );
        }
    }

    #[test]
    fn a_zone_needs_a_tick_after_the_frames_whatever_its_size() {
        for radius in [0.5, 4.0] {
            // It makes no difference what the frames do.
            for frame in [IDLE, WALK, turn(1, 0)] {
                let with = |count| check(&plan_with_zone(&vec![frame; count], [0.0; 3], radius));
                assert_eq!(with(59), Ok(()));
                assert_eq!(with(60), Err(SimError::PlanNoTimeForZone));
                assert_eq!(with(61), Err(SimError::PlanTooLong));
            }
        }
    }

    #[test]
    fn a_plan_throws_at_most_once() {
        let walking = Frame {
            throw: true,
            ..WALK
        };
        assert_eq!(check(&plan(&[walking, IDLE])), Ok(()));
        for frames in [[THROW, WALK, THROW], [IDLE, walking, walking]] {
            assert_eq!(check(&plan(&frames)), Err(SimError::PlanBadThrow));
        }
    }

    #[test]
    fn plan_longer_than_a_slice_is_rejected() {
        for frame in [IDLE, WALK, turn(1, 0)] {
            assert_eq!(check(&plan(&[frame; 60])), Ok(()));
            assert_eq!(check(&plan(&[frame; 61])), Err(SimError::PlanTooLong));
        }
    }

    #[test]
    fn move_outside_unit_range_is_rejected() {
        for value in [2, -2] {
            let forward = Frame {
                forward: value,
                ..IDLE
            };
            let strafe = Frame {
                strafe: value,
                ..IDLE
            };
            for frame in [forward, strafe] {
                assert_eq!(check(&plan(&[IDLE, frame])), Err(SimError::PlanBadMove));
            }
        }
    }

    #[test]
    fn unknown_flags_are_rejected() {
        let mut bytes = plan(&[IDLE]);
        for flags in [4, 0x80] {
            bytes[HEADER_LEN + 2] = flags;
            assert_eq!(check(&bytes), Err(SimError::PlanBadFlags));
        }
    }

    #[test]
    fn turn_rate_caps_the_combined_view_delta_whatever_else_a_frame_does() {
        for other in [IDLE, WALK, JUMP, THROW] {
            let with = |yaw_delta, pitch_delta| {
                let frame = Frame {
                    yaw_delta,
                    pitch_delta,
                    ..other
                };
                check(&plan(&[frame]))
            };
            for (yaw, pitch) in [(-600, 0), (360, 480)] {
                assert_eq!(with(yaw, pitch), Ok(()));
            }
            for (yaw, pitch) in [(601, 0), (0, -601), (600, 1), (-32768, 0)] {
                assert_eq!(with(yaw, pitch), Err(SimError::PlanTurnRate));
            }
        }
    }

    #[test]
    fn banked_ticks_raise_the_turn_cap_of_the_first_busy_frames() {
        let fast = turn(720, 540);
        for (banked, frames, expected) in [
            (0, &[fast][..], Err(SimError::PlanTurnRate)),
            (1, &[fast], Ok(())),
            (1, &[turn(901, 0)], Err(SimError::PlanTurnRate)),
            // Idle frames take none, whatever else a frame does takes one.
            (1, &[IDLE, IDLE, fast], Ok(())),
            (1, &[fast, fast], Err(SimError::PlanTurnRate)),
            (2, &[fast, IDLE, fast, turn(600, 0)], Ok(())),
            (1, &[turn(1, 0), fast], Err(SimError::PlanTurnRate)),
            (1, &[THROW, fast], Err(SimError::PlanTurnRate)),
            (1, &[WALK, fast], Err(SimError::PlanTurnRate)),
            (1, &[JUMP, fast], Err(SimError::PlanTurnRate)),
            (2, &[WALK, fast], Ok(())),
        ] {
            assert_eq!(
                check_with(banked, &plan(frames)),
                expected,
                "{banked} {frames:?}"
            );
        }
    }

    #[test]
    fn plans_bank_the_idle_ticks_without_a_zone() {
        let config = Config::parse(CONFIG).unwrap();
        let zone = Some(Zone {
            anchor: [0.0; 3],
            radius: 1.0,
        });
        let mixed = vec![IDLE, IDLE, turn(1, 0), IDLE, THROW, WALK, IDLE];
        // Without a zone at the start, and with one.
        for (zone, frames, expected) in [
            (None, vec![], [60, 0]),
            (None, vec![IDLE; 60], [60, 0]),
            (None, vec![WALK; 60], [0, 0]),
            (None, mixed.clone(), [57, 55]),
            (zone, mixed, [4, 2]),
            (zone, vec![], [0, 0]),
            (zone, vec![WALK; 10], [0, 0]),
            // It waits, and then watches.
            (zone, vec![IDLE; 20], [20, 0]),
        ] {
            let plan = Plan { zone, frames };
            let banks = [false, true].map(|is_watching| plan.banks(is_watching, &config));
            assert_eq!(banks, expected, "{plan:?}");
        }
    }

    #[test]
    fn huge_turn_rate_allows_any_delta() {
        let config = Config::parse(&config_with("turn_rate_deg_per_s", json!(1e38))).unwrap();
        let plan = plan(&[turn(i16::MIN, i16::MIN)]);
        assert!(Plan::decode(&plan, 0, &config).is_ok());
    }

    #[test]
    fn first_failure_wins() {
        let fast = turn(i16::MAX, 0);
        let bad_everything = Frame {
            forward: 2,
            throw: true,
            ..fast
        };
        assert_eq!(
            check(&plan(&[bad_everything; 61])),
            Err(SimError::PlanTooLong)
        );
        assert_eq!(check(&plan(&[bad_everything])), Err(SimError::PlanBadMove));
        // The first bad frame counts.
        assert_eq!(
            check(&plan(&[fast, bad_everything])),
            Err(SimError::PlanTurnRate)
        );
        let with_zone =
            |count, radius| check(&plan_with_zone(&vec![fast; count], [0.0; 3], radius));
        assert_eq!(with_zone(61, 9.0), Err(SimError::PlanTooLong));
        assert_eq!(with_zone(60, 9.0), Err(SimError::PlanBadZone));
        assert_eq!(with_zone(60, 4.0), Err(SimError::PlanNoTimeForZone));
        assert_eq!(with_zone(59, 4.0), Err(SimError::PlanTurnRate));
    }
}
