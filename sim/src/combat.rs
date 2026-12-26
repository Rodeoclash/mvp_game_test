//! Shots, bullets, damage and respawn.

use std::f32::consts::{PI, TAU};

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::query::RayCast;
use rapier3d::prelude::{Capsule, Ray, Vector};

use crate::config::Config;
use crate::level::Level;
use crate::map::Spawn;
use crate::rng::Rng;
use crate::state::{Bullet, Player, State};
use crate::trace::{Event, EventKind};
use crate::zone::Cone;

/// The middle of the player's body, which is what gets aimed at.
fn center(player: &Player, config: &Config) -> Vector {
    Vector::from(player.pos) + Vector::new(0.0, config.player_height / 2.0, 0.0)
}

/// The nearest living enemy whose centre is inside `cone` and in line of sight.
/// Of several equally near, the one with the lowest index.
fn find_target(
    shooter: usize,
    cone: &Cone,
    players: &[Player],
    config: &Config,
    level: &Level,
) -> Option<usize> {
    let mut nearest = None;
    let mut nearest_distance = f32::INFINITY;
    for (index, player) in players.iter().enumerate() {
        if index == shooter || !player.is_alive() {
            continue;
        }
        let center = center(player, config);
        let offset = center - cone.eye;
        let distance = offset.length();
        if distance < nearest_distance
            && cone.contains(center)
            // The ray's parameter runs from 0 at the eye to 1 at the centre.
            && level.cast_ray(cone.eye, offset, 1.0).is_none()
        {
            nearest = Some(index);
            nearest_distance = distance;
        }
    }
    nearest
}

/// Half-angle of the spread cone, in radians. Speeds are lengths of the whole
/// velocity, falling included.
fn spread(config: &Config, cone: &Cone, target_speed: f32, own_speed: f32) -> f32 {
    let factor = 1.0
        + config.spread_target_speed_weight * target_speed / config.move_speed
        + config.spread_self_speed_weight * own_speed / config.move_speed
        + config.spread_off_centre_weight * cone.off_centre / config.half_fov()
        + config.zone_radius_accuracy_weight * config.zone_size(cone.radius) as f32;
    (config.spread_base_deg * factor).min(180.0) * (PI / 180.0)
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

/// Runs the player's weapon for one tick: counts the cooldown down, then fires
/// if it is over and there is a target in `cone`. `velocities` are this tick's.
pub fn shoot(
    shooter: usize,
    cone: Option<&Cone>,
    velocities: &[Vector],
    state: &mut State,
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) {
    let cooldown = &mut state.players[shooter].cooldown;
    *cooldown = cooldown.saturating_sub(1);
    if *cooldown > 0 {
        return;
    }
    let Some(cone) = cone else { return };
    let Some(target) = find_target(shooter, cone, &state.players, config, level) else {
        return;
    };

    let velocity = velocities[target];
    let center = center(&state.players[target], config);
    let flight_time = center.distance(cone.eye) / config.bullet_speed;
    let aim = (center + velocity * flight_time - cone.eye).normalize_or(cone.axis);
    let half_angle = spread(
        config,
        cone,
        velocity.length(),
        velocities[shooter].length(),
    );
    let direction = deviate(aim, half_angle, &mut state.rng);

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
        bullet: id,
        owner: shooter as u8,
        point: cone.eye.into(),
        kind: EventKind::Shot {
            direction: direction.into(),
        },
    });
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
                bullet: bullet.id,
                owner: bullet.owner,
                point: bullet.pos,
                kind: EventKind::Impact,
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
            bullet: bullet.id,
            owner: bullet.owner,
            point: bullet.pos,
            kind: EventKind::Hit {
                victim: victim as u8,
                killed,
            },
        });
    }
}

/// Puts every dead player back at the spawn farthest from its nearest living
/// enemy, or at the one with the lowest index among equals. In index order, and
/// each counts as living for the next, so two never pick the same spot while
/// there is another.
pub fn respawn_dead(players: &mut [Player], spawns: &[Spawn], config: &Config) {
    for index in 0..players.len() {
        if players[index].is_alive() {
            continue;
        }
        let nearest_enemy = |spawn: &Spawn| {
            players
                .iter()
                .filter(|player| player.is_alive())
                .map(|player| Vector::from(player.pos).distance_squared(spawn.pos.into()))
                .fold(f32::INFINITY, f32::min)
        };
        let (mut best, mut best_distance) = (&spawns[0], nearest_enemy(&spawns[0]));
        for spawn in &spawns[1..] {
            let distance = nearest_enemy(spawn);
            if distance > best_distance {
                (best, best_distance) = (spawn, distance);
            }
        }
        players[index] = Player {
            frags: players[index].frags,
            ..Player::at_spawn(best, config.player_health)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{CONFIG, config_with};

    const CONE: Cone = Cone {
        eye: Vector::ZERO,
        axis: Vector::X,
        length: 10.0,
        radius: 2.25,
        // Half of the half field of view of 45 degrees.
        off_centre: PI / 8.0,
    };

    #[track_caller]
    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-5, "{actual} {expected}");
    }

    #[test]
    fn spread_adds_up_its_weighted_inputs() {
        let config = Config::parse(CONFIG).unwrap();
        let degrees =
            |config: &Config, target, own| spread(config, &CONE, target, own) * 180.0 / PI;
        // 1 degree * (1 + 1 * 3.5 / 7 + 1 * 7 / 7 + 1 * 0.5)
        assert_near(degrees(&config, 3.5, 7.0), 3.0);
        assert_near(degrees(&config, 0.0, 0.0), 1.5);
        // 2.25 is half-way between the smallest and the largest radius.
        let by_radius = config_with("zone_radius_accuracy_weight", 4.0.into());
        let by_radius = Config::parse(&by_radius).unwrap();
        assert_near(degrees(&by_radius, 0.0, 0.0), 3.5);
    }

    #[test]
    fn spread_never_exceeds_a_half_turn() {
        let config = Config::parse(&config_with("spread_base_deg", 170.0.into())).unwrap();
        assert_near(spread(&config, &CONE, 7.0, 7.0), PI);
    }

    #[test]
    fn deviation_fills_the_cone_evenly() {
        const HALF_ANGLE: f32 = 0.1;
        let direction = Vector::new(1.0, -2.0, 0.5).normalize();
        let mut rng = Rng(3);
        let mut inner = 0;
        let mut sum = Vector::ZERO;
        for _ in 0..4000 {
            let deviated = deviate(direction, HALF_ANGLE, &mut rng);
            assert_near(deviated.length(), 1.0);
            let angle = libm::atan2f(direction.cross(deviated).length(), direction.dot(deviated));
            assert!(angle <= HALF_ANGLE + 1e-5);
            inner += u32::from(angle < HALF_ANGLE / 2.0);
            sum += deviated;
        }
        // Half the radius encloses a quarter of the disc.
        assert!((900..1100).contains(&inner), "{inner}");
        assert!((sum / 4000.0).normalize().distance(direction) < 0.005);
    }

    #[test]
    fn no_spread_keeps_the_direction_but_still_draws() {
        let (mut rng, mut expected) = (Rng(9), Rng(9));
        assert_eq!(deviate(Vector::X, 0.0, &mut rng), Vector::X);
        expected.unit();
        expected.unit();
        assert_eq!(rng, expected);
    }
}
