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
use crate::plan::{Frame, Plan, Zone};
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
    /// A peeker that also throws a grenade at an enemy who does not see it whenever it
    /// can.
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
/// Share of a step that has to lead along the way for a bot to take it.
const LEAST_PROGRESS: f32 = 0.3;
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

/// A bot in front of the slice that it plans.
#[derive(Clone, Copy)]
pub struct Bot<'a> {
    pub sim: &'a Sim,
    pub state: &'a State,
    pub index: usize,
    pub own: Player,
    pub ticks: usize,
    /// Which way it sidesteps: 1 for right, -1 for left.
    pub side: i8,
    /// Ticks that a throw reserves, if it is going to make one.
    reserved: usize,
}

/// A throw as the slice begins.
pub struct Throw {
    /// Turns away and throws, then turns back.
    frames: [Frame; 2],
    blast: Blast,
}

impl Throw {
    /// The same plan with the throw at its beginning.
    pub fn before(self, plan: Plan) -> Plan {
        let Plan { zone, frames } = plan;
        // Without a turn, the second one would take a tick.
        let throw = self.frames.into_iter().filter(|frame| !frame.is_idle());
        Plan {
            zone,
            frames: throw.chain(frames).collect(),
        }
    }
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
            reserved: 0,
        }
    }

    /// The same bot, with the ticks left that `throw` leaves it.
    pub fn throwing(&self, throw: Option<&Throw>) -> Bot<'a> {
        let reserved = throw.map_or(0, |_| self.sim.config.grenade_reserved_ticks());
        Bot {
            reserved: reserved.into(),
            ..*self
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
        let is_unnoticed = target.is_hidden && !self.is_seen_at(self.own.pos.into(), target.player);
        let throw = (style == Style::Sieger && is_unnoticed)
            .then(|| self.throw(target.player))
            .flatten();
        let bot = self.throwing(throw.as_ref());
        let plan = if target.is_hidden {
            bot.approach(target.player, &bot.way_to(target.player), style)
        } else {
            bot.fight(target, style)
        };
        let plan = bot.avoid_blasts(plan, target, style, throw.as_ref());
        match throw {
            Some(throw) => throw.before(plan),
            None => plan,
        }
    }

    /// The `plan`, or one that stands if that walks into a blast, or to where its own
    /// `throw` is going to go off in the next slice. Where the bot stands it is safe, or
    /// it would have to flee.
    pub fn avoid_blasts(
        &self,
        plan: Plan,
        target: &Target,
        style: Style,
        throw: Option<&Throw>,
    ) -> Plan {
        let Sim { config, level, .. } = self.sim;
        let is_hurt_after = |ticks: usize, blast: &Blast| {
            let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
            ghost.play(&plan.frames, ticks);
            blast.damage(ghost.player.pos.into(), config, level) > 0
        };
        let is_caught = |grenade: &Grenade| {
            let fuse = grenade.fuse as usize;
            fuse <= self.ticks && is_hurt_after(fuse, &grenade::blast_of(grenade, config, level))
        };
        let mut live = self
            .state
            .grenades
            .iter()
            .filter(|grenade| grenade.is_live());
        let is_own = |throw: &Throw| is_hurt_after(self.ticks, &throw.blast);
        if !live.any(is_caught) && !throw.is_some_and(is_own) {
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
    pub fn watch(&self, anchor: Vector, radius: f32) -> (Zone, usize) {
        let config = &self.sim.config;
        let radius = radius.clamp(config.zone_min_radius, config.zone_max_radius);
        let reserved = config
            .zone_reserved_ticks(radius)
            .expect("the radius is within the limits");
        let anchor = anchor.into();
        let reserved = usize::from(reserved) + self.reserved;
        (Zone { anchor, radius }, self.ticks.saturating_sub(reserved))
    }

    /// Turns `viewer` towards `point`: all the way if it stands on the ground, or as
    /// far as one tick allows. The frame holds that turn and nothing else.
    fn turn(&self, viewer: &mut Player, point: Vector, stands: bool) -> Frame {
        let config = &self.sim.config;
        let offset = point - eye(viewer, config);
        if offset.length() < TOO_CLOSE_TO_TURN {
            return Frame::default();
        }
        let cap = match (stands, viewer.grounded) {
            (true, true) => i64::MAX,
            (true, false) => config.next_turn_cap(0),
            (false, _) => config.next_turn_cap(viewer.banked),
        };
        // No turn is longer, but the square still fits.
        let cap = cap.min(i16::MAX.into()) as i32;
        let (yaw, pitch) = facing(offset);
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
    /// where they lead if nobody else moves. It faces that way before the first step
    /// and again when it has arrived.
    pub fn walk(
        &self,
        path: &[Vector],
        ticks: usize,
        look_at: Option<Vector>,
    ) -> (Vec<Frame>, Player) {
        let mut ghost = Ghost::new(self.sim, &self.state.players, self.index);
        let mut frames = Vec::with_capacity(ticks + 2);
        let mut reached = 0;
        let ahead = |reached: usize, by: usize| path[(reached + by).min(path.len() - 1)];
        for tick in 0..ticks {
            let pos = Vector::from(ghost.player.pos);
            let distance = |point: Vector| flat(point - pos).length();
            while reached + 1 < path.len() && distance(path[reached + 1]) <= distance(path[reached])
            {
                reached += 1;
            }
            let look_at = look_at.unwrap_or_else(|| {
                ahead(reached, LOOK_AHEAD) + Vector::Y * self.sim.config.eye_height
            });
            let has_arrived = distance(ahead(reached, WALK_AHEAD)) < ARRIVED;
            if has_arrived || tick == 0 {
                let turn = self.turn(&mut ghost.player.clone(), look_at, true);
                if !turn.is_idle() {
                    frames.push(turn);
                    ghost.turn(&[turn]);
                }
            }
            if has_arrived && ghost.player.grounded {
                return (frames, ghost.player);
            }

            let start = ghost.player;
            let mut own = start;
            // In the air, the turn of this tick is made already.
            let turn = if tick == 0 || has_arrived {
                Frame::default()
            } else {
                self.turn(&mut own, look_at, false)
            };
            // The keys lead a little off the way and cut its corners. If that ends at a
            // wall or over a drop, those next to them may not, or a smaller step.
            let mut taken = Frame::default();
            let tries = [WALK_AHEAD, 1]
                .into_iter()
                .flat_map(|by| [0, 4500, -4500].map(|aside| (by, aside)));
            for (by, aside) in tries {
                let way = flat(ahead(reached, by) - pos);
                if way.length() < ARRIVED {
                    break;
                }
                let (forward, strafe) = keys(own.yaw + aside, way);
                let frame = Frame {
                    forward,
                    strafe,
                    ..turn
                };
                ghost.step(frame);
                let progress = (Vector::from(ghost.player.pos) - pos).dot(way.normalize());
                let is_safe = ghost.player.grounded || !start.grounded;
                if is_safe && progress > LEAST_PROGRESS * self.sim.config.stride(false) {
                    taken = frame;
                    break;
                }
                ghost.player = start;
            }
            if taken.is_idle() {
                // It stands, so it turns without taking the tick.
                if !turn.is_idle() {
                    frames.push(turn);
                    ghost.turn(&[turn]);
                }
                ghost.step(taken);
            }
            frames.push(taken);
        }
        (frames, ghost.player)
    }

    /// Adds a turn towards `point` to the end of `frames`, which lead to `end`, if
    /// the slice has time left after them.
    fn face(&self, frames: &mut Vec<Frame>, ticks: usize, mut end: Player, point: Vector) {
        let turn = self.turn(&mut end, point, true);
        if ticks < self.ticks && !turn.is_idle() {
            frames.push(turn);
        }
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
        let (zone, ticks) = self.watch(center(enemy, config), config.zone_min_radius);
        let path = nav.path(own_pos, shelter);
        Some(Plan {
            zone: Some(zone),
            frames: self.walk(&path, ticks, None).0,
        })
    }

    /// A throw as the slice begins that is going to hurt an enemy who stays where it
    /// is, if there is one.
    pub fn throw(&self, enemy: &Player) -> Option<Throw> {
        let Sim {
            config, level, nav, ..
        } = self.sim;
        // In the air it could not turn far enough to aim.
        if !self.own.grounded || !self.state.can_throw(self.index) {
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
            let (thrower, power) = self.aim_throw(target);
            let Some(end) = grenade::path(&thrower, power, config, level).last() else {
                continue;
            };
            let blast = Blast::at(end, level);
            let gain = blast.damage(enemy_feet, config, level) as f32
                - blast.damage(own_feet, config, level) as f32;
            if gain >= least && gain > best_gain {
                (best, best_gain) = (Some((thrower, power, blast)), gain);
            }
        }
        let (thrower, power, blast) = best?;
        let yaw = wrap(thrower.yaw - self.own.yaw) as i16;
        let pitch = (thrower.pitch - self.own.pitch) as i16;
        let turn = |yaw_delta, pitch_delta, power| Frame {
            yaw_delta,
            pitch_delta,
            power,
            ..Frame::default()
        };
        Some(Throw {
            frames: [turn(yaw, pitch, power), turn(-yaw, -pitch, 0)],
            blast,
        })
    }

    /// The bot as it looks to throw at `target` with the least speed that gets there,
    /// and the power for it. That is half-way between straight up and the target, so
    /// the grenade comes down steeply and does not roll far. What takes more than full
    /// power gets full power at 45 degrees.
    fn aim_throw(&self, target: Vector) -> (Player, u8) {
        let config = &self.sim.config;
        let offset = target - eye(&self.own, config);
        // The square of the least speed is the gravity times this.
        let climb = (offset.length() + offset.y).max(0.0);
        let share = libm::sqrtf(config.gravity * climb) / config.grenade_speed;
        let (yaw, elevation) = facing(offset);
        let pitch = if share > 1.0 {
            4500
        } else {
            (9000 + elevation) / 2
        };
        let thrower = Player {
            yaw: yaw.rem_euclid(36000),
            pitch: pitch.clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end()),
            ..self.own
        };
        (thrower, libm::roundf(share * 100.0).clamp(1.0, 100.0) as u8)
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
        let (mut frames, end) = self.walk(path, ticks, None);
        let anchor = self.last_seen(&end, path).unwrap_or(enemy_center);
        self.face(&mut frames, ticks, end, anchor);
        let (zone, _) = self.watch(anchor, radius);
        let zone = Some(zone);
        Plan { zone, frames }
    }

    /// Stands and watches the last place in view on the way to an enemy.
    pub fn hold(&self, enemy: &Player, path: &[Vector], radius: f32) -> Plan {
        let anchor = self
            .last_seen(&self.own, path)
            .unwrap_or_else(|| center(enemy, &self.sim.config));
        let (zone, ticks) = self.watch(anchor, radius);
        let (mut frames, end) = self.walk(&[self.own.pos.into()], ticks, Some(anchor));
        if ticks == 0 {
            self.face(&mut frames, ticks, end, anchor);
        }
        let zone = Some(zone);
        Plan { zone, frames }
    }

    /// Against an enemy in sight: faces it, watches it, and walks as the style
    /// demands.
    pub fn fight(&self, enemy: &Target, style: Style) -> Plan {
        let distance = enemy.distance;
        let target = center(enemy.player, &self.sim.config);
        let (zone, ticks) = self.watch(target, style.zone_radius());
        let zone = Some(zone);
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
            return Plan { zone, frames };
        }

        let mut own = self.own;
        let mut frames = Vec::with_capacity(ticks + 2);
        // Without any ticks it can still turn.
        for tick in 0..ticks.max(1) {
            let walks = tick < walking_ticks;
            if tick == 0 || !walks {
                let turn = self.turn(&mut own, target, true);
                if !turn.is_idle() {
                    frames.push(turn);
                }
            }
            if !walks && (own.grounded || ticks == 0) {
                break;
            }
            let mut frame = Frame::default();
            if walks {
                // In the air, the turn of the first tick is made already.
                if tick > 0 {
                    frame = self.turn(&mut own, target, false);
                }
                (frame.forward, frame.strafe) = (forward, strafe);
            }
            let is_burst = frame.spend(&mut own.banked);
            let step = wish_direction(own.yaw, frame) * self.sim.config.stride(is_burst);
            own.pos = (Vector::from(own.pos) + step).into();
            frames.push(frame);
        }
        Plan { zone, frames }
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
