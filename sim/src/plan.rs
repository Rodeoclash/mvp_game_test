//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `has_zone: u8` (0 or 1), then with a zone
//! `anchor: 3 x f32` and `radius: f32`, then the frames.
//!
//! A frame is `forward: i8`, `strafe: i8`, `flags: u8` (bit 0 = jump),
//! `power: u8`, `yaw_delta: i16`, `pitch_delta: i16` in centidegrees. Positive yaw
//! turns left seen from above, positive pitch looks up. A power of 1 to 100 throws a
//! grenade at that percentage of the highest speed, along the view that the frame
//! leaves. At most one frame of a plan does that; the others have 0.
//!
//! There are two kinds of frames:
//!
//! - An instant frame neither walks nor jumps, but turns or throws. It takes no
//!   tick and turns as far as it likes. A tick begins with all the instant frames
//!   that come next. Those at the end of the plan belong to the first tick after the
//!   last timed frame, so there has to be one.
//! - Any other frame is timed: it takes one tick, and its turn is capped. A frame of
//!   zeros is one, and idle.
//!
//! In the air, everything that turns the player within a tick is shortened to the
//! cap of that tick when it is played. A plan cannot tell where that is, so it is
//! not refused for it.
//!
//! Timed frames missing up to the end of the slice mean "stand still". A zone, and a
//! throw if the config says so, reserve ticks at the end of the slice, which leaves
//! room for fewer timed frames.
//!
//! The state says how many ticks a player has banked by being idle in the slice
//! before, and that many timed frames of its plan, the first ones that are not idle,
//! are burst frames: they walk faster and may turn farther. So whether a plan is
//! valid depends on the state it is for.

use crate::config::Config;
use crate::error::SimError;
use crate::state::put_vector;

pub const HEADER_LEN: usize = 3;
pub const ZONE_LEN: usize = 16;
pub const FRAME_LEN: usize = 8;

const JUMP: u8 = 1;

const MOST_POWER: u8 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub forward: i8,
    pub strafe: i8,
    pub jump: bool,
    /// Percent of the highest speed at which it throws a grenade, or 0 for none.
    pub power: u8,
    pub yaw_delta: i16,
    pub pitch_delta: i16,
}

/// A frame that takes a tick, as it is played. The turn has already been made.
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

/// Takes what the next tick consists of off the front of `frames`: the instant
/// frames, then the timed one, or `None` if there is none left.
pub fn next_tick<'a>(frames: &mut &'a [Frame]) -> (&'a [Frame], Option<Frame>) {
    let count = frames.iter().take_while(|frame| !frame.is_timed()).count();
    let (instant, rest) = frames.split_at(count);
    let timed = rest.first().copied();
    *frames = rest.get(1..).unwrap_or_default();
    (instant, timed)
}

impl Frame {
    /// Whether nothing is asked for, neither walking nor jumping nor turning nor
    /// throwing.
    pub fn is_idle(&self) -> bool {
        *self == Frame::default()
    }

    /// Whether it takes a tick.
    pub fn is_timed(&self) -> bool {
        self.forward != 0 || self.strafe != 0 || self.jump || self.is_idle()
    }

    /// Whether this timed frame is a burst frame for a player with `banked` ticks
    /// left. If so, it takes one of them.
    pub fn spend(&self, banked: &mut u16) -> bool {
        let is_burst = *banked > 0 && !self.is_idle();
        *banked -= u16::from(is_burst);
        is_burst
    }

    fn decode(bytes: &[u8; FRAME_LEN]) -> Result<Frame, SimError> {
        let [forward, strafe, flags, power, yaw0, yaw1, pitch0, pitch1] = *bytes;
        let frame = Frame {
            forward: forward as i8,
            strafe: strafe as i8,
            jump: flags & JUMP != 0,
            power,
            yaw_delta: i16::from_le_bytes([yaw0, yaw1]),
            pitch_delta: i16::from_le_bytes([pitch0, pitch1]),
        };
        if !(-1..=1).contains(&frame.forward) || !(-1..=1).contains(&frame.strafe) {
            return Err(SimError::PlanBadMove);
        }
        if flags & !JUMP != 0 {
            return Err(SimError::PlanBadFlags);
        }
        if power > MOST_POWER {
            return Err(SimError::PlanBadThrow);
        }
        Ok(frame)
    }

