//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `action: u8`, what the action adds, then
//! the frames. The actions are:
//!
//! - 0, none: adds nothing.
//! - 1, watch a zone: `anchor: 3 x f32`, `radius: f32`.
//! - 2, throw a grenade as the slice begins: `target: 3 x f32`.
//!
//! A frame is `forward: i8`, `strafe: i8`, `flags: u8` (bit 0 = jump),
//! `yaw_delta: i16`, `pitch_delta: i16` in centidegrees. Positive yaw turns left
//! seen from above, positive pitch looks up. Frames missing up to the end of the
//! slice mean "stand still". A zone and a throw reserve ticks at the end of the
//! slice, which leaves room for fewer frames.
//!
//! A frame of zeros is idle. The state says how many ticks a player has banked by
//! being idle in the slice before, and that many frames of its plan, the first ones
//! that are not idle, are burst frames: they walk faster and may turn farther. So
//! whether a plan is valid depends on the state it is for.

use crate::config::Config;
use crate::error::SimError;
use crate::state::put_vector;

pub const HEADER_LEN: usize = 3;
pub const ZONE_LEN: usize = 16;
pub const TARGET_LEN: usize = 12;
pub const FRAME_LEN: usize = 7;

const NO_ACTION: u8 = 0;
const WATCH: u8 = 1;
const THROW: u8 = 2;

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
    /// Whether nothing is asked for, neither walking nor jumping nor turning.
    pub fn is_idle(&self) -> bool {
        *self == Frame::default()
    }

    /// Whether this is a burst frame for a player with `banked` ticks left. If so,
    /// it takes one of them.
    pub fn spend(&self, banked: &mut u16) -> bool {
        let is_burst = *banked > 0 && !self.is_idle();
        *banked -= u16::from(is_burst);
        is_burst
    }
}

/// A frame as it is played.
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

/// What a player does with the slice besides moving.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Action {
    #[default]
    None,
    Watch(Zone),
    /// Throws a grenade towards this point.
    Throw([f32; 3]),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub action: Action,
    pub frames: Vec<Frame>,
}

impl Action {
    pub fn zone(&self) -> Option<Zone> {
        match self {
            Action::Watch(zone) => Some(*zone),
            Action::None | Action::Throw(_) => None,
        }
    }

    /// Splits the action called `kind` from the bytes after it.
    fn split_first(kind: u8, bytes: &[u8]) -> Option<(Action, &[u8])> {
        match kind {
            NO_ACTION => Some((Action::None, bytes)),
            WATCH => {
                let (zone, rest) = bytes.split_first_chunk::<ZONE_LEN>()?;
                let [x, y, z, radius] = floats(zone);
                let anchor = [x, y, z];
                Some((Action::Watch(Zone { anchor, radius }), rest))
            }
            THROW => {
                let (target, rest) = bytes.split_first_chunk::<TARGET_LEN>()?;
                Some((Action::Throw(floats(target)), rest))
            }
            _ => None,
        }
    }

    /// The ticks that a valid plan with this action banks for the next slice, if
    /// `spent` of its frames are not idle.
    pub fn banks(&self, spent: u16, config: &Config) -> Result<u16, SimError> {
        Ok(config.ticks_per_slice - self.reserved_ticks(config)? - spent)
    }

    /// Checks the action. Returns the ticks it reserves.
    fn reserved_ticks(&self, config: &Config) -> Result<u16, SimError> {
        let is_finite = |point: &[f32; 3]| point.iter().all(|value| value.is_finite());
        match self {
            Action::None => Ok(0),
            Action::Watch(zone) if is_finite(&zone.anchor) => {
                config.zone_reserved_ticks(zone.radius)
            }
            Action::Watch(_) => Err(SimError::PlanBadZone),
            Action::Throw(target) if is_finite(target) => Ok(config.grenade_reserved_ticks()),
            Action::Throw(_) => Err(SimError::PlanBadTarget),
        }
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
        match self.action {
            Action::None => bytes.push(NO_ACTION),
            Action::Watch(Zone { anchor, radius }) => {
                bytes.push(WATCH);
                put_vector(&mut bytes, anchor);
                bytes.extend(radius.to_le_bytes());
            }
            Action::Throw(target) => {
                bytes.push(THROW);
                put_vector(&mut bytes, target);
            }
        }
        for frame in &self.frames {
            let flags = if frame.jump { JUMP } else { 0 };
            bytes.extend([frame.forward as u8, frame.strafe as u8, flags]);
            bytes.extend(frame.yaw_delta.to_le_bytes());
            bytes.extend(frame.pitch_delta.to_le_bytes());
        }
        bytes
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
    action: Action,
    frames: &'a [[u8; FRAME_LEN]],
}

impl<'a> Encoded<'a> {
    /// Splits the plan at the start of `bytes` from the bytes after it.
    fn split_first(bytes: &'a [u8]) -> Result<(Encoded<'a>, &'a [u8]), SimError> {
        let (header, body) = bytes
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(SimError::BadPlanEncoding)?;
        let [count0, count1, kind] = *header;
        let (action, body) = Action::split_first(kind, body).ok_or(SimError::BadPlanEncoding)?;
        let frames_len = FRAME_LEN * usize::from(u16::from_le_bytes([count0, count1]));
        let (frames, rest) = body
            .split_at_checked(frames_len)
            .ok_or(SimError::BadPlanEncoding)?;
        let frames = frames.as_chunks().0;
        Ok((Encoded { action, frames }, rest))
    }

