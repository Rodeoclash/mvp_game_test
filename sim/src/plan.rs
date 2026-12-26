//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `has_zone: u8` (0 or 1), if it is 1 the
//! zone as `anchor: 3 x f32` and `radius: f32`, then per frame `forward: i8`,
//! `strafe: i8`, `flags: u8` (bit 0 = jump), `yaw_delta: i16`,
//! `pitch_delta: i16` in centidegrees. Positive yaw turns left seen from above,
//! positive pitch looks up. Frames missing up to the end of the slice mean
//! "stand still". A zone reserves ticks at the end of the slice, which leaves
//! room for fewer frames.

use crate::config::Config;
use crate::error::SimError;

pub const HEADER_LEN: usize = 3;
pub const ZONE_LEN: usize = 16;
pub const FRAME_LEN: usize = 7;

const JUMP: u8 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub forward: i8,
    pub strafe: i8,
    pub jump: bool,
    pub yaw_delta: i16,
    pub pitch_delta: i16,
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

impl Zone {
    fn decode(bytes: &[u8; ZONE_LEN]) -> Zone {
        let (floats, _) = bytes.as_chunks::<4>();
        let float = |index: usize| f32::from_le_bytes(floats[index]);
        Zone {
            anchor: [float(0), float(1), float(2)],
            radius: float(3),
        }
    }
}

