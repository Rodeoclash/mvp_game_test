//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `event: u8`, then what belongs to the event, then the
//! frames. The event is what the plan does with the player's zone, at most one thing:
//!
//! - 0: nothing.
//! - 1: it places one, `tick: u16`, `anchor: 3 x f32`, `radius: f32`.
//! - 2: it drops the one that is up, `tick: u16`.
//!
//! A frame is `forward: i8`, `strafe: i8`, `flags: u8` (bit 0 = jump, bit 1 = throw a
//! grenade), `yaw_delta: i16`, `pitch_delta: i16` in centidegrees. Positive yaw turns
//! left seen from above, positive pitch looks up. A grenade leaves along the view that
//! its frame turns to. At most one frame of a plan throws.
//!
//! Every frame takes one tick, and its turn is capped. Frames missing up to the end of
//! the slice mean "stand still".
//!
//! The event happens as its tick begins, counted from 0, before the frame of that tick is
//! played. It has to be a tick of the slice, and may come after the last frame. Whoever
//! places a zone does nothing else from then on: only idle frames may follow. The zone
//! stays up over the end of the slice, and in the next one until the first frame that is
//! not idle, which takes it down by itself, or until an event places another one. To drop
//! it is for whoever wants to stand without it, as that banks time. To drop a zone without
//! having one does nothing.
//!
//! A frame of zeros is idle. The state says how many ticks a player has banked by
//! being idle without a zone in the slice before, and that many frames of its plan, the
//! first ones that are not idle, are burst frames: they walk faster and may turn farther.
//! So whether a plan is valid depends on the state it is for.

use crate::config::Config;
use crate::error::SimError;
use crate::state::put_vector;

pub const HEADER_LEN: usize = 3;
pub const PLACE_LEN: usize = 18;
pub const DROP_LEN: usize = 2;
pub const FRAME_LEN: usize = 7;

const PLACE: u8 = 1;
const DROP: u8 = 2;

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

/// What a plan does with the player's zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneEvent {
    pub tick: u16,
    /// The zone that it places, or `None` to drop the one that is up.
    pub zone: Option<Zone>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub event: Option<ZoneEvent>,
    pub frames: Vec<Frame>,
}

impl Frame {
    /// Whether nothing is asked for, neither walking nor jumping nor turning nor
    /// throwing.
    pub fn is_idle(&self) -> bool {
        *self == Frame::default()
    }

