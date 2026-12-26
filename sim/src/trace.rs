//! What happened during a slice, tick by tick, for playback.
//!
//! Little-endian. `u8 player_count`, `u16 tick_count`, then for each tick:
//!
//! - per player in index order `pos: 3 x f32` (feet), `yaw: i32`, `pitch: i32`,
//!   `health: u32`, `flags: u8` (bit 0 = grounded, bit 1 = alive, bit 2 = the
//!   player's zone was live),
//! - `u32 bullet_count`, then per bullet in flight `id: u32`, `owner: u8`,
//!   `pos: 3 x f32`,
//! - `u32 event_count`, then per event `kind: u8`, `bullet: u32`, `owner: u8`,
//!   `point: 3 x f32` and what the kind adds:
//!   - 1, shot: `direction: 3 x f32`, a unit vector. `point` is the muzzle.
//!   - 2, hit: `victim: u8`, `killed: u8` (0 or 1).
//!   - 3, impact on the level: nothing.
//!
//! Players and bullets are as they are at the end of the tick. The events are
//! the shots in player order, then the impacts in bullet order, then the hits in
//! the order they took effect. A bullet that leaves the level just stops being
//! listed.

use crate::state::{ALIVE, Bullet, GROUNDED, Player, put_vector};

pub const HEADER_LEN: usize = 3;
pub const PLAYER_LEN: usize = 25;
pub const COUNT_LEN: usize = 4;
pub const BULLET_LEN: usize = 17;

pub const ZONE_LIVE: u8 = 4;

pub const SHOT: u8 = 1;
pub const HIT: u8 = 2;
pub const IMPACT: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub bullet: u32,
    pub owner: u8,
    pub point: [f32; 3],
    pub kind: EventKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    Shot { direction: [f32; 3] },
    Hit { victim: u8, killed: bool },
    Impact,
}

/// An encoded trace being written.
pub struct Trace(Vec<u8>);

impl Trace {
    /// A trace holding only its header, with room for ticks without bullets.
    pub fn new(player_count: u8, ticks: u16) -> Trace {
        let tick_len = PLAYER_LEN * usize::from(player_count) + 2 * COUNT_LEN;
        let mut bytes = Vec::with_capacity(HEADER_LEN + tick_len * usize::from(ticks));
        bytes.push(player_count);
        bytes.extend(ticks.to_le_bytes());
        Trace(bytes)
    }

    /// Appends one tick. Each player comes with whether its zone was live.
    pub fn push<'a>(
        &mut self,
        players: impl IntoIterator<Item = (&'a Player, bool)>,
        bullets: &[Bullet],
        events: &[Event],
    ) {
        let bytes = &mut self.0;
        for (player, zone_live) in players {
            put_vector(bytes, player.pos);
            bytes.extend(player.yaw.to_le_bytes());
            bytes.extend(player.pitch.to_le_bytes());
            bytes.extend(player.health.to_le_bytes());
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            bytes.push(
                flag(player.grounded, GROUNDED)
                    | flag(player.is_alive(), ALIVE)
                    | flag(zone_live, ZONE_LIVE),
            );
        }
        bytes.extend((bullets.len() as u32).to_le_bytes());
        for bullet in bullets {
            bytes.extend(bullet.id.to_le_bytes());
            bytes.push(bullet.owner);
            put_vector(bytes, bullet.pos);
        }
        bytes.extend((events.len() as u32).to_le_bytes());
        for event in events {
            bytes.push(match event.kind {
                EventKind::Shot { .. } => SHOT,
                EventKind::Hit { .. } => HIT,
                EventKind::Impact => IMPACT,
            });
            bytes.extend(event.bullet.to_le_bytes());
            bytes.push(event.owner);
            put_vector(bytes, event.point);
            match event.kind {
                EventKind::Shot { direction } => put_vector(bytes, direction),
                EventKind::Hit { victim, killed } => bytes.extend([victim, u8::from(killed)]),
                EventKind::Impact => {}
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
        };
        let bullet = Bullet {
            id: 0x0102_0304,
            pos: [4.0, 5.0, 6.0],
            vel: [60.0, 0.0, 0.0],
            owner: 7,
        };
        let event = |kind| Event {
            bullet: 9,
            owner: 1,
            point: [0.5, 0.25, 0.125],
            kind,
        };
        let events = [
            event(EventKind::Shot {
                direction: [0.0, 1.0, 0.0],
            }),
            event(EventKind::Impact),
            event(EventKind::Hit {
                victim: 4,
                killed: true,
            }),
        ];
        let mut trace = Trace::new(1, 1);
        trace.push([(&player, true)], &[bullet], &events);

        let floats = |values: [f32; 3]| values.map(f32::to_le_bytes).concat();
        let head = |kind| [vec![kind, 9, 0, 0, 0, 1], floats([0.5, 0.25, 0.125])].concat();
        let expected = [
            vec![1, 1, 0],
            floats([1.5, 0.0, -2.0]),
            35999i32.to_le_bytes().to_vec(),
            (-8900i32).to_le_bytes().to_vec(),
            vec![75, 0, 0, 0, 0b111],
            vec![1, 0, 0, 0],
            vec![4, 3, 2, 1, 7],
            floats([4.0, 5.0, 6.0]),
            vec![3, 0, 0, 0],
            head(1),
            floats([0.0, 1.0, 0.0]),
            head(3),
            head(2),
            vec![4, 1],
        ];
        assert_eq!(trace.into_bytes(), expected.concat());
    }
}
