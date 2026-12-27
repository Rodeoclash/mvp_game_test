//! What happened during a slice, tick by tick, for playback.
//!
//! Little-endian. `u8 player_count`, `u16 tick_count`, then for each tick:
//!
//! - per player in index order `pos: 3 x f32` (feet), `yaw: i32`, `pitch: i32`,
//!   `aim_yaw: i32`, `aim_pitch: i32`, `health: u32`, `flags: u8` (bit 0 =
//!   grounded, bit 1 = alive, bit 2 = the player's zone was live, bit 3 = the
//!   player spent a banked tick on this one, so that it was a burst frame),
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
//! two shots, that is where a shot at it leads to, before the spread. Otherwise it is
//! the view, as it always is in a preview.

use crate::state::{ALIVE, Bullet, GROUNDED, Grenade, Player, put_vector};

pub const HEADER_LEN: usize = 3;
pub const PLAYER_LEN: usize = 33;
pub const COUNT_LEN: usize = 4;
pub const BULLET_LEN: usize = 17;
pub const GRENADE_COUNT_LEN: usize = 1;

pub const ZONE_LIVE: u8 = 4;
pub const BURST: u8 = 8;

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

/// What a trace shows of a player in one tick.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub player: &'a Player,
    /// Yaw and pitch towards its target, if there is one.
    pub aim: Option<(i32, i32)>,
    pub zone_live: bool,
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
                is_burst,
            } = shown;
            put_vector(bytes, player.pos);
            bytes.extend(player.yaw.to_le_bytes());
            bytes.extend(player.pitch.to_le_bytes());
            let (aim_yaw, aim_pitch) = aim.unwrap_or((player.yaw, player.pitch));
            bytes.extend(aim_yaw.to_le_bytes());
            bytes.extend(aim_pitch.to_le_bytes());
            bytes.extend(player.health.to_le_bytes());
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            bytes.push(
                flag(player.grounded, GROUNDED)
                    | flag(player.is_alive(), ALIVE)
                    | flag(zone_live, ZONE_LIVE)
                    | flag(is_burst, BURST),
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
            aim: Some((258, -3)),
            zone_live: true,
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
            vec![75, 0, 0, 0, 0b1111],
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
        assert_eq!(trace.into_bytes(), expected.concat());
    }
}
