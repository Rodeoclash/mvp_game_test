//! One player's input for a slice.
//!
//! Little-endian: `u16 frame_count`, `window_count: u8`, up to 3, then per window `start:
//! u16`, `end: u16`, `kept: u8` (0 or 1), `anchor: 3 x f32` and `radius: f32`, then the
//! frames.
//!
//! In a window the player has a zone up: from the tick `start` on, counted from 0, and
//! before the tick `end`, which is at most the number of ticks in a slice and may lie
//! past the frames. Windows are in order and do not overlap. One that is `kept` starts at
//! 0 and goes on with the zone that the player had up as the slice before ended, so its
//! anchor and radius are those of the state, whatever the plan says. That is refused if
//! there is none. Every other window raises a new zone.
//!
//! A frame is `forward: i8`, `strafe: i8`, `flags: u8` (bit 0 = jump, bit 1 = throw a
//! grenade), `yaw_delta: i16`, `pitch_delta: i16` in centidegrees. Positive yaw turns
//! left seen from above, positive pitch looks up. A grenade leaves along the view that
//! its frame turns to. At most one frame of a plan throws.
//!
//! Every frame takes one tick, and its turn is capped. Frames missing up to the end of
//! the slice mean "stand still". While a zone is up, the player walks more slowly.
//!
//! A frame of zeros is idle. The state says how many ticks a player has banked by
//! being idle without a zone in the slice before, and that many frames of its plan, the
//! first ones that are not idle, are burst frames: they walk faster and may turn farther.
//! So whether a plan is valid depends on the state it is for.

use crate::config::Config;
use crate::error::SimError;
use crate::state::{Player, put_vector};

pub const HEADER_LEN: usize = 3;
pub const WINDOW_LEN: usize = 21;
pub const FRAME_LEN: usize = 7;
/// The most windows of a plan.
pub const MOST_WINDOWS: usize = 3;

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
    /// Whether it has a zone up, which slows its walk.
    pub is_watching: bool,
}

/// A circle in the world to watch from wherever the player stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub anchor: [f32; 3],
    pub radius: f32,
}

/// The ticks of a plan in which a zone is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub start: u16,
    /// The tick after the last.
    pub end: u16,
    /// Whether it goes on with the zone of the slice before.
    pub kept: bool,
    pub zone: Zone,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub windows: Vec<Window>,
    pub frames: Vec<Frame>,
}

impl Window {
    /// Decodes a window of `player`. Whether it goes with the others is still open.
    fn decode(
        bytes: &[u8; WINDOW_LEN],
        player: &Player,
        config: &Config,
    ) -> Result<Window, SimError> {
        let ([start0, start1, end0, end1, kept], zone) =
            bytes.split_first_chunk().expect("it is longer");
        let (words, _) = zone.as_chunks::<4>();
        let [x, y, z, radius] = std::array::from_fn(|index| f32::from_le_bytes(words[index]));
        let (start, end) = (
            u16::from_le_bytes([*start0, *start1]),
            u16::from_le_bytes([*end0, *end1]),
        );
        let (kept, zone) = match kept {
            0 => (
                false,
                Zone {
                    anchor: [x, y, z],
                    radius,
                },
            ),
            1 => {
                let watch = player.watch.filter(|_| start == 0);
                (true, watch.ok_or(SimError::PlanNothingToKeep)?.zone)
            }
            _ => return Err(SimError::BadPlanEncoding),
        };
        if start >= end || end > config.ticks_per_slice {
            return Err(SimError::PlanBadWindow);
        }
        let is_finite = zone.anchor.iter().all(|value| value.is_finite());
        if !is_finite || !config.is_zone_radius(zone.radius) {
            return Err(SimError::PlanBadZone);
        }
        Ok(Window {
            start,
            end,
            kept,
            zone,
        })
    }

    pub fn contains(&self, tick: usize) -> bool {
        (usize::from(self.start)..self.end.into()).contains(&tick)
    }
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

impl Plan {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            HEADER_LEN + WINDOW_LEN * self.windows.len() + FRAME_LEN * self.frames.len(),
        );
        bytes.extend((self.frames.len() as u16).to_le_bytes());
        bytes.push(self.windows.len() as u8);
        for window in &self.windows {
            bytes.extend(window.start.to_le_bytes());
            bytes.extend(window.end.to_le_bytes());
            bytes.push(window.kept.into());
            put_vector(&mut bytes, window.zone.anchor);
            bytes.extend(window.zone.radius.to_le_bytes());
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
    /// for `player` as the slice begins.
    fn split_first<'a>(
        bytes: &'a [u8],
        player: &Player,
        config: &Config,
    ) -> Result<(Plan, &'a [u8]), SimError> {
        let encoding = SimError::BadPlanEncoding;
        let (header, body) = bytes.split_first_chunk::<HEADER_LEN>().ok_or(encoding)?;
        let [count0, count1, window_count] = *header;
        let window_count = usize::from(window_count);
        let (windows, body) = body
            .split_at_checked(WINDOW_LEN * window_count)
            .ok_or(encoding)?;
        let count = usize::from(u16::from_le_bytes([count0, count1]));
        let (frames, rest) = body.split_at_checked(FRAME_LEN * count).ok_or(encoding)?;
        let (frames, _) = frames.as_chunks();
        if count > usize::from(config.ticks_per_slice) {
            return Err(SimError::PlanTooLong);
        }
        if window_count > MOST_WINDOWS {
            return Err(SimError::PlanBadWindow);
        }
        let windows = windows.as_chunks().0.iter();
        let windows: Vec<Window> = windows
            .map(|window| Window::decode(window, player, config))
            .collect::<Result<_, _>>()?;
        if windows.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return Err(SimError::PlanBadWindow);
        }
        let mut plan = Plan {
            windows,
            frames: Vec::with_capacity(count),
        };
        let mut banked = player.banked;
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

