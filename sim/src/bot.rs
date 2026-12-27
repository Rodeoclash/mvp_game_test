//! Bots: plans that follow from the world state alone, so that the same state
//! always gives the same plan. Bots know everything that is in the state.

use std::f32::consts::PI;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::angle::PITCH_RANGE;
use crate::combat::{body_center, center};
use crate::error::SimError;
use crate::grenade::{self, Blast};
use crate::movement::wish_direction;
use crate::plan::{Action, Frame, Plan, Zone};
use crate::resolve::Ghost;
use crate::state::{Grenade, Player, State};
use crate::zone::eye;

/// How a bot plays. The discriminants are the numbers used across the WASM
/// boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Style {
    /// Never walks, and watches a large zone.
    Camper = 0,
    /// Runs at the enemy all the time, with a small zone.
    Rusher = 1,
    /// Walks sideways all the time while it faces the enemy.
    Strafer = 2,
    /// Walks for the first half, then stands and shoots.
    Peeker = 3,
    /// Throws a grenade at an enemy who does not see it whenever it can, and is a
    /// peeker otherwise.
    Sieger = 4,
}

impl Style {
    pub const ALL: [Style; 5] = [
        Style::Camper,
        Style::Rusher,
        Style::Strafer,
        Style::Peeker,
        Style::Sieger,
    ];

    /// The radius of its zone in metres, before the config's limits.
    fn zone_radius(self) -> f32 {
        match self {
            Style::Camper => 2.5,
            Style::Rusher => 0.5,
            Style::Strafer => 1.0,
            Style::Peeker | Style::Sieger => 1.5,
        }
    }
}

impl TryFrom<u32> for Style {
    type Error = SimError;

    fn try_from(number: u32) -> Result<Style, SimError> {
        Style::ALL
            .into_iter()
            .find(|style| *style as u32 == number)
            .ok_or(SimError::BadBotStyle)
    }
}

/// A rusher stops running at an enemy in sight who is this close, in metres.
const RUSH_UNTIL: f32 = 6.0;
/// A peeker also walks towards an enemy in sight who is farther away than this.
const PEEK_WITHIN: f32 = 12.0;
/// Bots run from grenades that go off this close beyond their blast radius.
const DANGER_MARGIN: f32 = 1.0;
/// Nobody watches a place closer than this.
const NEAREST_WATCHED: f32 = 1.5;
/// Closer to a place than this, a bot has arrived.
const ARRIVED: f32 = 0.2;
/// Closer to where it looks than this, seen from above, a bot does not turn.
const TOO_CLOSE_TO_TURN: f32 = 0.5;
/// How many points of a path to walk and to look ahead.
const WALK_AHEAD: usize = 2;
const LOOK_AHEAD: usize = 6;
/// Share of a grenade's full damage that makes it worth a throw.
const WORTHWHILE: f32 = 0.4;
/// Where a sieger considers throwing at an enemy: how much of the way there, in a
/// straight line, and how high above the ground. A grenade rolls on after it lands,
/// and the high ones go over walls.
const THROW_AIMS: [(f32, f32); 10] = [
    (1.2, 0.0),
    (1.1, 0.0),
    (1.0, 0.0),
    (0.9, 0.0),
    (0.8, 0.0),
    (0.7, 0.0),
    (0.6, 0.0),
    (0.5, 0.0),
    (0.5, 3.5),
    (0.3, 3.5),
];
/// It also considers every second point of the way, the last ones first.
const THROWS_ALONG_THE_WAY: usize = 10;

fn flat(vector: Vector) -> Vector {
    Vector::new(vector.x, 0.0, vector.z)
}

/// Yaw and pitch in centidegrees that look along `offset`.
fn facing(offset: Vector) -> (i32, i32) {
    const CENTIDEGREES: f32 = 18000.0 / PI;
    let yaw = libm::atan2f(-offset.x, -offset.z) * CENTIDEGREES;
    let pitch = libm::atan2f(offset.y, flat(offset).length()) * CENTIDEGREES;
    let pitch = (pitch as i32).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    (yaw as i32, pitch)
}