    /// Whether it turns, and asks for nothing else.
    pub fn only_turns(&self) -> bool {
        let rest = Frame {
            yaw_delta: 0,
            pitch_delta: 0,
            ..*self
        };
        rest.is_idle() && !self.is_idle()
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
    /// A plan that leaves the zone as it is.
    pub fn of(frames: Vec<Frame>) -> Plan {
        Plan {
            event: None,
            frames,
        }
    }

    /// The zone that it places, and in which tick.
    pub fn placement(&self) -> Option<(u16, Zone)> {
        let event = self.event?;
        Some((event.tick, event.zone?))
    }

    /// The same frames with this zone placed in that tick.
    pub fn placing(self, tick: u16, zone: Zone) -> Plan {
        let zone = Some(zone);
        Plan {
            event: Some(ZoneEvent { tick, zone }),
            ..self
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN + PLACE_LEN + FRAME_LEN * self.frames.len());
        bytes.extend((self.frames.len() as u16).to_le_bytes());
        match self.event {
            None => bytes.push(0),
            Some(ZoneEvent { tick, zone }) => {
                bytes.push(if zone.is_some() { PLACE } else { DROP });
                bytes.extend(tick.to_le_bytes());
                if let Some(Zone { anchor, radius }) = zone {
                    put_vector(&mut bytes, anchor);
                    bytes.extend(radius.to_le_bytes());
                }
            }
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
        let [count0, count1, event] = *header;
        let (event, body) = match event {
            0 => (None, body),
            PLACE => {
                let (event, rest) = body.split_first_chunk::<PLACE_LEN>().ok_or(encoding)?;
                let ([tick0, tick1], zone) = event.split_first_chunk().expect("it is longer");
                let [x, y, z, radius] = floats(zone);
                let anchor = [x, y, z];
                let event = ZoneEvent {
                    tick: u16::from_le_bytes([*tick0, *tick1]),
                    zone: Some(Zone { anchor, radius }),
                };
                (Some(event), rest)
            }
            DROP => {
                let (tick, rest) = body.split_first_chunk::<DROP_LEN>().ok_or(encoding)?;
                let event = ZoneEvent {
                    tick: u16::from_le_bytes(*tick),
                    zone: None,
                };
                (Some(event), rest)
            }
            _ => return Err(encoding),
        };
        let count = usize::from(u16::from_le_bytes([count0, count1]));
        let (frames, rest) = body.split_at_checked(FRAME_LEN * count).ok_or(encoding)?;
        let (frames, _) = frames.as_chunks();
        if count > usize::from(config.ticks_per_slice) {
            return Err(SimError::PlanTooLong);
        }
        if let Some(ZoneEvent { tick, zone }) = event {
            if zone.is_some_and(|zone| !zone.is_valid(config)) {
                return Err(SimError::PlanBadZone);
            }
            if tick >= config.ticks_per_slice {
                return Err(SimError::PlanNoTimeForZone);
            }
        }
        let mut plan = Plan {
            event,
            frames: Vec::with_capacity(count),
        };
        let mut throws = false;
        let placed = plan.placement().map(|(tick, _)| usize::from(tick));
        for (tick, bytes) in frames.iter().enumerate() {
            let frame = Frame::decode(bytes, config.next_turn_cap(banked))?;
            if frame.throw && throws {
                return Err(SimError::PlanBadThrow);
            }
            if !frame.is_idle() && placed.is_some_and(|placed| placed <= tick) {
                return Err(SimError::PlanActsAfterZone);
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
        let mut is_up = is_watching;
        let mut banked = 0;
        for tick in 0..config.ticks_per_slice {
            if let Some(event) = self.event.filter(|event| event.tick == tick) {
                is_up = event.zone.is_some();
            }
            let frame = self.frames.get(usize::from(tick));
            let is_idle = frame.is_none_or(Frame::is_idle);
            is_up &= is_idle;
            banked += u16::from(is_idle && !is_up);
        }
        banked
    }
}

impl Zone {
    pub fn is_valid(&self, config: &Config) -> bool {
        self.anchor.iter().all(|value| value.is_finite()) && config.is_zone_radius(self.radius)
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
        Plan::of(frames.to_vec()).encode()
    }

    fn placed_at(tick: u16, anchor: [f32; 3], radius: f32) -> Option<ZoneEvent> {
        let zone = Some(Zone { anchor, radius });
        Some(ZoneEvent { tick, zone })
    }

    fn dropped_at(tick: u16) -> Option<ZoneEvent> {
        Some(ZoneEvent { tick, zone: None })
    }

    fn with_event(frames: &[Frame], event: Option<ZoneEvent>) -> Vec<u8> {
        let frames = frames.to_vec();
        Plan { event, frames }.encode()
    }

    fn plan_with_zone(frames: &[Frame], anchor: [f32; 3], radius: f32) -> Vec<u8> {
        with_event(frames, placed_at(0, anchor, radius))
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
        let zone = with_event(&[], placed_at(258, [1.0, -2.0, 3.5], 0.75));
        let floats = [1f32, -2.0, 3.5, 0.75].map(f32::to_le_bytes);
        assert_eq!(zone, [&[0, 0, 1, 2, 1], floats.as_flattened()].concat());
        let dropped = with_event(&[THROW], dropped_at(258));
        assert_eq!(dropped, [1, 0, 2, 2, 1, 0, 0, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn length_must_match_the_frame_count() {
        let whole = plan(&[IDLE, IDLE]);
        let trailing = [&whole[..], &[0]].concat();
        let extra_frame = [&whole[..], &[0; FRAME_LEN]].concat();
        let with_zone = plan_with_zone(&[IDLE; 2], [1.0; 3], 1.0);
        let relabelled = |bytes: &[u8], event| {
            let mut bytes = bytes.to_vec();
            bytes[2] = event;
            bytes
        };
        for bytes in [
            &[],
            &whole[..1],
            &whole[..whole.len() - 1],
            &whole[..HEADER_LEN + FRAME_LEN],
            &trailing,
            &extra_frame,
            &with_zone[..HEADER_LEN + PLACE_LEN - 1],
            &with_zone[..with_zone.len() - 1],
            &relabelled(&with_zone, 3),
            &relabelled(&whole, 1),
            &relabelled(&whole, 2),
        ] {
            assert_eq!(check(bytes), Err(SimError::BadPlanEncoding));
        }
        // Without its zone, those bytes are read as frames.
        for event in [0, 2] {
            assert!(check(&relabelled(&with_zone, event)).is_err());
        }
    }

    #[test]
    fn plans_are_decoded_in_order() {
        let config = Config::parse(CONFIG).unwrap();
        let plans = [
            Plan {
                event: placed_at(3, [1.0, -2.0, 3.5], 0.75),
                frames: vec![turn(-600, 0), WALK, THROW],
            },
            Plan::default(),
            Plan {
                event: dropped_at(7),
                frames: vec![turn(258, -2)],
            },
        ];
        let bytes = plans.clone().map(|plan| plan.encode()).concat();
        let decode = |count| decode_all(&bytes, vec![0; count].into_iter(), &config);
        assert_eq!(decode(3).unwrap(), plans);
        let placed = plans.map(|plan| plan.placement().map(|(tick, _)| tick));
        assert_eq!(placed, [Some(3), None, None]);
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
    fn whoever_places_a_zone_does_nothing_else_afterwards() {
        for frame in [WALK, THROW, turn(0, 1), Frame { jump: true, ..IDLE }] {
            // It waits, and does that in tick 5.
            let frames = [&[IDLE; 5][..], &[frame], &[IDLE; 3]].concat();
            let with = |event| check(&with_event(&frames, event));
            for tick in [6, 7, 59] {
                assert_eq!(with(placed_at(tick, [0.0; 3], 1.0)), Ok(()));
            }
            for tick in [0, 5] {
                let refused = with(placed_at(tick, [0.0; 3], 1.0));
                assert_eq!(
                    refused,
                    Err(SimError::PlanActsAfterZone),
                    "{tick} {frame:?}"
                );
                // To drop one ends nothing.
                assert_eq!(with(dropped_at(tick)), Ok(()));
            }
        }
    }

    #[test]
    fn an_event_has_to_be_in_the_slice_and_may_be_before_or_after_the_last_frame() {
        for count in [0, 30, 60] {
            for event in [|tick| placed_at(tick, [0.0; 3], 1.0), dropped_at] {
                let with = |tick| check(&with_event(&vec![IDLE; count], event(tick)));
                for tick in [0, 30, 59] {
                    assert_eq!(with(tick), Ok(()));
                }
                for tick in [60, u16::MAX] {
                    assert_eq!(with(tick), Err(SimError::PlanNoTimeForZone));
                }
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
        let placed = |tick| placed_at(tick, [0.0; 3], 1.0);
        let mixed = vec![IDLE, IDLE, turn(1, 0), IDLE, THROW, WALK, IDLE];
        // Without a zone at the start, and with one.
        for (event, frames, expected) in [
            (None, vec![], [60, 0]),
            (None, vec![IDLE; 60], [60, 0]),
            (None, vec![WALK; 60], [0, 0]),
            // One that is up drops with the turn.
            (None, mixed.clone(), [57, 55]),
            (placed(0), vec![], [0, 0]),
            (placed(7), mixed.clone(), [4, 2]),
            // It waits, and then watches.
            (placed(20), vec![WALK; 10], [10, 10]),
            (placed(20), vec![IDLE; 30], [20, 0]),
            (dropped_at(0), mixed.clone(), [57, 57]),
            (dropped_at(3), mixed, [57, 55]),
            (dropped_at(20), vec![], [60, 40]),
        ] {
            let plan = Plan { event, frames };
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
        let with_zone = |count, tick, radius| {
            let event = placed_at(tick, [0.0; 3], radius);
            check(&with_event(&vec![fast; count], event))
        };
        assert_eq!(with_zone(61, 60, 9.0), Err(SimError::PlanTooLong));
        assert_eq!(with_zone(60, 60, 9.0), Err(SimError::PlanBadZone));
        assert_eq!(with_zone(60, 60, 4.0), Err(SimError::PlanNoTimeForZone));
        assert_eq!(with_zone(60, 59, 4.0), Err(SimError::PlanTurnRate));
    }
}
