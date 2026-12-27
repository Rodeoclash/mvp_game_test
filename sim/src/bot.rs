//! Bots: plans that follow from the world state alone, and for the adaptive ones
//! from what they remember, so that the same arguments always give the same plan.
//! Bots know everything that is in the state.

use std::f32::consts::PI;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::adaptive;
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
    /// Picks one of the others' ways to play in every slice, by how they have worked
    /// against whom. See [`crate::adaptive`].
    Adaptive = 5,
}

impl Style {
    pub const ALL: [Style; 6] = [
        Style::Camper,
        Style::Rusher,
        Style::Strafer,
        Style::Peeker,
        Style::Sieger,
        Style::Adaptive,
    ];

    /// The radius of its zone in metres, before the config's limits.
    fn zone_radius(self) -> f32 {
        match self {
            Style::Camper => 2.5,
            Style::Rusher => 0.5,
            Style::Strafer => 1.0,
            Style::Peeker | Style::Sieger | Style::Adaptive => 1.5,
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

/// A rusher stops running at an enemy in sight who is closer than this share of what
/// it can walk in a slice.
const RUSH_UNTIL: f32 = 0.85;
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
pub fn facing(offset: Vector) -> (i32, i32) {
    const CENTIDEGREES: f32 = 18000.0 / PI;
    let yaw = libm::atan2f(-offset.x, -offset.z) * CENTIDEGREES;
    let pitch = libm::atan2f(offset.y, flat(offset).length()) * CENTIDEGREES;
    let pitch = (pitch as i32).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end());
    (yaw as i32, pitch)
}

/// The same angle in -18000..18000.
pub fn wrap(centidegrees: i32) -> i32 {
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

/// A bot in front of the slice that it plans.
pub struct Bot<'a> {
    pub sim: &'a Sim,
    pub state: &'a State,
    pub index: usize,
    pub own: Player,
    pub ticks: usize,
    /// Which way it sidesteps: 1 for right, -1 for left.
    pub side: i8,
}

/// The enemy that a bot deals with.
pub struct Target<'a> {
    pub index: usize,
    pub player: &'a Player,
    /// Whether the bot does not see it.
    pub is_hidden: bool,
    pub distance: f32,
}

/// Plans a slice for the player at `index`, who has to exist. Without anyone to
/// fight, or dead, it does nothing. Returns the memory for the next slice as well.
pub fn plan(
    sim: &Sim,
    state: &State,
    index: usize,
    style: Style,
    memory: &[u8],
) -> (Plan, Vec<u8>) {
    // The other way in every slice, and not the same way for all bots.
    let turn = state.slice_index.wrapping_add(index as u32);
    let side = if turn.is_multiple_of(2) { -1 } else { 1 };
    let bot = Bot::new(sim, state, index, side);
    if style == Style::Adaptive {
        return adaptive::plan(&bot, memory);
    }
    let plan = bot.target().map(|target| bot.play(&target, style));
    (plan.unwrap_or_default(), Vec::new())
}

impl<'a> Bot<'a> {
    pub fn new(sim: &'a Sim, state: &'a State, index: usize, side: i8) -> Bot<'a> {
        Bot {
            sim,
            state,
            index,
            own: state.players[index],
            ticks: sim.config.ticks_per_slice.into(),
            side,
        }
    }

    pub fn sees(&self, viewer: &Player, point: Vector) -> bool {
        let eye = eye(viewer, &self.sim.config);
        self.sim.level.cast_ray(eye, point - eye, 1.0).is_none()
    }

    /// Whether `viewer` sees a body whose feet are at `feet`.
    pub fn is_seen_at(&self, feet: Vector, viewer: &Player) -> bool {
        self.sees(viewer, body_center(feet, &self.sim.config))
    }

