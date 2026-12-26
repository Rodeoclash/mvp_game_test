//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, then per frame `forward: i8`,
//! `strafe: i8`, `flags: u8` (bit 0 = jump), `yaw_delta: i16`,
//! `pitch_delta: i16` in centidegrees. Positive yaw turns left seen from above,
//! positive pitch looks up. Frames missing up to the end of the slice mean
//! "stand still".

use crate::config::Config;
use crate::error::SimError;

pub const HEADER_LEN: usize = 2;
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

/// Splits the encoded frames of the plan at the start of `bytes` from the bytes
/// after it. The frames are not validated.
pub fn split_first(bytes: &[u8]) -> Result<(&[[u8; FRAME_LEN]], &[u8]), SimError> {
    let (header, body) = bytes
        .split_first_chunk::<HEADER_LEN>()
        .ok_or(SimError::BadPlanEncoding)?;
    let frames_len = FRAME_LEN * usize::from(u16::from_le_bytes(*header));
    let (frames, rest) = body
        .split_at_checked(frames_len)
        .ok_or(SimError::BadPlanEncoding)?;
    Ok((frames.as_chunks().0, rest))
}

/// Decodes and validates the frames of one plan.
pub fn decode_frames(
    frames: &[[u8; FRAME_LEN]],
    config: &Config,
) -> Result<impl ExactSizeIterator<Item = Result<Frame, SimError>>, SimError> {
    if frames.len() > usize::from(config.ticks_per_slice) {
        return Err(SimError::PlanTooLong);
    }
    let turn_cap = config.turn_cap;
    Ok(frames
        .iter()
        .map(move |frame| Frame::decode(frame, turn_cap)))
}

/// Decodes and validates `bytes` as exactly one plan.
pub fn decode(
    bytes: &[u8],
    config: &Config,
) -> Result<impl ExactSizeIterator<Item = Result<Frame, SimError>>, SimError> {
    let (frames, rest) = split_first(bytes)?;
    if !rest.is_empty() {
        return Err(SimError::BadPlanEncoding);
    }
    decode_frames(frames, config)
}

/// Checks that `bytes` is exactly one valid plan.
pub fn validate(bytes: &[u8], config: &Config) -> Result<(), SimError> {
    decode(bytes, config)?.try_for_each(|frame| frame.map(drop))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::{CONFIG, config_with};

    const IDLE: [u8; FRAME_LEN] = [0; FRAME_LEN];

    fn plan(frames: &[[u8; FRAME_LEN]]) -> Vec<u8> {
        let mut bytes = (frames.len() as u16).to_le_bytes().to_vec();
        bytes.extend(frames.as_flattened());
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
    }
}
