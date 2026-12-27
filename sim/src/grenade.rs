//! Grenades: the throw, the flight, and the blast. How they bounce and roll is in
//! [`crate::physics`].

use std::f32::consts::PI;
use std::iter;

use rapier3d::prelude::Vector;

use crate::combat::body_center;
use crate::config::Config;
use crate::level::Level;
use crate::physics::{self, Ball};
use crate::state::{Grenade, Player, State};
use crate::trace::{Event, EventKind};
use crate::zone::eye;

/// A grenade that touches a walkable surface comes to rest when it is slower than
/// this, in metres per second, and its own surface turns slower than this, too.
const REST_SPEED: f32 = 0.3;
/// Metres above the grenade from which its blast spreads, so that nothing low
/// and flat next to it is a shelter.
const BLAST_RISE: f32 = 0.3;

/// The velocity that takes a grenade from `from` to `target` with the least speed
/// that gets there. Its direction is half-way between straight up and the
/// target, so it comes down steeply and slowly and does not roll far. A target
/// that takes more than `grenade_speed` gets a throw at that speed, at 45 degrees
/// towards it, or straight up if it is right above.
fn launch_velocity(from: Vector, target: Vector, config: &Config) -> Vector {
    // In `f64`, where the squares of no two finite `f32` overflow.
    let [x, y, z] = [target.x - from.x, target.y - from.y, target.z - from.z].map(f64::from);
    let (most, gravity) = (f64::from(config.grenade_speed), f64::from(config.gravity));
    let across = libm::sqrt(x * x + z * z);
    let distance = libm::sqrt(across * across + y * y);
    // The distance plus the height of the target. Below the eye, the plain sum
    // would lose its digits.
    let climb = if y < 0.0 {
        across * across / (distance - y)
    } else {
        distance + y
    };
    let square = gravity * climb;
    if square > most * most {
        let up = if across > 0.0 { across } else { 1.0 };
        let share = most / libm::sqrt(across * across + up * up);
        return Vector::new((x * share) as f32, (up * share) as f32, (z * share) as f32);
    }
    // Right below, or at the eye: it just drops.
    if climb == 0.0 {
        return Vector::ZERO;
    }
    // Along (x, climb, z), whose length is sqrt(2 * distance * climb).
    let share = libm::sqrt(gravity / (2.0 * distance));
    Vector::new(
        (x * share) as f32,
        (climb * share) as f32,
        (z * share) as f32,
    )
}

/// The grenade that `thrower` throws at `target`, as it leaves the hand.
fn thrown(owner: u8, thrower: &Player, target: [f32; 3], config: &Config) -> Grenade {
    let eye = eye(thrower, config);
    // Rapier applies all of a tick's gravity before it moves a body. Half a tick of it
    // on top puts every position on the parabola.
    let lead = Vector::Y * (config.gravity * config.dt / 2.0);
    Grenade {
        owner,
        pos: eye.into(),
        vel: (launch_velocity(eye, target.into(), config) + lead).into(),
        angvel: [0.0; 3],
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

/// Moves a grenade by one tick, unless it is at rest.
fn fly(grenade: &mut Grenade, config: &Config, level: &Level) {
    if grenade.at_rest {
        return;
    }
    let mut ball = Ball {
        pos: grenade.pos.into(),
        vel: grenade.vel.into(),
        angvel: grenade.angvel.into(),
    };
    let normal = physics::step(&mut ball, config, level);
    let walkable = libm::cosf(config.max_slope_deg * (PI / 180.0));
    if normal.is_some_and(|normal| normal.y >= walkable)
        && ball.vel.length() < REST_SPEED
        && ball.angvel.length() * config.grenade_body_radius < REST_SPEED
    {
        ball.vel = Vector::ZERO;
        ball.angvel = Vector::ZERO;
        grenade.at_rest = true;
    }
    grenade.pos = ball.pos.into();
    grenade.vel = ball.vel.into();
    grenade.angvel = ball.angvel.into();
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

    fn launch(target: [f32; 3]) -> Vector {
        let config = Config::parse(CONFIG).unwrap();
        launch_velocity(Vector::ZERO, target.into(), &config)
    }

    #[track_caller]
    fn assert_near(actual: Vector, expected: [f32; 3]) {
        assert!(actual.distance(expected.into()) < 1e-3, "{actual}");
    }

    #[test]
    fn launch_is_as_slow_as_the_target_allows() {
        // On level ground, 45 degrees and sqrt(20 * 10) = 14.142 m/s for 10 m.
        assert_near(launch([6.0, 0.0, -8.0]), [6.0, 10.0, -8.0]);
        // 45 degrees up and down: 45 +- 22.5 degrees and sqrt(20 * (5 * sqrt(2) +- 5)).
        assert_near(launch([5.0, 5.0, 0.0]), [5.9460, 14.3549, 0.0]);
        assert_near(launch([5.0, -5.0, 0.0]), [5.9460, 2.4629, 0.0]);
        // As far as 18 m/s get.
        assert!((launch([16.19, 0.0, 0.0]).length() - 18.0).abs() < 0.01);
    }

    #[test]
    fn launch_beyond_reach_is_at_45_degrees() {
        const EACH_WAY: f32 = 12.7279;
        assert_near(launch([17.0, 0.0, 0.0]), [EACH_WAY, EACH_WAY, 0.0]);
        assert_near(launch([0.0, 20.0, 1.0]), [0.0, EACH_WAY, EACH_WAY]);
        assert_near(launch([f32::MAX, 0.0, f32::MIN]), [9.0, EACH_WAY, -9.0]);
    }

    #[test]
    fn launch_straight_up_and_down() {
        // sqrt(2 * 20 * 3.6) = 12 m/s get 3.6 m high.
        assert_near(launch([0.0, 3.6, 0.0]), [0.0, 12.0, 0.0]);
        assert_near(launch([0.0, 50.0, 0.0]), [0.0, 18.0, 0.0]);
        assert_eq!(launch([0.0, -3.0, 0.0]), Vector::ZERO);
        assert_eq!(launch([0.0; 3]), Vector::ZERO);
    }
}