    /// Whom to deal with: whoever is in sight comes first, then whoever is near.
    /// Nobody if the bot is dead.
    pub fn target(&self) -> Option<Target<'a>> {
        if !self.own.is_alive() {
            return None;
        }
        let enemies = self.state.players.iter().enumerate();
        enemies
            .filter(|(index, player)| *index != self.index && player.is_alive())
            .map(|(index, _)| self.target_at(index))
            .min_by(|a, b| {
                let by_distance = a.distance.total_cmp(&b.distance);
                a.is_hidden.cmp(&b.is_hidden).then(by_distance)
            })
    }

    /// The player at `index` as a target.
    pub fn target_at(&self, index: usize) -> Target<'a> {
        let player = &self.state.players[index];
        Target {
            index,
            player,
            is_hidden: !self.sees(&self.own, center(player, &self.sim.config)),
            distance: Vector::from(player.pos).distance(self.own.pos.into()),
        }
    }

    /// The plan of any style but the adaptive one.
    fn play(&self, target: &Target, style: Style) -> Plan {
        if let Some(plan) = self.flee(target.player) {
            return plan;
        }
        if style == Style::Sieger
            && let Some(plan) = self.throw(target)
        {
            return plan;
        }
        let plan = if target.is_hidden {
            self.approach(target.player, &self.way_to(target.player), style)
        } else {
            self.fight(target, style)
        };
        self.avoid_blasts(plan, target, style)
    }

    /// The `plan`, or one that stands if that walks into a blast. Where the bot stands
    /// it is safe, or it would have to flee.
    pub fn avoid_blasts(&self, plan: Plan, target: &Target, style: Style) -> Plan {
        let Sim { config, level, .. } = self.sim;
        let is_caught = |grenade: &Grenade| {
            let fuse = grenade.fuse as usize;
            if fuse > self.ticks {
                return false;
            }
            let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
            for frame in plan.frames.iter().take(fuse) {
                ghost.step(*frame);
            }
            let blast = grenade::blast_of(grenade, config, level);
            blast.damage(ghost.player.pos.into(), config, level) > 0
        };
        let mut live = self
            .state
            .grenades
            .iter()
            .filter(|grenade| grenade.is_live());
        if !live.any(is_caught) {
            plan
        } else if target.is_hidden {
            let path = self.way_to(target.player);
            self.hold(target.player, &path, style.zone_radius())
        } else {
            self.fight(target, Style::Camper)
        }
    }

    pub fn way_to(&self, enemy: &Player) -> Vec<Vector> {
        let own_pos = Vector::from(self.own.pos);
        self.sim.nav.path(own_pos, enemy.pos.into())
    }

    /// Metres that it can walk within `ticks`, if it walks in every one of them.
    pub fn range(&self, ticks: usize) -> f32 {
        let config = &self.sim.config;
        let burst = ticks.min(self.own.banked.into());
        burst as f32 * config.stride(true) + (ticks - burst) as f32 * config.stride(false)
    }

    /// A zone and the ticks it leaves.
    pub fn watch(&self, anchor: Vector, radius: f32) -> (Action, usize) {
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
        let cap = self.sim.config.next_turn_cap(viewer.banked);
        let cap = cap.min(i16::MAX.into()) as i32;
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

    /// Frames that walk along `path`, looking at `look_at`, or ahead without it, and
    /// where they lead if nobody else moves.
    pub fn walk(
        &self,
        path: &[Vector],
        ticks: usize,
        look_at: Option<Vector>,
    ) -> (Vec<Frame>, Player) {
        let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
        let mut reached = 0;
        let ahead = |reached: usize, by: usize| path[(reached + by).min(path.len() - 1)];
        let frames = (0..ticks)
            .map(|_| {
                let start = ghost.player;
                let mut own = start;
                let pos = Vector::from(own.pos);
                let distance = |point: Vector| flat(point - pos).length();
                while reached + 1 < path.len()
                    && distance(path[reached + 1]) <= distance(path[reached])
                {
                    reached += 1;
                }
                let look_at = look_at.unwrap_or_else(|| {
                    ahead(reached, LOOK_AHEAD) + Vector::Y * self.sim.config.eye_height
                });
                let turn = self.turn(&mut own, look_at);
                // The keys lead a little off the way and cut its corners. Next to a
                // drop it takes a smaller step or waits until it has turned farther.
                for by in [WALK_AHEAD, 1] {
                    let way = flat(ahead(reached, by) - pos);
                    if way.length() < ARRIVED {
                        break;
                    }
                    let (forward, strafe) = keys(own.yaw, way);
                    let frame = Frame {
                        forward,
                        strafe,
                        ..turn
                    };
                    ghost.step(frame);
                    if ghost.player.grounded || !start.grounded {
                        return frame;
                    }
                    ghost.player = start;
                }
                ghost.step(turn);
                turn
            })
            .collect();
        (frames, ghost.player)
    }

    /// The last point of `path` where `viewer` sees a body's centre.
    pub fn last_seen(&self, viewer: &Player, path: &[Vector]) -> Option<Vector> {
        let own_center = center(viewer, &self.sim.config);
        path.iter()
            .rev()
            .map(|point| body_center(*point, &self.sim.config))
            .find(|point| point.distance(own_center) > NEAREST_WATCHED && self.sees(viewer, *point))
    }

    /// Runs from the grenades that are going to go off nearby, if there are any.
    pub fn flee(&self, enemy: &Player) -> Option<Plan> {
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
        for point in nav.reachable(own_pos, self.range(time)) {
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
            frames: self.walk(&path, ticks, None).0,
        })
    }

    /// Throws a grenade that is going to hurt an enemy who neither sees this bot nor
    /// is seen by it, if it can.
    pub fn throw(&self, target: &Target) -> Option<Plan> {
        let target = self.throw_at(target.player, target.is_hidden)?;
        Some(Plan {
            action: Action::Throw(target.into()),
            frames: Vec::new(),
        })
    }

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
        // No throw gets farther, but for the last few bounces: at 45 degrees on
        // level ground, and less than the drop farther from above.
        let drop = (-direction.y).max(0.0);
        let range = config.grenade_speed * config.grenade_speed / config.gravity + drop;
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

    /// Against an enemy out of sight: walks along `path`, which leads to it, and
    /// watches the last place in view on the way. A camper only watches.
    pub fn approach(&self, enemy: &Player, path: &[Vector], style: Style) -> Plan {
        if style == Style::Camper {
            return self.hold(enemy, path, style.zone_radius());
        }
        let enemy_center = center(enemy, &self.sim.config);
        let radius = style.zone_radius();

        // The size of the zone decides how far it gets, and that what it sees.
        let (_, ticks) = self.watch(enemy_center, radius);
        let (frames, end) = self.walk(path, ticks, None);
        let anchor = self.last_seen(&end, path).unwrap_or(enemy_center);
        let (action, _) = self.watch(anchor, radius);
        Plan { action, frames }
    }

    /// Stands and watches the last place in view on the way to an enemy.
    pub fn hold(&self, enemy: &Player, path: &[Vector], radius: f32) -> Plan {
        let anchor = self
            .last_seen(&self.own, path)
            .unwrap_or_else(|| center(enemy, &self.sim.config));
        let (action, ticks) = self.watch(anchor, radius);
        // Half a slice is enough to face anything at the usual turn rate.
        let ticks = ticks.min(self.ticks / 2);
        Plan {
            action,
            frames: self.walk(&[self.own.pos.into()], ticks, Some(anchor)).0,
        }
    }

    /// Against an enemy in sight: faces it, watches it, and walks as the style
    /// demands.
    pub fn fight(&self, enemy: &Target, style: Style) -> Plan {
        let distance = enemy.distance;
        let target = center(enemy.player, &self.sim.config);
        let (action, ticks) = self.watch(target, style.zone_radius());
        let side = self.side;
        let (walking_ticks, forward, strafe) = match style {
            Style::Camper => (0, 0, 0),
            Style::Rusher if distance > self.range(self.ticks) * RUSH_UNTIL => (ticks, 1, 0),
            Style::Rusher | Style::Strafer => (ticks, 0, side),
            Style::Peeker | Style::Sieger | Style::Adaptive => {
                (ticks / 2, i8::from(distance > PEEK_WITHIN), side)
            }
        };

        // Neither straight ahead nor aside is the way to another floor or up a ramp.
        let climb = (enemy.player.pos[1] - self.own.pos[1]).abs();
        if style == Style::Rusher && climb > self.sim.config.step_height {
            let (frames, _) = self.walk(&self.way_to(enemy.player), ticks, Some(target));
            return Plan { action, frames };
        }

        let mut own = self.own;
        let mut frames = Vec::new();
        for tick in 0..ticks {
            let mut frame = self.turn(&mut own, target);
            if tick < walking_ticks {
                (frame.forward, frame.strafe) = (forward, strafe);
            } else if frame == Frame::default() {
                break;
            }
            let is_burst = frame.spend(&mut own.banked);
            let step = wish_direction(own.yaw, frame) * self.sim.config.stride(is_burst);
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