    /// Decodes and validates `bytes` as exactly one plan of `player` as the slice begins.
    pub fn decode(bytes: &[u8], player: &Player, config: &Config) -> Result<Plan, SimError> {
        let (plan, rest) = Plan::split_first(bytes, player, config)?;
        if rest.is_empty() {
            Ok(plan)
        } else {
            Err(SimError::BadPlanEncoding)
        }
    }

    /// The window that the tick is in.
    pub fn window_at(&self, tick: usize) -> Option<&Window> {
        self.windows.iter().find(|window| window.contains(tick))
    }

    /// The ticks that it banks for the next slice: those in which the player neither does
    /// anything nor has a zone up.
    pub fn banks(&self, config: &Config) -> u16 {
        let is_banked = |tick: &usize| {
            self.frames.get(*tick).is_none_or(Frame::is_idle) && self.window_at(*tick).is_none()
        };
        (0..config.ticks_per_slice.into()).filter(is_banked).count() as u16
    }
}

/// Decodes and validates one plan for each of the `players`, stored back to back.
pub fn decode_all(
    mut bytes: &[u8],
    players: &[Player],
    config: &Config,
) -> Result<Vec<Plan>, SimError> {
    let mut plans = Vec::with_capacity(players.len());
    for player in players {
        let (plan, rest) = Plan::split_first(bytes, player, config)?;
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
    use crate::state::Watch;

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
        with_windows(frames, &[])
    }

    fn with_windows(frames: &[Frame], windows: &[Window]) -> Vec<u8> {
        let plan = Plan {
            windows: windows.to_vec(),
            frames: frames.to_vec(),
        };
        plan.encode()
    }

    const ZONE: Zone = Zone {
        anchor: [1.0, -2.0, 3.5],
        radius: 0.75,
    };

    fn window(start: u16, end: u16) -> Window {
        Window {
            start,
            end,
            kept: false,
            zone: ZONE,
        }
    }

    fn check(bytes: &[u8]) -> Result<(), SimError> {
        check_with(0, bytes)
    }

    fn check_with(banked: u16, bytes: &[u8]) -> Result<(), SimError> {
        let player = Player {
            banked,
            ..Player::standing_at([0.0; 3])
        };
        Plan::decode(bytes, &player, &Config::parse(CONFIG).unwrap()).map(drop)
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
        let kept = Window {
            kept: true,
            ..window(0, 3)
        };
        let windows = with_windows(&[THROW], &[kept, window(3, 258)]);
        let floats = [1f32, -2.0, 3.5, 0.75].map(f32::to_le_bytes);
        let floats = floats.as_flattened();
        let expected = [
            &[1, 0, 2][..],
            &[0, 0, 3, 0, 1],
            floats,
            &[3, 0, 2, 1, 0],
            floats,
            &[0, 0, 2, 0, 0, 0, 0],
        ];
        assert_eq!(windows, expected.concat());
    }

    #[test]
    fn length_must_match_the_frame_count() {
        let whole = plan(&[IDLE, IDLE]);
        let trailing = [&whole[..], &[0]].concat();
        let extra_frame = [&whole[..], &[0; FRAME_LEN]].concat();
        let with_zone = with_windows(&[IDLE; 2], &[window(0, 9)]);
        let relabelled = |bytes: &[u8], window_count| {
            let mut bytes = bytes.to_vec();
            bytes[2] = window_count;
            bytes
        };
        let mut half_kept = with_zone.clone();
        half_kept[HEADER_LEN + 4] = 2;
        for bytes in [
            &[],
            &whole[..1],
            &whole[..whole.len() - 1],
            &whole[..HEADER_LEN + FRAME_LEN],
            &trailing,
            &extra_frame,
            &half_kept,
            &with_zone[..HEADER_LEN + WINDOW_LEN - 1],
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
        let plans = [
            Plan {
                windows: vec![window(0, 10), window(20, 60)],
                frames: vec![turn(-600, 0), WALK, THROW],
            },
            Plan::default(),
            Plan {
                windows: vec![],
                frames: vec![turn(258, -2)],
            },
        ];
        let bytes = plans.clone().map(|plan| plan.encode()).concat();
        let decode = |count| {
            let players = vec![Player::standing_at([0.0; 3]); count];
            decode_all(&bytes, &players, &config)
        };
        assert_eq!(decode(3).unwrap(), plans);
        for count in [2, 4] {
            assert_eq!(decode(count), Err(SimError::BadPlanEncoding));
        }
    }

    #[test]
    fn zone_must_be_finite_and_within_the_radius_range() {
        let with = |anchor, radius| {
            let zone = Zone { anchor, radius };
            let window = Window {
                zone,
                ..window(0, 60)
            };
            check(&with_windows(&[], &[window]))
        };
        for radius in [0.5, 4.0] {
            assert_eq!(with([1e30; 3], radius), Ok(()));
        }
        for (anchor, radius) in [
            ([0.0, f32::NAN, 0.0], 1.0),
            ([0.0, 0.0, f32::INFINITY], 1.0),
            ([0.0; 3], 0.49),
            ([0.0; 3], 4.01),
            ([0.0; 3], f32::NAN),
        ] {
            assert_eq!(with(anchor, radius), Err(SimError::PlanBadZone));
        }
    }

    #[test]
    fn windows_are_few_in_order_and_within_the_slice() {
        for windows in [
            &[(0, 60)][..],
            &[(59, 60)],
            // Right after each other as well.
            &[(0, 10), (10, 20), (30, 60)],
        ] {
            let windows: Vec<_> = windows.iter().map(|(a, b)| window(*a, *b)).collect();
            assert_eq!(check(&with_windows(&[], &windows)), Ok(()));
            // They leave all ticks to the frames.
            assert_eq!(check(&with_windows(&[WALK; 60], &windows)), Ok(()));
        }
        for windows in [
            &[(0, 61)][..],
            &[(60, 61)],
            &[(5, 5)],
            &[(6, 5)],
            &[(0, 10), (9, 20)],
            &[(20, 30), (0, 10)],
            &[(0, 10), (10, 20), (20, 30), (30, 40)],
        ] {
            let bytes: Vec<_> = windows.iter().map(|(a, b)| window(*a, *b)).collect();
            assert_eq!(
                check(&with_windows(&[], &bytes)),
                Err(SimError::PlanBadWindow),
                "{windows:?}"
            );
        }
    }

    #[test]
    fn only_a_zone_that_is_up_can_be_kept_and_only_from_the_start() {
        let config = Config::parse(CONFIG).unwrap();
        let kept = |start| Window {
            kept: true,
            zone: Zone {
                anchor: [f32::NAN; 3],
                radius: -1.0,
            },
            ..window(start, 30)
        };
        let nobody = Player::standing_at([0.0; 3]);
        let watching = Player {
            watch: Some(Watch { zone: ZONE, age: 7 }),
            ..nobody
        };
        let decode = |player: &Player, windows: &[Window]| {
            Plan::decode(&with_windows(&[], windows), player, &config)
        };
        // Its own anchor and radius do not count.
        let plan = decode(&watching, &[kept(0), window(40, 50)]).unwrap();
        assert_eq!((plan.windows[0].kept, plan.windows[0].zone), (true, ZONE));
        let refused = Err(SimError::PlanNothingToKeep);
        assert_eq!(decode(&nobody, &[kept(0)]), refused);
        assert_eq!(decode(&watching, &[kept(1)]), refused);
        assert_eq!(decode(&watching, &[window(0, 5), kept(5)]), refused);
        // Nobody has to.
        assert!(decode(&watching, &[window(0, 5)]).is_ok());
        assert!(decode(&watching, &[]).is_ok());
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
        for (windows, frames, expected) in [
            (vec![], vec![], 60),
            (vec![], vec![WALK; 60], 0),
            (vec![], vec![turn(1, 0), IDLE, THROW, WALK, IDLE], 57),
            (vec![window(0, 60)], vec![], 0),
            // The first 10 are spent, and 20 to 40 watched.
            (vec![window(20, 40)], vec![WALK; 10], 30),
            // What is both counts once.
            (vec![window(5, 15)], vec![WALK; 10], 45),
            (vec![window(0, 5), window(55, 60)], vec![IDLE; 60], 50),
        ] {
            let plan = Plan { windows, frames };
            assert_eq!(plan.banks(&config), expected, "{plan:?}");
        }
    }

    #[test]
    fn huge_turn_rate_allows_any_delta() {
        let config = Config::parse(&config_with("turn_rate_deg_per_s", json!(1e38))).unwrap();
        let plan = plan(&[turn(i16::MIN, i16::MIN)]);
        assert!(Plan::decode(&plan, &Player::standing_at([0.0; 3]), &config).is_ok());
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
        let with = |count, windows: &[Window]| check(&with_windows(&vec![fast; count], windows));
        let huge = Window {
            zone: Zone {
                radius: 9.0,
                ..ZONE
            },
            ..window(0, 9)
        };
        assert_eq!(with(61, &[huge]), Err(SimError::PlanTooLong));
        assert_eq!(with(9, &[huge; 4]), Err(SimError::PlanBadWindow));
        assert_eq!(with(9, &[huge; 2]), Err(SimError::PlanBadZone));
        assert_eq!(with(9, &[window(0, 9); 2]), Err(SimError::PlanBadWindow));
        assert_eq!(with(9, &[window(0, 9)]), Err(SimError::PlanTurnRate));
    }
}