    /// Checks its turn against `cap` centidegrees.
    fn check_turn(&self, cap: i64) -> Result<(), SimError> {
        let (yaw, pitch) = (i64::from(self.yaw_delta), i64::from(self.pitch_delta));
        // Saturates because the configured turn rate has no upper bound.
        if yaw * yaw + pitch * pitch > cap.saturating_mul(cap) {
            return Err(SimError::PlanTurnRate);
        }
        Ok(())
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
            let flags = if frame.jump { JUMP } else { 0 };
            bytes.extend([frame.forward as u8, frame.strafe as u8, flags, frame.power]);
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
        if count > config.most_frames() {
            return Err(SimError::PlanTooLong);
        }
        let frames = frames.as_chunks().0.iter();
        let frames = frames.map(Frame::decode).collect::<Result<_, _>>()?;
        let plan = Plan { zone, frames };

        let timed = plan.timed().count();
        let ends_instantly = plan.frames.last().is_some_and(|frame| !frame.is_timed());
        if timed + usize::from(ends_instantly) > usize::from(config.ticks_per_slice) {
            return Err(SimError::PlanTooLong);
        }
        let reserved = plan.reserved_ticks(config)?;
        if timed > usize::from(config.ticks_per_slice.saturating_sub(reserved)) {
            return Err(SimError::PlanOverBudget);
        }
        if plan.frames.iter().filter(|frame| frame.power > 0).count() > 1 {
            return Err(SimError::PlanBadThrow);
        }
        for frame in plan.timed() {
            frame.check_turn(config.next_turn_cap(banked))?;
            frame.spend(&mut banked);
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

    pub fn timed(&self) -> impl Iterator<Item = &Frame> {
        self.frames.iter().filter(|frame| frame.is_timed())
    }

    /// The ticks that a valid plan banks for the next slice.
    pub fn banks(&self, config: &Config) -> Result<u16, SimError> {
        let spent = self.timed().filter(|frame| !frame.is_idle()).count() as u16;
        let left = config
            .ticks_per_slice
            .saturating_sub(self.reserved_ticks(config)?);
        Ok(left - spent)
    }

    /// Checks the zone. Returns the ticks that it and the throw reserve.
    fn reserved_ticks(&self, config: &Config) -> Result<u16, SimError> {
        let zone = match self.zone {
            None => 0,
            Some(zone) if zone.anchor.iter().all(|value| value.is_finite()) => {
                config.zone_reserved_ticks(zone.radius)?
            }
            Some(_) => return Err(SimError::PlanBadZone),
        };
        let throw = if self.frames.iter().any(|frame| frame.power > 0) {
            config.grenade_reserved_ticks()
        } else {
            0
        };
        Ok(zone.saturating_add(throw))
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
        power: 0,
        yaw_delta: 0,
        pitch_delta: 0,
    };
    const WALK: Frame = Frame { forward: 1, ..IDLE };
    const JUMP: Frame = Frame { jump: true, ..IDLE };
    const LOOK: Frame = Frame {
        yaw_delta: -18000,
        pitch_delta: 9000,
        ..IDLE
    };
    const THROW: Frame = Frame { power: 50, ..IDLE };

    /// Walks and turns.
    fn curve(yaw_delta: i16, pitch_delta: i16) -> Frame {
        Frame {
            yaw_delta,
            pitch_delta,
            ..WALK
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
            power: 100,
            yaw_delta: 258,
            pitch_delta: -2,
        };
        let bytes = [1, 0, 0, 1, 0xff, 1, 100, 0x02, 0x01, 0xfe, 0xff];
        assert_eq!(plan(&[frame]), bytes);
        let zone = plan_with_zone(&[], [1.0, -2.0, 3.5], 0.75);
        let floats = [1f32, -2.0, 3.5, 0.75].map(f32::to_le_bytes);
        assert_eq!(zone, [&[0, 0, 1], floats.as_flattened()].concat());
    }

    #[test]
    fn frames_that_neither_walk_nor_jump_but_turn_or_throw_are_instant() {
        for frame in [LOOK, THROW, Frame { power: 1, ..LOOK }] {
            assert!(!frame.is_timed(), "{frame:?}");
        }
        for frame in [IDLE, WALK, JUMP, curve(5, 0), Frame { power: 1, ..WALK }] {
            assert!(frame.is_timed(), "{frame:?}");
        }
    }

    #[test]
    fn a_tick_begins_with_all_instant_frames_that_come_next() {
        let frames = [LOOK, THROW, WALK, WALK, IDLE, LOOK];
        let mut rest = &frames[..];
        let next = [(); 5].map(|()| next_tick(&mut rest));
        let expected = [
            (&[LOOK, THROW][..], Some(WALK)),
            (&[], Some(WALK)),
            (&[], Some(IDLE)),
            (&[LOOK], None),
            (&[], None),
        ];
        assert_eq!(next, expected);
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
                frames: vec![LOOK, WALK, THROW],
            },
            Plan::default(),
            Plan {
                zone: None,
                frames: vec![curve(258, -2)],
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
    fn zone_takes_its_reservation_from_the_timed_frames() {
        // The largest zone reserves 48 of 60 ticks, the middle one 24.
        for (radius, most) in [(0.5, 60), (2.25, 36), (4.0, 12)] {
            let with = |frames: &[Frame]| check(&plan_with_zone(frames, [0.0; 3], radius));
            assert_eq!(with(&vec![IDLE; most]), Ok(()));
            let error = if most == 60 {
                SimError::PlanTooLong
            } else {
                SimError::PlanOverBudget
            };
            assert_eq!(with(&vec![IDLE; most + 1]), Err(error));
            // Turns take nothing of it, also after the last tick that is left.
            let turning = [LOOK, WALK].repeat(most);
            assert_eq!(with(&turning), Ok(()));
            let ends = [&turning[..], &[LOOK]].concat();
            let expected = if most == 60 { Err(error) } else { Ok(()) };
            assert_eq!(with(&ends), expected);
        }
    }

    #[test]
    fn a_throw_reserves_its_share_on_top_of_the_zone() {
        let costly = Config::parse(&config_with("grenade_reserve_fraction", json!(0.6))).unwrap();
        let free = Config::parse(CONFIG).unwrap();
        for (config, zone, most) in [
            (&free, None, 60),
            (&free, Some(2.25), 36),
            // 36 ticks, and 24 for the zone.
            (&costly, None, 24),
            (&costly, Some(2.25), 0),
            (&costly, Some(4.0), 0),
        ] {
            let decode = |ticks: usize| {
                let frames = [&[THROW][..], &vec![IDLE; ticks]].concat();
                let zone = zone.map(|radius| Zone {
                    anchor: [0.0; 3],
                    radius,
                });
                Plan::decode(&Plan { zone, frames }.encode(), 0, config)
            };
            assert_eq!(decode(most).unwrap().banks(config), Ok(most as u16));
            assert!(decode(most + 1).is_err(), "{zone:?} {most}");
        }
    }

    #[test]
    fn a_plan_throws_at_most_once_and_with_at_most_full_power() {
        let with_power = |power| Frame { power, ..WALK };
        for power in [1, 100] {
            assert_eq!(check(&plan(&[with_power(power), IDLE])), Ok(()));
        }
        for frames in [&[with_power(101)][..], &[THROW, WALK, THROW]] {
            assert_eq!(check(&plan(frames)), Err(SimError::PlanBadThrow));
        }
    }

    #[test]
    fn plan_longer_than_a_slice_is_rejected() {
        let turning = [LOOK, WALK].repeat(60);
        assert_eq!(check(&plan(&turning)), Ok(()));
        // One more to look, throw and look back. No client needs more than that.
        let throwing = [&[THROW, LOOK][..], &turning].concat();
        assert_eq!(check(&plan(&throwing)), Ok(()));
        for frames in [
            vec![IDLE; 61],
            [&[IDLE; 60][..], &[LOOK]].concat(),
            [&[LOOK][..], &throwing].concat(),
            vec![LOOK; 123],
        ] {
            assert_eq!(check(&plan(&frames)), Err(SimError::PlanTooLong));
        }
        assert_eq!(check(&plan(&[LOOK; 122])), Ok(()));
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
        bytes[HEADER_LEN + 2] = 2;
        assert_eq!(check(&bytes), Err(SimError::PlanBadFlags));
    }

    #[test]
    fn turn_rate_caps_the_combined_view_delta_of_timed_frames() {
        assert_eq!(check(&plan(&[curve(-600, 0), curve(360, 480)])), Ok(()));
        for (yaw, pitch) in [(601, 0), (0, -601), (600, 1), (-32768, 0)] {
            assert_eq!(
                check(&plan(&[curve(yaw, pitch)])),
                Err(SimError::PlanTurnRate)
            );
            let jump = Frame {
                yaw_delta: yaw,
                pitch_delta: pitch,
                ..JUMP
            };
            assert_eq!(check(&plan(&[jump])), Err(SimError::PlanTurnRate));
            let standing = Frame {
                jump: false,
                ..jump
            };
            assert_eq!(check(&plan(&[standing])), Ok(()));
        }
    }

    #[test]
    fn banked_ticks_raise_the_turn_cap_of_the_first_busy_frames() {
        let fast = curve(720, 540);
        for (banked, frames, expected) in [
            (0, &[fast][..], Err(SimError::PlanTurnRate)),
            (1, &[fast], Ok(())),
            (1, &[curve(901, 0)], Err(SimError::PlanTurnRate)),
            // Idle and instant frames take none, whatever else a frame does takes one.
            (1, &[IDLE, LOOK, IDLE, THROW, fast], Ok(())),
            (1, &[fast, fast], Err(SimError::PlanTurnRate)),
            (2, &[fast, IDLE, LOOK, fast, curve(600, 0)], Ok(())),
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
    fn plans_bank_what_they_neither_reserve_nor_spend() {
        let config = Config::parse(CONFIG).unwrap();
        let zone = |radius| {
            Some(Zone {
                anchor: [0.0; 3],
                radius,
            })
        };
        for (zone, frames, expected) in [
            (None, vec![], 60),
            (None, vec![WALK; 60], 0),
            (None, vec![LOOK, IDLE, THROW, WALK, LOOK], 59),
            (zone(2.25), vec![WALK; 10], 26),
            (zone(4.0), vec![WALK; 12], 0),
        ] {
            let plan = Plan { zone, frames };
            assert_eq!(plan.banks(&config), Ok(expected), "{plan:?}");
        }
    }

    #[test]
    fn huge_turn_rate_allows_any_delta() {
        let config = Config::parse(&config_with("turn_rate_deg_per_s", json!(1e38))).unwrap();
        let plan = plan(&[curve(i16::MIN, i16::MIN)]);
        assert!(Plan::decode(&plan, 0, &config).is_ok());
    }

    #[test]
    fn first_failure_wins() {
        let bad_everything = Frame {
            forward: 2,
            power: 101,
            yaw_delta: i16::MAX,
            ..IDLE
        };
        assert_eq!(
            check(&plan(&[bad_everything; 123])),
            Err(SimError::PlanTooLong)
        );
        assert_eq!(check(&plan(&[bad_everything])), Err(SimError::PlanBadMove));
        let fast = curve(i16::MAX, 0);
        let with_zone =
            |count, radius| check(&plan_with_zone(&vec![fast; count], [0.0; 3], radius));
        assert_eq!(with_zone(61, 9.0), Err(SimError::PlanTooLong));
        assert_eq!(with_zone(13, 9.0), Err(SimError::PlanBadZone));
        assert_eq!(with_zone(13, 4.0), Err(SimError::PlanOverBudget));
        assert_eq!(with_zone(12, 4.0), Err(SimError::PlanTurnRate));
    }
}