impl Frame {
    /// Decodes one frame, checking it against `turn_cap` centidegrees per tick.
    pub fn decode(bytes: &[u8; FRAME_LEN], turn_cap: i64) -> Result<Frame, SimError> {
        let [forward, strafe, flags, yaw0, yaw1, pitch0, pitch1] = *bytes;
        let frame = Frame {
            forward: forward as i8,
            strafe: strafe as i8,
            jump: flags & JUMP != 0,
            yaw_delta: i16::from_le_bytes([yaw0, yaw1]),
            pitch_delta: i16::from_le_bytes([pitch0, pitch1]),
        };
        if !(-1..=1).contains(&frame.forward) || !(-1..=1).contains(&frame.strafe) {
            return Err(SimError::PlanBadMove);
        }
        if flags & !JUMP != 0 {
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

/// A plan whose frames are not validated yet.
struct Encoded<'a> {
    zone: Option<Zone>,
    frames: &'a [[u8; FRAME_LEN]],
}

impl<'a> Encoded<'a> {
    /// Splits the plan at the start of `bytes` from the bytes after it.
    fn split_first(bytes: &'a [u8]) -> Result<(Encoded<'a>, &'a [u8]), SimError> {
        let (header, body) = bytes
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(SimError::BadPlanEncoding)?;
        let [count0, count1, has_zone] = *header;
        let (zone, body) = match has_zone {
            0 => (None, body),
            1 => {
                let (zone, body) = body
                    .split_first_chunk::<ZONE_LEN>()
                    .ok_or(SimError::BadPlanEncoding)?;
                (Some(Zone::decode(zone)), body)
            }
            _ => return Err(SimError::BadPlanEncoding),
        };
        let frames_len = FRAME_LEN * usize::from(u16::from_le_bytes([count0, count1]));
        let (frames, rest) = body
            .split_at_checked(frames_len)
            .ok_or(SimError::BadPlanEncoding)?;
        let frames = frames.as_chunks().0;
        Ok((Encoded { zone, frames }, rest))
    }

    /// Checks the zone and the budget. The frames are checked as they are read.
    fn frames(
        &self,
        config: &Config,
    ) -> Result<impl ExactSizeIterator<Item = Result<Frame, SimError>> + use<'a>, SimError> {
        let ticks = config.ticks_per_slice;
        if self.frames.len() > usize::from(ticks) {
            return Err(SimError::PlanTooLong);
        }
        if let Some(Zone { anchor, radius }) = self.zone {
            if !anchor.iter().all(|value| value.is_finite()) {
                return Err(SimError::PlanBadZone);
            }
            let reserved = config.zone_reserved_ticks(radius)?;
            if self.frames.len() > usize::from(ticks - reserved) {
                return Err(SimError::PlanOverBudget);
            }
        }
        let turn_cap = config.turn_cap;
        Ok(self
            .frames
            .iter()
            .map(move |frame| Frame::decode(frame, turn_cap)))
    }
}

/// Decodes and validates `bytes` as exactly one plan.
pub fn decode(
    bytes: &[u8],
    config: &Config,
) -> Result<
    (
        Option<Zone>,
        impl ExactSizeIterator<Item = Result<Frame, SimError>>,
    ),
    SimError,
> {
    let (plan, rest) = Encoded::split_first(bytes)?;
    if !rest.is_empty() {
        return Err(SimError::BadPlanEncoding);
    }
    Ok((plan.zone, plan.frames(config)?))
}

/// Decodes and validates exactly `count` plans stored back to back.
pub fn decode_all(mut bytes: &[u8], count: usize, config: &Config) -> Result<Vec<Plan>, SimError> {
    let mut plans = Vec::with_capacity(count);
    for _ in 0..count {
        let (plan, rest) = Encoded::split_first(bytes)?;
        plans.push(Plan {
            zone: plan.zone,
            frames: plan.frames(config)?.collect::<Result<_, _>>()?,
        });
        bytes = rest;
    }
    if bytes.is_empty() {
        Ok(plans)
    } else {
        Err(SimError::BadPlanEncoding)
    }
}

/// Checks that `bytes` is exactly one valid plan.
pub fn validate(bytes: &[u8], config: &Config) -> Result<(), SimError> {
    let (_zone, mut frames) = decode(bytes, config)?;
    frames.try_for_each(|frame| frame.map(drop))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::{CONFIG, config_with};

    const IDLE: [u8; FRAME_LEN] = [0; FRAME_LEN];

    fn plan(frames: &[[u8; FRAME_LEN]]) -> Vec<u8> {
        let mut bytes = (frames.len() as u16).to_le_bytes().to_vec();
        bytes.push(0);
        bytes.extend(frames.as_flattened());
        bytes
    }

    /// `count` idle frames and a zone.
    fn plan_with_zone(count: u16, anchor: [f32; 3], radius: f32) -> Vec<u8> {
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.push(1);
        for value in anchor.into_iter().chain([radius]) {
            bytes.extend(value.to_le_bytes());
        }
        bytes.resize(bytes.len() + FRAME_LEN * usize::from(count), 0);
        bytes
    }

    fn turn(yaw_delta: i16, pitch_delta: i16) -> [u8; FRAME_LEN] {
        let [yaw0, yaw1] = yaw_delta.to_le_bytes();
        let [pitch0, pitch1] = pitch_delta.to_le_bytes();
        [0, 0, 0, yaw0, yaw1, pitch0, pitch1]
    }

    fn check(bytes: &[u8]) -> Result<(), SimError> {
        validate(bytes, &Config::parse(CONFIG).unwrap())
    }

    #[test]
    fn valid_plans_are_accepted() {
        assert_eq!(check(&plan(&[])), Ok(()));
        assert_eq!(check(&plan(&[IDLE; 60])), Ok(()));
        assert_eq!(check(&plan(&[[1, 0xff, 1, 0, 0, 0, 0]])), Ok(()));
    }

    #[test]
    fn frame_fields_are_decoded_in_order() {
        // yaw 0x0102 = 258, pitch 0xfffe = -2.
        let bytes = [1, 0xff, 1, 0x02, 0x01, 0xfe, 0xff];
        assert_eq!(
            Frame::decode(&bytes, 600),
            Ok(Frame {
                forward: 1,
                strafe: -1,
                jump: true,
                yaw_delta: 258,
                pitch_delta: -2,
            })
        );
    }

    #[test]
    fn length_must_match_the_frame_count() {
        let whole = plan(&[IDLE, IDLE]);
        let mut trailing = whole.clone();
        trailing.push(0);
        let mut extra_frame = whole.clone();
        extra_frame.extend(IDLE);
        for bytes in [
            &[],
            &whole[..1],
            &whole[..whole.len() - 1],
            &whole[..HEADER_LEN + FRAME_LEN],
            &trailing,
            &extra_frame,
        ] {
            assert_eq!(check(bytes), Err(SimError::BadPlanEncoding));
        }
    }

    #[test]
    fn zone_flag_and_length_must_agree() {
        let with_zone = plan_with_zone(2, [1.0, 2.0, 3.0], 1.0);
        let mut unknown_flag = with_zone.clone();
        unknown_flag[2] = 2;
        let mut without_flag = with_zone.clone();
        without_flag[2] = 0;
        for bytes in [
            &with_zone[..HEADER_LEN + ZONE_LEN - 1],
            &with_zone[..with_zone.len() - 1],
            &unknown_flag,
            &without_flag,
        ] {
            assert_eq!(check(bytes), Err(SimError::BadPlanEncoding));
        }
    }

    #[test]
    fn plans_are_decoded_in_order() {
        let config = Config::parse(CONFIG).unwrap();
        let bytes = [
            plan_with_zone(1, [1.0, -2.0, 3.5], 0.75),
            plan(&[]),
            plan(&[[1, 0, 0, 0, 0, 0, 0]]),
        ]
        .concat();
        let zone = Zone {
            anchor: [1.0, -2.0, 3.5],
            radius: 0.75,
        };
        let forward = Frame {
            forward: 1,
            ..Frame::default()
        };
        let expected = [
            Plan {
                zone: Some(zone),
                frames: vec![Frame::default()],
            },
            Plan::default(),
            Plan {
                zone: None,
                frames: vec![forward],
            },
        ];
        assert_eq!(decode_all(&bytes, 3, &config).unwrap(), expected);
        for count in [2, 4] {
            assert_eq!(
                decode_all(&bytes, count, &config),
                Err(SimError::BadPlanEncoding)
            );
        }
    }

    #[test]
    fn zone_must_be_finite_and_within_the_radius_range() {
        for radius in [0.5, 4.0] {
            assert_eq!(check(&plan_with_zone(0, [1e30; 3], radius)), Ok(()));
        }
        for (anchor, radius) in [
            ([0.0, f32::NAN, 0.0], 1.0),
            ([0.0, 0.0, f32::INFINITY], 1.0),
            ([0.0; 3], 0.49),
            ([0.0; 3], 4.01),
            ([0.0; 3], f32::NAN),
        ] {
            assert_eq!(
                check(&plan_with_zone(0, anchor, radius)),
                Err(SimError::PlanBadZone)
            );
        }
    }

    #[test]
    fn zone_takes_its_reservation_from_the_frames() {
        // The largest zone reserves 48 of 60 ticks, the middle one 24.
        for (radius, most) in [(0.5, 60), (2.25, 36), (4.0, 12)] {
            assert_eq!(check(&plan_with_zone(most, [0.0; 3], radius)), Ok(()));
            let error = if most == 60 {
                SimError::PlanTooLong
            } else {
                SimError::PlanOverBudget
            };
            assert_eq!(
                check(&plan_with_zone(most + 1, [0.0; 3], radius)),
                Err(error)
            );
        }
    }

    #[test]
    fn plan_longer_than_a_slice_is_rejected() {
        assert_eq!(check(&plan(&[IDLE; 61])), Err(SimError::PlanTooLong));
    }

    #[test]
    fn move_outside_unit_range_is_rejected() {
        for value in [2i8, -2] {
            let value = value as u8;
            assert_eq!(
                check(&plan(&[IDLE, [value, 0, 0, 0, 0, 0, 0]])),
                Err(SimError::PlanBadMove)
            );
            assert_eq!(
                check(&plan(&[IDLE, [0, value, 0, 0, 0, 0, 0]])),
                Err(SimError::PlanBadMove)
            );
        }
    }

    #[test]
    fn unknown_flags_are_rejected() {
        assert_eq!(
            check(&plan(&[[0, 0, 2, 0, 0, 0, 0]])),
            Err(SimError::PlanBadFlags)
        );
    }

    #[test]
    fn turn_rate_caps_the_combined_view_delta() {
        assert_eq!(check(&plan(&[turn(-600, 0), turn(360, 480)])), Ok(()));
        for frame in [turn(601, 0), turn(0, -601), turn(600, 1), turn(-32768, 0)] {
            assert_eq!(check(&plan(&[frame])), Err(SimError::PlanTurnRate));
        }
    }

    #[test]
    fn huge_turn_rate_allows_any_delta() {
        let config = Config::parse(&config_with("turn_rate_deg_per_s", json!(1e38))).unwrap();
        assert_eq!(
            validate(&plan(&[turn(i16::MIN, i16::MIN)]), &config),
            Ok(())
        );
    }

    #[test]
    fn first_failure_wins() {
        let bad_everything = [2, 0, 2, 0xff, 0x7f, 0, 0];
        assert_eq!(
            check(&plan(&[bad_everything; 61])),
            Err(SimError::PlanTooLong)
        );
        assert_eq!(check(&plan(&[bad_everything])), Err(SimError::PlanBadMove));
        assert_eq!(
            check(&plan(&[[0, 0, 2, 0xff, 0x7f, 0, 0], bad_everything])),
            Err(SimError::PlanBadFlags)
        );
        assert_eq!(
            check(&plan_with_zone(61, [0.0; 3], 9.0)),
            Err(SimError::PlanTooLong)
        );
        let mut over_budget = plan_with_zone(13, [0.0; 3], 4.0);
        over_budget[HEADER_LEN + ZONE_LEN] = 2;
        assert_eq!(check(&over_budget), Err(SimError::PlanOverBudget));
    }
}
