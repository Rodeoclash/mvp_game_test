//! What happened during a slice, tick by tick, for playback.
//!
//! Little-endian. `u8 player_count`, `u16 tick_count`, then for each tick:
//!
//! - per player in index order `pos: 3 x f32` (feet), `yaw: i32`, `pitch: i32`,
//!   `aim_yaw: i32`, `aim_pitch: i32`, `aim_progress: u8`, `health: u32`, `flags: u8`
//!   (bit 0 = grounded, bit 1 = alive, bit 2 = the player's zone was live, bit 3 =
//!   the player spent a banked tick on this one, so that it was a burst frame, bit 4 =
//!   the player had a zone up, live or not),
//! - `u32 bullet_count`, then per bullet in flight `id: u32`, `owner: u8`,
//!   `pos: 3 x f32`,
//! - `u8 grenade_count`, then per grenade that is still to go off `owner: u8`,
//!   `pos: 3 x f32`, `fuse: i32`, the ticks left,
//! - `u32 event_count`, then per event `kind: u8`, `owner: u8`,
//!   `point: 3 x f32` and what the kind adds:
//!   - 1, shot: `bullet: u32`, `direction: 3 x f32`, a unit vector. `point` is
//!     the muzzle.
//!   - 2, a bullet hits a player: `bullet: u32`, `victim: u8`, `killed: u8` (0
//!     or 1).
//!   - 3, a bullet hits the level: `bullet: u32`.
//!   - 4, blast: nothing. `point` is the grenade.
//!   - 5, a blast hurts a player: `victim: u8`, `damage: u32`, `killed: u8` (0
//!     or 1). `point` is the grenade.
//!
//! `owner` is the player who fired the bullet or threw the grenade. `damage` may
//! be more than the health that was left.
//!
//! Players, bullets and grenades are as they are at the end of the tick. The
//! events are the shots in player order, then the bullets that hit the level in
//! bullet order, then those that hit players in the order they took effect, then
//! the blasts, each followed by those it hurt in player order. A bullet that
//! leaves the level just stops being listed. A grenade left its owner's eye as the
//! tick of the throw began, and is listed from that tick on. In the tick of its
//! blast it is not listed any more.
//!
//! Yaw and pitch are the view that the plan led to, in centidegrees as in a state. The
//! aim is where the weapon points: while there is a target in the zone, also between
//! two shots, that is where a shot at it leads to. Otherwise it is the view, as it always
//! is in a preview. The progress is how far it has got with aiming at that target: 0
//! without one, 255 in the tick of the first shot and for as long as the target stays
//! after that, and in between the ticks that it has aimed for, this one included, as a
//! share of those that it needs and the one of the shot. As what it needs changes with
//! its own speed and the angle to the target, that can also go down.

use rapier3d::prelude::Vector;

use crate::state::{ALIVE, Bullet, GROUNDED, Grenade, Player, put_vector};

pub const HEADER_LEN: usize = 3;
pub const PLAYER_LEN: usize = 34;
pub const COUNT_LEN: usize = 4;
pub const BULLET_LEN: usize = 17;
pub const GRENADE_COUNT_LEN: usize = 1;
pub const GRENADE_LEN: usize = 17;
/// Of an event, without what its kind adds.
pub const EVENT_LEN: usize = 14;

pub const ZONE_LIVE: u8 = 4;
pub const BURST: u8 = 8;
pub const ZONE_UP: u8 = 16;

/// The `aim_progress` of somebody who fires at its target, or has done so.
pub const FULL_AIM: u8 = u8::MAX;

pub const SHOT: u8 = 1;
pub const HIT: u8 = 2;
pub const IMPACT: u8 = 3;
pub const BLAST: u8 = 4;
pub const BLAST_HIT: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// Index of the player whose bullet or grenade it is.
    pub owner: u8,
    pub point: [f32; 3],
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    Shot {
        bullet: u32,
        direction: [f32; 3],
    },
    Hit {
        bullet: u32,
        victim: u8,
        killed: bool,
    },
    Impact {
        bullet: u32,
    },
    Blast,
    BlastHit {
        victim: u8,
        damage: u32,
        killed: bool,
    },
}

/// How somebody aims at its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aim {
    /// Where a shot leads to, in centidegrees as in a [`Player`].
    pub yaw: i32,
    pub pitch: i32,
    /// Up to [`FULL_AIM`].
    pub progress: u8,
}

/// What a trace shows of a player in one tick.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub player: &'a Player,
    /// At its target, if there is one.
    pub aim: Option<Aim>,
    pub zone_live: bool,
    pub zone_up: bool,
    pub is_burst: bool,
}

/// An encoded trace being written.
pub struct Trace(Vec<u8>);

impl Trace {
    /// A trace holding only its header, with room for ticks in which nothing
    /// flies, lies or happens.
    pub fn new(player_count: u8, ticks: u16) -> Trace {
        let tick_len = PLAYER_LEN * usize::from(player_count) + 2 * COUNT_LEN + GRENADE_COUNT_LEN;
        let mut bytes = Vec::with_capacity(HEADER_LEN + tick_len * usize::from(ticks));
        bytes.push(player_count);
        bytes.extend(ticks.to_le_bytes());
        Trace(bytes)
    }