/// The same angle in -18000..18000.
fn wrap(centidegrees: i32) -> i32 {
    (centidegrees + 18000).rem_euclid(36000) - 18000
}

/// The keys that walk most nearly along `direction` while looking along `yaw`,
/// as forward and strafe.
fn keys(yaw: i32, direction: Vector) -> (i8, i8) {
    let left = wrap(facing(direction).0 - yaw);
    match (left + 2250).div_euclid(4500) {
        0 => (1, 0),
        1 => (1, -1),
        2 => (0, -1),
        3 => (-1, -1),
        -1 => (1, 1),
        -2 => (0, 1),
        -3 => (-1, 1),
        _ => (-1, 0),
    }
}

struct Bot<'a> {
    sim: &'a Sim,
    state: &'a State,
    index: usize,
    own: Player,
    ticks: usize,
}

/// Plans a slice for the player at `index`, who has to exist. Without anyone to
/// fight, or dead, it does nothing.
pub fn plan(sim: &Sim, state: &State, index: usize, style: Style) -> Plan {
    let bot = Bot {
        sim,
        state,
        index,
        own: state.players[index],
        ticks: sim.config.ticks_per_slice.into(),
    };
    if !bot.own.is_alive() {
        return Plan::default();
    }
    // Whoever is in sight comes first, then whoever is near.
    let enemy = state
        .players
        .iter()
        .enumerate()
        .filter(|(other, player)| *other != index && player.is_alive())
        .map(|(_, player)| {
            let is_hidden = !bot.sees(&bot.own, center(player, &sim.config));
            let distance = Vector::from(player.pos).distance(bot.own.pos.into());
            (is_hidden, distance, player)
        })
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let Some((is_hidden, distance, enemy)) = enemy else {
        return Plan::default();
    };
    if let Some(plan) = bot.flee(enemy) {
        return plan;
    }
    if style == Style::Sieger
        && let Some(target) = bot.throw_at(enemy, is_hidden)
    {
        return Plan {
            action: Action::Throw(target.into()),
            frames: Vec::new(),
        };
    }
    if is_hidden {
        bot.approach(enemy, style)
    } else {
        bot.fight(enemy, distance, style)
    }
}

