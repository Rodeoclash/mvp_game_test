//! Shots, bullets, damage and respawn.

use std::f32::consts::{PI, TAU};

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::query::RayCast;
use rapier3d::prelude::{Capsule, Ray, Vector};

use crate::config::Config;
use crate::level::Level;
use crate::map::Spawn;
use crate::rng::Rng;
use crate::state::{Bullet, Focus, Player, State};
use crate::trace::{Event, EventKind};
use crate::zone::{Cone, facing};

/// Metres below a point of a body that have to be in sight as well for it to be aimed
/// at before the ones above it.
const EDGE: f32 = 0.05;

/// The middle of the body that stands at `feet`.
pub fn body_center(feet: Vector, config: &Config) -> Vector {
    feet + Vector::new(0.0, config.player_height / 2.0, 0.0)
}

/// The middle of the player's body.
pub fn center(player: &Player, config: &Config) -> Vector {
    body_center(player.pos.into(), config)
}

/// What there is to see and to shoot at of the body that stands at `feet`, in the
/// order in which it is aimed at: its middle, its head at the height of its eye, and
/// before that its chest, half-way between the two.
pub fn body_points(feet: Vector, config: &Config) -> [Vector; 3] {
    let middle = body_center(feet, config);
    let head = feet + Vector::new(0.0, config.eye_height, 0.0);
    [middle, middle.midpoint(head), head]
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
    for point in body_points(feet, config) {
        if is_clear(point) {
            if is_clear(point - Vector::Y * EDGE) {
                return Some(point);
            }
            grazed = grazed.or(Some(point));
        }
    }
    grazed
}

/// The nearest living enemy with some of its body inside `cone` who is in sight, and
/// the point of it to aim at. That one may lie outside the cone. Of several equally
/// near, the one with the lowest index.
fn find_target(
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
        let is_inside = |point: &Vector| cone.contains(*point);
        if distance < nearest_distance
            && body_points(feet, config).iter().any(is_inside)
            && let Some(point) = visible_point(cone.eye, feet, config, level)
        {
            nearest = Some((index, point));
            nearest_distance = distance;
        }
    }
    nearest
}

/// Half-angle of the spread cone for a shot at the point `target` of a body, in
/// radians. Speeds are lengths of the whole velocity, falling included.
fn spread(config: &Config, cone: &Cone, target: Vector, target_speed: f32, own_speed: f32) -> f32 {
    let offset = target - cone.eye;
    // Unlike the arc cosine, this is precise for small angles.
    let off_centre = libm::atan2f(cone.view.cross(offset).length(), cone.view.dot(offset));
    let degrees = config.spread_base_deg
        + config.spread_target_speed_deg * target_speed / config.move_speed
        + config.spread_self_speed_deg * own_speed / config.move_speed
        + config.spread_off_centre_deg * off_centre / config.half_fov()
        + config.spread_zone_radius_deg * config.zone_size(cone.radius) as f32;
    degrees.min(180.0) * (PI / 180.0)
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
/// if it is over and the target in `cone` has been the same for the
/// `zone_reaction_ticks` before this one. `velocities` are this tick's. Returns the
/// yaw and pitch that it aims at, from the first tick in which there is a target.
pub fn shoot(
    shooter: usize,
    cone: Option<&Cone>,
    velocities: &[Vector],
    state: &mut State,
    events: &mut Vec<Event>,
    config: &Config,
    level: &Level,
) -> Option<(i32, i32)> {
    let cooldown = &mut state.players[shooter].cooldown;
    *cooldown = cooldown.saturating_sub(1);
    let has_reloaded = *cooldown == 0;
    let before = state.players[shooter].focus.take();
    let cone = cone?;
    let (target, point) = find_target(shooter, cone, &state.players, config, level)?;
    let waited = before
        .filter(|focus| usize::from(focus.target) == target)
        .map_or(0, |focus| focus.ticks);
    let reaction = config.zone_reaction_ticks;
    state.players[shooter].focus = Some(Focus {
        target: target as u8,
        ticks: waited.saturating_add(1).min(reaction),
    });

    let velocity = velocities[target];
    let flight_time = point.distance(cone.eye) / config.bullet_speed;
    let aim = (point + velocity * flight_time - cone.eye).normalize_or(cone.axis);
    let aimed = Some(facing(aim));
    if !has_reloaded || waited < reaction {
        return aimed;
    }
    let half_angle = spread(
        config,
        cone,
        point,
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
        owner: shooter as u8,
        point: cone.eye.into(),
        kind: EventKind::Shot {
            bullet: id,
            direction: direction.into(),
        },
    });
    aimed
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

/// Puts every dead player back at the spawn farthest from its nearest living
/// enemy, or at the one with the lowest index among equals. In index order, and
/// each counts as living for the next, so two never pick the same spot while
/// there is another.
pub fn respawn_dead(players: &mut [Player], spawns: &[Spawn], config: &Config) {
    for index in 0..players.len() {
        if players[index].is_alive() {
            continue;
        }
        // Whoever had it in the zone does not keep it there.
        for player in players.iter_mut() {
            player
                .focus
                .take_if(|focus| usize::from(focus.target) == index);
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

    /// Looks along x, at an anchor 22.5 degrees to the side: half of the half
    /// field of view of 45 degrees.
    const CONE: Cone = Cone {
        eye: Vector::ZERO,
        axis: Vector::new(0.923_879_5, 0.0, 0.382_683_43),
        length: 10.0,
        radius: 2.25,
        view: Vector::X,
    };

    #[track_caller]
    fn assert_near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-5, "{actual} {expected}");
    }

    #[test]
    fn spread_adds_up_its_inputs() {
        let ahead = Vector::X * 20.0;
        let aside = CONE.axis * 20.0;
        let degrees = |config: &Config, target, target_speed, own_speed| {
            spread(config, &CONE, target, target_speed, own_speed) * 180.0 / PI
        };
        let config = Config::parse(CONFIG).unwrap();
        // Standing still with the target in the centre of the view.
        assert_near(degrees(&config, ahead, 0.0, 0.0), 0.0);
        assert_near(degrees(&config, ahead, 7.0, 0.0), 0.0);
        // 3 degrees * 3.5 / 7 for the own speed, 3 degrees * 0.5 for the target
        // off the centre, wherever the zone's anchor is.
        assert_near(degrees(&config, ahead, 0.0, 3.5), 1.5);
        assert_near(degrees(&config, aside, 0.0, 0.0), 1.5);
        assert_near(degrees(&config, aside, 0.0, 7.0), 4.5);

        let with = |key, value: f32| Config::parse(&config_with(key, value.into())).unwrap();
        assert_near(degrees(&with("spread_base_deg", 0.5), ahead, 0.0, 0.0), 0.5);
        let by_target = with("spread_target_speed_deg", 4.0);
        assert_near(degrees(&by_target, ahead, 3.5, 0.0), 2.0);
        // 2.25 is half-way between the smallest and the largest radius.
        let by_radius = with("spread_zone_radius_deg", 4.0);
        assert_near(degrees(&by_radius, ahead, 0.0, 0.0), 2.0);
    }

    #[test]
    fn spread_never_exceeds_a_half_turn() {
        let config = Config::parse(&config_with("spread_self_speed_deg", 500.0.into())).unwrap();
        assert_near(spread(&config, &CONE, Vector::X, 0.0, 7.0), PI);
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