    /// Appends one tick. Of the grenades, those that have gone off are left out.
    pub fn push<'a>(
        &mut self,
        players: impl IntoIterator<Item = Shown<'a>>,
        bullets: &[Bullet],
        grenades: &[Grenade],
        events: &[Event],
    ) {
        let bytes = &mut self.0;
        for shown in players {
            let Shown {
                player,
                aim,
                zone_live,
                zone_up,
                is_burst,
            } = shown;
            put_vector(bytes, player.pos);
            bytes.extend(player.yaw.to_le_bytes());
            bytes.extend(player.pitch.to_le_bytes());
            let aim = aim.unwrap_or(Aim {
                yaw: player.yaw,
                pitch: player.pitch,
                progress: 0,
            });
            bytes.extend(aim.yaw.to_le_bytes());
            bytes.extend(aim.pitch.to_le_bytes());
            bytes.push(aim.progress);
            bytes.extend(player.health.to_le_bytes());
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            bytes.push(
                flag(player.grounded, GROUNDED)
                    | flag(player.is_alive(), ALIVE)
                    | flag(zone_live, ZONE_LIVE)
                    | flag(is_burst, BURST)
                    | flag(zone_up, ZONE_UP),
            );
        }
        bytes.extend((bullets.len() as u32).to_le_bytes());
        for bullet in bullets {
            bytes.extend(bullet.id.to_le_bytes());
            bytes.push(bullet.owner);
            put_vector(bytes, bullet.pos);
        }
        let live = grenades.iter().filter(|grenade| grenade.is_live());
        bytes.push(live.clone().count() as u8);
        for grenade in live {
            bytes.push(grenade.owner);
            put_vector(bytes, grenade.pos);
            bytes.extend(grenade.fuse.to_le_bytes());
        }
        bytes.extend((events.len() as u32).to_le_bytes());
        for event in events {
            bytes.push(match event.kind {
                EventKind::Shot { .. } => SHOT,
                EventKind::Hit { .. } => HIT,
                EventKind::Impact { .. } => IMPACT,
                EventKind::Blast => BLAST,
                EventKind::BlastHit { .. } => BLAST_HIT,
            });
            bytes.push(event.owner);
            put_vector(bytes, event.point);
            match event.kind {
                EventKind::Shot { bullet, direction } => {
                    bytes.extend(bullet.to_le_bytes());
                    put_vector(bytes, direction);
                }
                EventKind::Hit {
                    bullet,
                    victim,
                    killed,
                } => {
                    bytes.extend(bullet.to_le_bytes());
                    bytes.extend([victim, u8::from(killed)]);
                }
                EventKind::Impact { bullet } => bytes.extend(bullet.to_le_bytes()),
                EventKind::Blast => {}
                EventKind::BlastHit {
                    victim,
                    damage,
                    killed,
                } => {
                    bytes.push(victim);
                    bytes.extend(damage.to_le_bytes());
                    bytes.push(u8::from(killed));
                }
            }
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// A player of an encoded trace after a tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub feet: Vector,
    pub is_alive: bool,
    /// Whether it had a zone up.
    pub is_watching: bool,
}

/// The players of an encoded trace.
pub struct Bodies<'a> {
    pub player_count: usize,
    /// Of all players, by tick.
    ticks: Vec<&'a [[u8; PLAYER_LEN]]>,
}

