//! Grenades: the throw, the flight, and the blast.

use std::f32::consts::PI;
use std::iter;

use rapier3d::prelude::Vector;

use crate::combat::body_center;
use crate::config::Config;
use crate::level::Level;
use crate::state::{Grenade, Player, State};
use crate::trace::{Event, EventKind};
use crate::zone::eye;

/// Metres that a grenade keeps between itself and the level. It flies like a
/// point, but bounces and rests this far from the surface, so that rounding never
/// puts it inside.
const GAP: f32 = 0.05;
/// A grenade that a bounce leaves slower than this comes to rest, in metres per
/// second.
const REST_SPEED: f32 = 1.0;
/// A grenade that still bounces after this many bounces in one tick, wedged into
/// a corner, waits there for the next tick.
const MAX_BOUNCES: usize = 8;
/// Metres above the grenade from which its blast spreads, so that nothing low
/// and flat next to it is a shelter.
const BLAST_RISE: f32 = 0.3;

/// The velocity that takes a grenade from `from` through `target` on the lower of
/// the two arcs. Throws at 45 degrees towards a target out of reach, and straight
/// up if there is no direction to throw in.
fn launch_velocity(from: Vector, target: Vector, config: &Config) -> Vector {
    // In `f64`, where the squares of no two finite `f32` overflow.
    let [x, y, z] = [target.x - from.x, target.y - from.y, target.z - from.z].map(f64::from);
    let (speed, gravity) = (f64::from(config.grenade_speed), f64::from(config.gravity));
    let across = libm::sqrt(x * x + z * z);
    let square = speed * speed;
    let drop = gravity * across * across + 2.0 * y * square;
    let root = square * square - gravity * drop;
    // The slope of the lower arc is (square - sqrt(root)) / (gravity * across).
    // Times its conjugate, it subtracts nothing and only divides at the end.
    let (run, rise) = if root >= 0.0 {
        (across * (square + libm::sqrt(root)), drop)
    } else {
        (across, across)
    };
    let length = libm::sqrt(run * run + rise * rise);
    if length == 0.0 {
        return Vector::Y * config.grenade_speed;
    }
    let sideways = if across == 0.0 {
        0.0
    } else {
        speed * run / length / across
    };
    Vector::new(
        (x * sideways) as f32,
        (speed * rise / length) as f32,
        (z * sideways) as f32,
    )
}

/// The grenade that `thrower` throws at `target`, as it leaves the hand.
fn thrown(owner: u8, thrower: &Player, target: [f32; 3], config: &Config) -> Grenade {
    let eye = eye(thrower, config);
    Grenade {
        owner,
        pos: eye.into(),
        vel: launch_velocity(eye, target.into(), config).into(),
        fuse: config.grenade_fuse_ticks.into(),
        at_rest: false,
    }
}

/// Throws the player's grenade, if there is one. The dead and those whose last
/// grenade has not cooled down have none.
pub fn throw(thrower: usize, target: [f32; 3], state: &mut State, config: &Config) {
    if state.can_throw(thrower) {
        let grenade = thrown(thrower as u8, &state.players[thrower], target, config);
        state.grenades.push(grenade);
    }
}

/// Moves a grenade by one tick. Between bounces it follows its parabola exactly
/// from tick to tick, and the straight line in between.
fn fly(grenade: &mut Grenade, config: &Config, level: &Level) {
    if grenade.at_rest {
        return;
    }
    let (mut pos, mut vel) = (Vector::from(grenade.pos), Vector::from(grenade.vel));
    let fall = Vector::new(0.0, -config.gravity, 0.0);
    let mut left = config.dt;
    for _ in 0..MAX_BOUNCES {
        let mean = vel + fall * (left / 2.0);
        let Some((time, normal)) = level.cast_ball(pos, mean, GAP, left) else {
            pos += mean * left;
            vel += fall * left;
            break;
        };
        pos += mean * time;
        vel += fall * time;
        left -= time;
        // Mirrored, unless it already leaves the surface at the end of its fall.
        vel = (vel - normal * (2.0 * vel.dot(normal).min(0.0))) * config.grenade_bounce;
        let walkable = normal.y >= libm::cosf(config.max_slope_deg * (PI / 180.0));
        if walkable && vel.length() < REST_SPEED {
            vel = Vector::ZERO;
            grenade.at_rest = true;
            break;
        }
    }
    grenade.pos = pos.into();
    grenade.vel = vel.into();
}

/// Where a live grenade is after each tick that is left until its blast.
fn flight(mut grenade: Grenade, config: &Config, level: &Level) -> impl Iterator<Item = [f32; 3]> {
    iter::from_fn(move || {
        grenade.is_live().then(|| {
            fly(&mut grenade, config, level);
            grenade.fuse -= 1;
            grenade.pos
        })
    })
}

/// Where a grenade that `thrower` throws at `target` is after each tick up to
/// its blast.
pub fn path(
    thrower: &Player,
    target: [f32; 3],
    config: &Config,
    level: &Level,
) -> impl Iterator<Item = [f32; 3]> {
    // Whose it is does not change where it goes.
    flight(thrown(0, thrower, target, config), config, level)
}

/// The blast that a live grenade is going to make.
pub fn blast_of(grenade: &Grenade, config: &Config, level: &Level) -> Blast {
    let end = flight(*grenade, config, level).last();
    Blast::at(end.unwrap_or(grenade.pos), level)
}

/// A grenade going off.
pub struct Blast {
    pub pos: Vector,
    /// Whoever has a clear line from here is not sheltered.
    origin: Vector,
}