    /// Checks the action and the budget. The frames are checked as they are read.
    fn frames<'b>(
        &self,
        mut banked: u16,
        config: &'b Config,
    ) -> Result<impl ExactSizeIterator<Item = Result<Frame, SimError>> + use<'a, 'b>, SimError>
    {
        let ticks = config.ticks_per_slice;
        if self.frames.len() > usize::from(ticks) {
            return Err(SimError::PlanTooLong);
        }
        let reserved = self.action.reserved_ticks(config)?;
        if self.frames.len() > usize::from(ticks - reserved) {
            return Err(SimError::PlanOverBudget);
        }
        Ok(self.frames.iter().map(move |frame| {
            let frame = Frame::decode(frame, config.next_turn_cap(banked))?;
            frame.spend(&mut banked);
            Ok(frame)
        }))
    }
}

/// Decodes and validates `bytes` as exactly one plan of a player with `banked`
/// ticks.
pub fn decode(
    bytes: &[u8],
    banked: u16,
    config: &Config,
) -> Result<
    (
        Action,
        impl ExactSizeIterator<Item = Result<Frame, SimError>>,
    ),
    SimError,
> {
    let (plan, rest) = Encoded::split_first(bytes)?;
    if !rest.is_empty() {
        return Err(SimError::BadPlanEncoding);
    }
    Ok((plan.action, plan.frames(banked, config)?))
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
        let (plan, rest) = Encoded::split_first(bytes)?;
        plans.push(Plan {
            action: plan.action,
            frames: plan.frames(banked, config)?.collect::<Result<_, _>>()?,
        });
        bytes = rest;
    }
    if bytes.is_empty() {
        Ok(plans)
    } else {
        Err(SimError::BadPlanEncoding)
    }
}

