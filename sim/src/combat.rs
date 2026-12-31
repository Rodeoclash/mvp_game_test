//! Shots, bullets, and damage.

use std::f32::consts::TAU;

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::query::RayCast;
use rapier3d::prelude::{Capsule, Ray, Vector};

use crate::config::Config;
use crate::level::Level;
use crate::rng::Rng;
use crate::state::{Bullet, Player, State, Watch};
use crate::trace::{Aim, Event, EventKind};
use crate::zone::{Cone, facing};

/// Metres below a point of a body that have to be in sight as well for it to be aimed
/// at before the ones above it.
const EDGE: f32 = 0.05;
/// How far from its middle the sides of a body are aimed at, as a share of its radius.
const SIDE: f32 = 0.7;

/// The middle of the body that stands at `feet`.
pub fn body_center(feet: Vector, config: &Config) -> Vector {
    feet + Vector::new(0.0, config.player_height / 2.0, 0.0)
}

/// The middle of the player's body.
pub fn center(player: &Player, config: &Config) -> Vector {
    body_center(player.pos.into(), config)
}

/// What somebody at `eye` can see and shoot at of the body that stands at `feet`, in the
/// order in which it is aimed at: its middle, its chest, its head at the height of its
/// eye, its knees, which show below a ceiling to somebody on a higher floor, and its two
/// sides, which show past a corner. The chest and the knees are half-way from the middle to
/// the head and to the feet.
pub fn body_points(eye: Vector, feet: Vector, config: &Config) -> [Vector; 6] {
    let middle = body_center(feet, config);
    let head = feet + Vector::new(0.0, config.eye_height, 0.0);
    let across = (middle - eye).cross(Vector::Y).normalize_or(Vector::X);
    let side = across * (SIDE * config.player_radius);
    [
        middle,
        middle.midpoint(head),
        head,
        middle.midpoint(feet),
        middle + side,
        middle - side,
    ]
}

/// The point of whoever stands at `feet` that someone at `eye` aims at: the first of
/// the [`body_points`] with nothing of the level in between, also not a little below
/// it, so that shots do not graze the edge of what hides the rest. If there is none
/// like that, the first that is in sight at all. Without any, nobody at `eye` sees that
/// player.
pub fn visible_point(eye: Vector, feet: Vector, config: &Config, level: &Level) -> Option<Vector> {
    // The ray's parameter runs from 0 at the eye to 1 at the point.
    let is_clear = |point: Vector| level.cast_ray(eye, point - eye, 1.0).is_none();
    let mut grazed = None;
    for point in body_points(eye, feet, config) {
        if is_clear(point) {
            if is_clear(point - Vector::Y * EDGE) {
                return Some(point);
            }
            grazed = grazed.or(Some(point));
        }
    }
    grazed
}

/// The nearest living enemy with any part of its body inside `cone` who is in sight, and
/// the point of it to aim at. That one may lie outside the cone. Of several equally
/// near, the one with the lowest index.
pub fn find_target(
    shooter: usize,
    cone: &Cone,
    players: &[Player],
    config: &Config,
    level: &Level,
) -> Option<(usize, Vector)> {
    let mut nearest = None;
    let mut nearest_distance = f32::INFINITY;
    for (index, player) in players.iter().enumerate() {
        if index == shooter || !player.is_alive() {
            continue;
        }
        let feet = Vector::from(player.pos);
        let distance = body_center(feet, config).distance(cone.eye);
        if distance < nearest_distance
            && cone.touches_body(feet, config)
            && let Some(point) = visible_point(cone.eye, feet, config, level)
        {
            nearest = Some((index, point));
            nearest_distance = distance;
        }
    }
    nearest
}

/// Turns the unit vector `direction` by a random angle of at most `half_angle`,
/// evenly spread over the disc that the cone cuts out. Always draws twice: first
/// how far to turn, then which way.
fn deviate(direction: Vector, half_angle: f32, rng: &mut Rng) -> Vector {
    let angle = half_angle * libm::sqrtf(rng.unit());
    let roll = TAU * rng.unit();
    let (right, up) = direction.any_orthonormal_pair();
    let sideways = right * libm::cosf(roll) + up * libm::sinf(roll);
    direction * libm::cosf(angle) + sideways * libm::sinf(angle)
}

/// Runs the player's weapon for one tick: counts the cooldown down, then fires if it is
/// over, the zone is armed, and there is a target in `cone`, that of the zone if it is
/// live. `velocities` are this tick's. Returns what it aims at if there is a target, armed
/// or not.
pub fn shoot(
    shooter: usize,
    cone: Option<&Cone>,
    velocities: &[Vector],
    state: &mut State,
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) -> Option<Aim> {
    let cooldown = &mut state.players[shooter].cooldown;
    *cooldown = cooldown.saturating_sub(1);
    let has_reloaded = *cooldown == 0;
    let cone = cone?;
    let (target, point) = find_target(shooter, cone, &state.players, config, level)?;
    let is_armed = state.players[shooter]
        .watch
        .as_ref()
        .is_some_and(Watch::is_armed);
    let fires = has_reloaded && is_armed;
    let offset = point - cone.eye;
    let velocity = velocities[target];
    let flight_time = offset.length() / config.bullet_speed;
    let aimed = (offset + velocity * flight_time).normalize_or(cone.axis);
    let (yaw, pitch) = facing(aimed);
    let aim = Some(Aim { yaw, pitch });
    if !fires {
        return aim;
    }

    // Whoever moves is harder to hit.
    let direction = deviate(aimed, config.spread(velocity.length()), &mut state.rng);
    let id = state.next_bullet_id;
    state.next_bullet_id = id.wrapping_add(1);
    state.players[shooter].cooldown = config.fire_interval_ticks;
    state.bullets.push(Bullet {
        id,
        pos: cone.eye.into(),
        vel: (direction * config.bullet_speed).into(),
        owner: shooter as u8,
    });
    events.push(Event {
        owner: shooter as u8,
        point: cone.eye.into(),
        kind: EventKind::Shot {
            bullet: id,
            direction: direction.into(),
        },
    });
    aim
}