impl<'a> Bodies<'a> {
    /// `None` if `trace` is no trace.
    pub fn decode(trace: &'a [u8]) -> Option<Bodies<'a>> {
        let (&[player_count, ticks0, ticks1], mut rest) = trace.split_first_chunk()?;
        let player_count = usize::from(player_count);
        let tick_count = u16::from_le_bytes([ticks0, ticks1]);
        let mut take = |len: usize| {
            let (taken, left) = rest.split_at_checked(len)?;
            rest = left;
            Some(taken)
        };
        let count = |bytes: &[u8]| Some(u32::from_le_bytes(*bytes.first_chunk()?) as usize);
        let mut ticks = Vec::new();
        for _ in 0..tick_count {
            ticks.push(take(PLAYER_LEN * player_count)?.as_chunks().0);
            let bullets = count(take(COUNT_LEN)?)?;
            take(BULLET_LEN.checked_mul(bullets)?)?;
            let grenades = take(GRENADE_COUNT_LEN)?[0];
            take(GRENADE_LEN * usize::from(grenades))?;
            for _ in 0..count(take(COUNT_LEN)?)? {
                let added = match take(EVENT_LEN)?[0] {
                    SHOT => 16,
                    HIT | BLAST_HIT => 6,
                    IMPACT => 4,
                    BLAST => 0,
                    _ => return None,
                };
                take(added)?;
            }
        }
        let bodies = Bodies {
            player_count,
            ticks,
        };
        let is_finite = |player| bodies.of(player).all(|body| body.feet.is_finite());
        let is_whole = rest.is_empty() && (0..player_count).all(is_finite);
        is_whole.then_some(bodies)
    }

    /// A player, tick by tick.
    pub fn of(&self, player: usize) -> impl Iterator<Item = Body> {
        self.ticks.iter().map(move |bodies| {
            let bytes = &bodies[player];
            let (words, _) = bytes.as_chunks::<4>();
            let [x, y, z] = [0, 1, 2].map(|axis| f32::from_le_bytes(words[axis]));
            let flags = bytes[PLAYER_LEN - 1];
            Body {
                feet: Vector::new(x, y, z),
                is_alive: flags & ALIVE != 0,
                is_watching: flags & ZONE_UP != 0,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_fixed() {
        let player = Player {
            pos: [1.5, 0.0, -2.0],
            vel_y: 0.0,
            yaw: 35999,
            pitch: -8900,
            grounded: true,
            health: 75,
            frags: 3,
            cooldown: 2,
            banked: 1,
            focus: None,
            watch: None,
        };
        let bullet = Bullet {
            id: 0x0102_0304,
            pos: [4.0, 5.0, 6.0],
            vel: [60.0, 0.0, 0.0],
            owner: 7,
        };
        let grenade = |owner, fuse| Grenade {
            owner,
            pos: [7.0, 0.1, 9.0],
            vel: [1.0, 2.0, 3.0],
            angvel: [4.0, 5.0, 6.0],
            fuse,
            at_rest: false,
            wait: 1,
        };
        let event = |kind| Event {
            owner: 1,
            point: [0.5, 0.25, 0.125],
            kind,
        };
        let events = [
            event(EventKind::Shot {
                bullet: 9,
                direction: [0.0, 1.0, 0.0],
            }),
            event(EventKind::Impact { bullet: 10 }),
            event(EventKind::Hit {
                bullet: 11,
                victim: 4,
                killed: true,
            }),
            event(EventKind::Blast),
            event(EventKind::BlastHit {
                victim: 5,
                damage: 0x0201,
                killed: false,
            }),
        ];
        let mut trace = Trace::new(1, 1);
        // The first and the last grenade have gone off.
        let grenades = [grenade(2, 0), grenade(3, 258), grenade(4, -7)];
        let shown = Shown {
            player: &player,
            aim: Some(Aim {
                yaw: 258,
                pitch: -3,
                progress: 77,
            }),
            zone_live: true,
            zone_up: true,
            is_burst: true,
        };
        trace.push([shown], &[bullet], &grenades, &events);

        let floats = |values: [f32; 3]| values.map(f32::to_le_bytes).concat();
        let head = |kind| [vec![kind, 1], floats([0.5, 0.25, 0.125])].concat();
        let expected = [
            vec![1, 1, 0],
            floats([1.5, 0.0, -2.0]),
            35999i32.to_le_bytes().to_vec(),
            (-8900i32).to_le_bytes().to_vec(),
            vec![2, 1, 0, 0, 0xfd, 0xff, 0xff, 0xff],
            vec![77, 75, 0, 0, 0, 0b11111],
            vec![1, 0, 0, 0],
            vec![4, 3, 2, 1, 7],
            floats([4.0, 5.0, 6.0]),
            vec![1, 3],
            floats([7.0, 0.1, 9.0]),
            vec![2, 1, 0, 0],
            vec![5, 0, 0, 0],
            head(1),
            vec![9, 0, 0, 0],
            floats([0.0, 1.0, 0.0]),
            head(3),
            vec![10, 0, 0, 0],
            head(2),
            vec![11, 0, 0, 0, 4, 1],
            head(4),
            head(5),
            vec![5, 1, 2, 0, 0, 0],
        ];
        let trace = trace.into_bytes();
        assert_eq!(trace, expected.concat());

        // It can be read back, with one event of every kind to skip, but only whole.
        let bodies = Bodies::decode(&trace).unwrap();
        assert_eq!(bodies.player_count, 1);
        let body = Body {
            feet: Vector::new(1.5, 0.0, -2.0),
            is_alive: true,
            is_watching: true,
        };
        assert_eq!(bodies.of(0).collect::<Vec<_>>(), [body]);
        for len in 0..trace.len() {
            assert!(Bodies::decode(&trace[..len]).is_none(), "{len}");
        }
        assert!(Bodies::decode(&[&trace[..], &[0]].concat()).is_none());
        let with = |offset: usize, bytes: &[u8]| {
            let mut damaged = trace.clone();
            damaged[offset..offset + bytes.len()].copy_from_slice(bytes);
            damaged
        };
        assert!(Bodies::decode(&with(3, &f32::NAN.to_le_bytes())).is_none());
        // The kind of the first event: header, player, a bullet, a grenade, and counts.
        let kind = 3 + 34 + 4 + 17 + 1 + 17 + 4;
        assert_eq!(trace[kind], 1);
        assert!(Bodies::decode(&with(kind, &[6])).is_none());
    }
}