impl Blast {
    pub fn at(pos: [f32; 3], level: &Level) -> Blast {
        let pos = Vector::from(pos);
        // Under a low ceiling, half-way up to it.
        let rise = level
            .cast_ray(pos, Vector::Y, 2.0 * BLAST_RISE)
            .map_or(BLAST_RISE, |ceiling| ceiling / 2.0);
        Blast {
            pos,
            origin: pos + Vector::Y * rise,
        }
    }

    /// What it takes from a player whose feet are at `feet`, whatever health is
    /// left. The distance that counts is to the nearest point between feet and
    /// head.
    pub fn damage(&self, feet: Vector, config: &Config, level: &Level) -> u32 {
        let height = (self.pos.y - feet.y).clamp(0.0, config.player_height);
        let distance = self.pos.distance(feet + Vector::Y * height);
        let share = 1.0 - distance / config.grenade_radius;
        if share <= 0.0 {
            return 0;
        }
        let to_center = body_center(feet, config) - self.origin;
        if level.cast_ray(self.origin, to_center, 1.0).is_some() {
            return 0;
        }
        libm::roundf(config.grenade_damage as f32 * share) as u32
    }
}

/// Moves every grenade by one tick, counts its fuse down, and sets off those
/// whose fuse has run out. Forgets those whose owner may throw again.
pub fn advance(state: &mut State, events: &mut Vec<Event>, config: &Config, level: &Level) {
    let mut blasts = Vec::new();
    for grenade in &mut state.grenades {
        if grenade.is_live() {
            fly(grenade, config, level);
            if grenade.fuse == 1 {
                blasts.push((grenade.owner, Blast::at(grenade.pos, level)));
            }
        }
        grenade.fuse -= 1;
    }
    if !blasts.is_empty() {
        set_off(&blasts, &mut state.players, events, config, level);
    }
    let cooled_down = -i32::from(config.grenade_cooldown_ticks);
    state.grenades.retain(|grenade| grenade.fuse > cooled_down);
}

/// Applies the blasts of one tick, all at once: what they take from a player
/// adds up. If that kills, the frag is for the blast that took the most, or among
/// equals for the grenade thrown first, which is that of the lower player index
/// if they were thrown in the same slice.
fn set_off(
    blasts: &[(u8, Blast)],
    players: &mut [Player],
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) {
    // By blast, then by player.
    let damages: Vec<Vec<u32>> = blasts
        .iter()
        .map(|(_, blast)| {
            let damage = |player: &Player| {
                if player.is_alive() {
                    blast.damage(player.pos.into(), config, level)
                } else {
                    0
                }
            };
            players.iter().map(damage).collect()
        })
        .collect();

    let mut killers = vec![None; players.len()];
    for victim in 0..players.len() {
        let (mut total, mut most, mut hardest) = (0u32, 0, None);
        for (blast, damages) in damages.iter().enumerate() {
            total = total.saturating_add(damages[victim]);
            if damages[victim] > most {
                (most, hardest) = (damages[victim], Some(blast));
            }
        }
        let health = &mut players[victim].health;
        *health = health.saturating_sub(total);
        let Some(hardest) = hardest.filter(|_| *health == 0) else {
            continue;
        };
        killers[victim] = Some(hardest);
        let owner = usize::from(blasts[hardest].0);
        let frags = &mut players[owner].frags;
        *frags = frags.saturating_add(if owner == victim { -1 } else { 1 });
    }

    for (index, ((owner, blast), damages)) in blasts.iter().zip(&damages).enumerate() {
        let event = |kind| Event {
            owner: *owner,
            point: blast.pos.into(),
            kind,
        };
        events.push(event(EventKind::Blast));
        for (victim, damage) in damages.iter().enumerate() {
            if *damage > 0 {
                events.push(event(EventKind::BlastHit {
                    victim: victim as u8,
                    damage: *damage,
                    killed: killers[victim] == Some(index),
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::CONFIG;

    /// The direction of the throw as a slope, and whether it has the right speed.
    #[track_caller]
    fn slope(target: [f32; 3]) -> f32 {
        let config = Config::parse(CONFIG).unwrap();
        let vel = launch_velocity(Vector::ZERO, target.into(), &config);
        assert!((vel.length() - 18.0).abs() < 1e-4, "{vel}");
        let toward = vel.x * target[0] + vel.z * target[2];
        assert!(toward >= 0.0);
        vel.y / libm::sqrtf(vel.x * vel.x + vel.z * vel.z)
    }

    #[test]
    fn launch_takes_the_lower_arc() {
        // On level ground 18^2 * sin(2a) / 20 = 10 at a = 19.06 degrees.
        assert!((slope([6.0, 0.0, -8.0]) - 0.345_52).abs() < 1e-3);
        // 16.2 m is as far as it gets.
        assert!((slope([16.19, 0.0, 0.0]) - 1.0).abs() < 0.05);
    }

    #[test]
    fn launch_beyond_reach_is_at_45_degrees() {
        for target in [
            [17.0, 0.0, 0.0],
            [0.0, 20.0, 1.0],
            [f32::MAX, 0.0, f32::MIN],
        ] {
            assert!((slope(target) - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn launch_straight_up_and_down() {
        let config = Config::parse(CONFIG).unwrap();
        let launch = |y| launch_velocity(Vector::ZERO, Vector::Y * y, &config);
        assert_eq!(launch(3.0), Vector::Y * 18.0);
        assert_eq!(launch(-3.0), Vector::Y * -18.0);
        assert_eq!(launch(0.0), Vector::Y * 18.0);
        assert_eq!(launch(50.0), Vector::Y * 18.0);
    }
}