/// The space that bullets are simulated in: the level, plus as far around it as
/// a player standing on its rim can reach by jumping. Nothing outside can be
/// hit, and an open level would otherwise collect bullets forever.
pub fn bullet_bounds(level: &Level, config: &Config) -> Aabb {
    let apex = config.jump_velocity * config.jump_velocity / (2.0 * config.gravity);
    level.bounds().loosened(config.player_height + apex)
}

/// Moves the first `count` bullets by one tick, then applies their hits.
///
/// Every bullet flies against the players as they stood before any of this
/// tick's hits, so who fires or dies first by index does not matter. A victim of
/// several bullets takes them in the order they arrived within the tick, and
/// the one that takes the last health scores. Of those that arrived at the very
/// same time, the one fired first counts first, and of those fired in the same
/// tick, the one of the lower player index.
pub fn move_bullets(
    count: usize,
    bounds: &Aabb,
    state: &mut State,
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) {
    struct Hit {
        time: f32,
        victim: usize,
        bullet: Bullet,
    }

    let players = &mut state.players;
    let half_segment = config.player_height / 2.0 - config.player_radius;
    let body = Capsule::new_y(half_segment, config.player_radius);
    let mut hits: Vec<Hit> = Vec::new();
    let mut index = 0;
    state.bullets.retain_mut(|bullet| {
        let fired_now = index >= count;
        index += 1;
        if fired_now {
            return true;
        }

        let (pos, vel) = (Vector::from(bullet.pos), Vector::from(bullet.vel));
        let wall = level.cast_ray(pos, vel, config.dt);
        let mut time = wall.unwrap_or(config.dt);
        let mut victim = None;
        for (index, player) in players.iter().enumerate() {
            if index == usize::from(bullet.owner) || !player.is_alive() {
                continue;
            }
            let ray = Ray::new(pos - center(player, config), vel);
            if let Some(hit) = body.cast_local_ray(&ray, time, true)
                // A wall at the same distance shields the player.
                && (hit < time || (wall.is_none() && victim.is_none()))
            {
                time = hit;
                victim = Some(index);
            }
        }

        bullet.pos = (pos + vel * time).into();
        if let Some(victim) = victim {
            hits.push(Hit {
                time,
                victim,
                bullet: *bullet,
            });
            false
        } else if wall.is_some() {
            events.push(Event {
                owner: bullet.owner,
                point: bullet.pos,
                kind: EventKind::Impact { bullet: bullet.id },
            });
            false
        } else {
            bounds.contains_local_point(Vector::from(bullet.pos))
        }
    });

    // Stable, so bullets that arrive together stay in the order they were fired.
    hits.sort_by(|a, b| a.time.total_cmp(&b.time));
    for Hit { victim, bullet, .. } in hits {
        let was_alive = players[victim].is_alive();
        let health = &mut players[victim].health;
        *health = health.saturating_sub(config.bullet_damage);
        let killed = was_alive && *health == 0;
        if killed {
            let frags = &mut players[usize::from(bullet.owner)].frags;
            *frags = frags.saturating_add(1);
        }
        events.push(Event {
            owner: bullet.owner,
            point: bullet.pos,
            kind: EventKind::Hit {
                bullet: bullet.id,
                victim: victim as u8,
                killed,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shots_fill_the_cone_around_their_direction_evenly() {
        const HALF_ANGLE: f32 = 0.1;
        let direction = Vector::new(1.0, -2.0, 0.5).normalize();
        let mut rng = Rng(3);
        let mut inner = 0;
        let mut sum = Vector::ZERO;
        for _ in 0..4000 {
            let deviated = deviate(direction, HALF_ANGLE, &mut rng);
            assert!((deviated.length() - 1.0).abs() < 1e-5);
            let angle = libm::atan2f(direction.cross(deviated).length(), direction.dot(deviated));
            assert!(angle <= HALF_ANGLE + 1e-5, "{angle}");
            // Half as wide is a quarter of the disc.
            inner += u32::from(angle < HALF_ANGLE / 2.0);
            sum += deviated;
        }
        assert!((900..1100).contains(&inner), "{inner}");
        assert!((sum / 4000.0 - direction).length() < 0.005);
    }

    #[test]
    fn a_shot_draws_twice_even_if_it_cannot_miss() {
        let (mut rng, mut expected) = (Rng(3), Rng(3));
        let direction = deviate(Vector::X, 0.0, &mut rng);
        assert!((direction - Vector::X).length() < 1e-6);
        expected.unit();
        expected.unit();
        assert_eq!(rng, expected);
    }
}