impl Bot<'_> {
    fn sees(&self, viewer: &Player, point: Vector) -> bool {
        let eye = eye(viewer, &self.sim.config);
        self.sim.level.cast_ray(eye, point - eye, 1.0).is_none()
    }

    /// Metres walked in a tick.
    fn stride(&self) -> f32 {
        self.sim.config.move_speed * self.sim.config.dt
    }

    /// A zone and the ticks it leaves.
    fn watch(&self, anchor: Vector, radius: f32) -> (Action, usize) {
        let config = &self.sim.config;
        let radius = radius.clamp(config.zone_min_radius, config.zone_max_radius);
        let reserved = config
            .zone_reserved_ticks(radius)
            .expect("the radius is within the limits");
        let anchor = anchor.into();
        let zone = Zone { anchor, radius };
        (Action::Watch(zone), self.ticks - usize::from(reserved))
    }

    /// Turns `viewer` towards `point` as far as one tick allows. The frame holds
    /// that turn and nothing else.
    fn turn(&self, viewer: &mut Player, point: Vector) -> Frame {
        let offset = point - eye(viewer, &self.sim.config);
        let (yaw, pitch) = facing(offset);
        let cap = self.sim.config.turn_cap.min(i16::MAX.into()) as i32;
        let yaw_delta = if flat(offset).length() < TOO_CLOSE_TO_TURN {
            0
        } else {
            wrap(yaw - viewer.yaw).clamp(-cap, cap)
        };
        // Both share the cap.
        let room = (cap * cap - yaw_delta * yaw_delta).isqrt();
        let pitch_delta = (pitch - viewer.pitch).clamp(-room, room);
        viewer.turn(yaw_delta, pitch_delta);
        Frame {
            yaw_delta: yaw_delta as i16,
            pitch_delta: pitch_delta as i16,
            ..Frame::default()
        }
    }

    /// Frames that walk along `path`, looking at `look_at`, or ahead without it.
    fn walk(&self, path: &[Vector], ticks: usize, look_at: Option<Vector>) -> Vec<Frame> {
        let mut own = self.own;
        let mut reached = 0;
        let ahead = |reached: usize, by: usize| path[(reached + by).min(path.len() - 1)];
        (0..ticks)
            .map(|_| {
                let pos = Vector::from(own.pos);
                let distance = |point: Vector| flat(point - pos).length();
                while reached + 1 < path.len()
                    && distance(path[reached + 1]) <= distance(path[reached])
                {
                    reached += 1;
                }
                let look_at = look_at.unwrap_or_else(|| {
                    let ahead = ahead(reached, LOOK_AHEAD);
                    Vector::new(ahead.x, eye(&own, &self.sim.config).y, ahead.z)
                });
                let mut frame = self.turn(&mut own, look_at);
                let way = flat(ahead(reached, WALK_AHEAD) - pos);
                if way.length() >= ARRIVED {
                    (frame.forward, frame.strafe) = keys(own.yaw, way);
                    own.pos = (pos + way.normalize_or_zero() * self.stride()).into();
                }
                frame
            })
            .collect()
    }

    /// The last point of `path` where `viewer` sees a body's centre.
    fn last_seen(&self, viewer: &Player, path: &[Vector]) -> Option<Vector> {
        let own_center = center(viewer, &self.sim.config);
        path.iter()
            .rev()
            .map(|point| body_center(*point, &self.sim.config))
            .find(|point| point.distance(own_center) > NEAREST_WATCHED && self.sees(viewer, *point))
    }

    /// Runs from the grenades that are going to go off nearby, if there are any.
    fn flee(&self, enemy: &Player) -> Option<Plan> {
        let Sim {
            config, level, nav, ..
        } = self.sim;
        let own_center = center(&self.own, config);
        let threat = |grenade: &Grenade| {
            let blast = grenade::blast_of(grenade, config, level);
            let reach = config.grenade_radius + DANGER_MARGIN;
            (blast.pos.distance(own_center) < reach).then_some((grenade.fuse, blast))
        };
        let live = self
            .state
            .grenades
            .iter()
            .filter(|grenade| grenade.is_live());
        let threats: Vec<(i32, Blast)> = live.filter_map(threat).collect();
        let first = threats.iter().map(|(fuse, _)| *fuse).min()?;

        // As far from all of them as there is time for. Shelter is worth as much
        // as being out of reach.
        let time = (first as usize).min(self.ticks);
        let own_pos = Vector::from(self.own.pos);
        let (mut shelter, mut best) = (own_pos, f32::NEG_INFINITY);
        for point in nav.reachable(own_pos, time as f32 * self.stride()) {
            let safety = |(_, blast): &(i32, Blast)| {
                let is_safe = blast.damage(point, config, level) == 0;
                blast.pos.distance(point) + if is_safe { config.grenade_radius } else { 0.0 }
            };
            let safety = threats.iter().map(safety).fold(f32::INFINITY, f32::min);
            if safety > best {
                (shelter, best) = (point, safety);
            }
        }
        let (action, ticks) = self.watch(center(enemy, config), config.zone_min_radius);
        let path = nav.path(own_pos, shelter);
        Some(Plan {
            action,
            frames: self.walk(&path, ticks, None),
        })
    }

    /// Where to throw a grenade so that it hurts an enemy who neither sees this
    /// bot nor is seen by it, if it can.
    fn throw_at(&self, enemy: &Player, is_hidden: bool) -> Option<Vector> {
        let Sim {
            config, level, nav, ..
        } = self.sim;
        if !is_hidden
            || self.sees(enemy, center(&self.own, config))
            || !self.state.can_throw(self.index)
        {
            return None;
        }
        let (own_feet, enemy_feet) = (Vector::from(self.own.pos), Vector::from(enemy.pos));
        let direction = enemy_feet - own_feet;
        // No throw on level ground gets farther, but for the last few bounces.
        let range = config.grenade_speed * config.grenade_speed / config.gravity;
        if flat(direction).length() > range + config.grenade_radius {
            return None;
        }
        let aims = THROW_AIMS
            .into_iter()
            .map(|(share, height)| own_feet + direction * share + Vector::Y * height);
        let path = nav.path(own_feet, enemy_feet);
        let way = path.iter().rev().step_by(2).take(THROWS_ALONG_THE_WAY);

        let least = config.grenade_damage as f32 * WORTHWHILE;
        let mut best = None;
        let mut best_gain = 0.0;
        for target in aims.chain(way.copied()) {
            let Some(end) = grenade::path(&self.own, target.into(), config, level).last() else {
                continue;
            };
            let blast = Blast::at(end, level);
            let gain = blast.damage(enemy_feet, config, level) as f32
                - blast.damage(own_feet, config, level) as f32;
            if gain >= least && gain > best_gain {
                (best, best_gain) = (Some(target), gain);
            }
        }
        best
    }

    /// Against an enemy out of sight: walks towards it and watches the last place
    /// in view on the way to it. A camper only watches.
    fn approach(&self, enemy: &Player, style: Style) -> Plan {
        let own_pos = Vector::from(self.own.pos);
        let path = self.sim.nav.path(own_pos, enemy.pos.into());
        let enemy_center = center(enemy, &self.sim.config);
        let radius = style.zone_radius();
        if style == Style::Camper {
            let anchor = self.last_seen(&self.own, &path).unwrap_or(enemy_center);
            let (action, ticks) = self.watch(anchor, radius);
            // Half a slice is enough to face anything at the usual turn rate.
            let ticks = ticks.min(self.ticks / 2);
            return Plan {
                action,
                frames: self.walk(&[own_pos], ticks, Some(anchor)),
            };
        }

        // The size of the zone decides how far it gets, and that what it sees.
        let (_, ticks) = self.watch(enemy_center, radius);
        let frames = self.walk(&path, ticks, None);
        let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
        for frame in &frames {
            ghost.step(*frame);
        }
        let anchor = self.last_seen(&ghost.player, &path).unwrap_or(enemy_center);
        let (action, _) = self.watch(anchor, radius);
        Plan { action, frames }
    }

    /// Against an enemy in sight: faces it, watches it, and walks as the style
    /// demands.
    fn fight(&self, enemy: &Player, distance: f32, style: Style) -> Plan {
        let target = center(enemy, &self.sim.config);
        let (action, ticks) = self.watch(target, style.zone_radius());
        // The other way in every slice, and not the same way for all bots.
        let turn = self.state.slice_index.wrapping_add(self.index as u32);
        let side = if turn.is_multiple_of(2) { -1 } else { 1 };
        let (walking_ticks, forward, strafe) = match style {
            Style::Camper => (0, 0, 0),
            Style::Rusher if distance > RUSH_UNTIL => (ticks, 1, 0),
            Style::Rusher | Style::Strafer => (ticks, 0, side),
            Style::Peeker | Style::Sieger => (ticks / 2, i8::from(distance > PEEK_WITHIN), side),
        };

        let mut own = self.own;
        let mut frames = Vec::new();
        for tick in 0..ticks {
            let mut frame = self.turn(&mut own, target);
            if tick < walking_ticks {
                (frame.forward, frame.strafe) = (forward, strafe);
            } else if frame == Frame::default() {
                break;
            }
            let step = wish_direction(own.yaw, frame) * self.stride();
            own.pos = (Vector::from(own.pos) + step).into();
            frames.push(frame);
        }
        Plan { action, frames }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_walk_along_the_direction() {
        for yaw in [0, 4500, 13000, 31500] {
            for eighth in 0..8 {
                let angle = eighth as f32 * PI / 4.0;
                let direction = Vector::new(libm::sinf(angle), 0.0, libm::cosf(angle));
                let (forward, strafe) = keys(yaw, direction);
                let frame = Frame {
                    forward,
                    strafe,
                    ..Frame::default()
                };
                // Within half an eighth of a turn, and a little for rounding.
                let along = wish_direction(yaw, frame).dot(direction);
                assert!(along > 0.92, "{yaw} {direction} {frame:?}");
            }
        }
    }
}