/// Checks that `bytes` is exactly one valid plan of a player with `banked` ticks.
pub fn validate(bytes: &[u8], banked: u16, config: &Config) -> Result<(), SimError> {
    let (_action, mut frames) = decode(bytes, banked, config)?;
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

    /// `count` idle frames and a throw.
    fn plan_with_throw(count: u16, target: [f32; 3]) -> Vec<u8> {
        let mut bytes = count.to_le_bytes().to_vec();
        bytes.push(2);
        bytes.extend(target.map(f32::to_le_bytes).as_flattened());
        bytes.resize(bytes.len() + FRAME_LEN * usize::from(count), 0);
        bytes
    }

    fn turn(yaw_delta: i16, pitch_delta: i16) -> [u8; FRAME_LEN] {
        let [yaw0, yaw1] = yaw_delta.to_le_bytes();
        let [pitch0, pitch1] = pitch_delta.to_le_bytes();
        [0, 0, 0, yaw0, yaw1, pitch0, pitch1]
    }

    fn check(bytes: &[u8]) -> Result<(), SimError> {
        check_with(0, bytes)
    }

    fn check_with(banked: u16, bytes: &[u8]) -> Result<(), SimError> {
        validate(bytes, banked, &Config::parse(CONFIG).unwrap())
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
    fn action_and_length_must_agree() {
        let with_zone = plan_with_zone(2, [1.0, 2.0, 3.0], 1.0);
        let with_throw = plan_with_throw(2, [1.0, 2.0, 3.0]);
        let relabelled = |bytes: &[u8], action| {
            let mut bytes = bytes.to_vec();
            bytes[2] = action;
            bytes
        };
        for bytes in [
            &with_zone[..HEADER_LEN + ZONE_LEN - 1],
            &with_zone[..with_zone.len() - 1],
            &with_throw[..HEADER_LEN + TARGET_LEN - 1],
            &with_throw[..with_throw.len() - 1],
            &relabelled(&with_zone, 0),
            &relabelled(&with_zone, 2),
            &relabelled(&with_zone, 3),
            &relabelled(&with_throw, 0),
            &relabelled(&with_throw, 1),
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
            plan_with_throw(1, [4.0, 5.0, -6.5]),
            plan(&[[1, 0xff, 1, 0x02, 0x01, 0xfe, 0xff]]),
        ]
        .concat();
        let zone = Zone {
            anchor: [1.0, -2.0, 3.5],
            radius: 0.75,
        };
        let frame = Frame {
            forward: 1,
            strafe: -1,
            jump: true,
            yaw_delta: 258,
            pitch_delta: -2,
        };
        let expected = [
            Plan {
                action: Action::Watch(zone),
                frames: vec![Frame::default()],
            },
            Plan::default(),
            Plan {
                action: Action::Throw([4.0, 5.0, -6.5]),
                frames: vec![Frame::default()],
            },
            Plan {
                action: Action::None,
                frames: vec![frame],
            },
        ];
        assert_eq!(
            decode_all(&bytes, [0; 4].into_iter(), &config).unwrap(),
            expected
        );
        assert_eq!(expected.map(|plan| plan.encode()).concat(), bytes);
        for count in [3, 5] {
            assert_eq!(
                decode_all(&bytes, vec![0; count].into_iter(), &config),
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
    fn throw_needs_a_finite_target_and_reserves_its_share() {
        // 0.6 of 60 ticks are reserved.
        assert_eq!(check(&plan_with_throw(24, [f32::MAX; 3])), Ok(()));
        assert_eq!(
            check(&plan_with_throw(25, [0.0; 3])),
            Err(SimError::PlanOverBudget)
        );
        assert_eq!(
            check(&plan_with_throw(61, [0.0; 3])),
            Err(SimError::PlanTooLong)
        );
        for value in [f32::NAN, f32::INFINITY] {
            assert_eq!(
                check(&plan_with_throw(25, [0.0, value, 0.0])),
                Err(SimError::PlanBadTarget)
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
    fn banked_ticks_raise_the_turn_cap_of_the_first_busy_frames() {
        let fast = turn(720, 540);
        let walk = [1, 0, 0, 0, 0, 0, 0];
        for (banked, frames, expected) in [
            (0, &[fast][..], Err(SimError::PlanTurnRate)),
            (1, &[fast], Ok(())),
            (1, &[turn(901, 0)], Err(SimError::PlanTurnRate)),
            // Idle frames take none, whatever else a frame does takes one.
            (1, &[IDLE, IDLE, fast], Ok(())),
            (1, &[fast, fast], Err(SimError::PlanTurnRate)),
            (2, &[fast, IDLE, fast, turn(600, 0)], Ok(())),
            (1, &[walk, fast], Err(SimError::PlanTurnRate)),
            (
                1,
                &[[0, 0, 1, 0, 0, 0, 0], fast],
                Err(SimError::PlanTurnRate),
            ),
            (2, &[walk, fast], Ok(())),
        ] {
            assert_eq!(
                check_with(banked, &plan(frames)),
                expected,
                "{banked} {frames:?}"
            );
        }
    }

    #[test]
    fn plans_bank_what_they_neither_reserve_nor_spend() {
        let config = Config::parse(CONFIG).unwrap();
        let zone = |radius| {
            Action::Watch(Zone {
                anchor: [0.0; 3],
                radius,
            })
        };
        for (action, spent, expected) in [
            (Action::None, 0, 60),
            (Action::None, 60, 0),
            (zone(2.25), 10, 26),
            (zone(4.0), 12, 0),
            (Action::Throw([0.0; 3]), 4, 20),
        ] {
            assert_eq!(action.banks(spent, &config), Ok(expected), "{action:?}");
        }
    }

    #[test]
    fn huge_turn_rate_allows_any_delta() {
        let config = Config::parse(&config_with("turn_rate_deg_per_s", json!(1e38))).unwrap();
        assert_eq!(
            validate(&plan(&[turn(i16::MIN, i16::MIN)]), 0, &config),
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
