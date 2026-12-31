//! The view of a player, the crosshair, and the overwatch zone.

use std::f32::consts::PI;

use rapier3d::prelude::Vector;

use crate::angle::{PITCH_RANGE, YAW_RANGE};
use crate::config::Config;
use crate::level::Level;
use crate::plan::Zone;
use crate::state::{Player, Watch};

/// How far in front of a zone's anchor geometry may lie without blocking it, in
/// metres. Anchors sit on surfaces, give or take rounding.
const ANCHOR_TOLERANCE: f32 = 0.01;
/// How far away the crosshair is where the view hits nothing, in metres. A zone there is
/// as wide as its radius at this distance.
pub const SKY_DISTANCE: f32 = 30.0;
/// Balls that stand for a body in a zone, one above the other.
const BODY_BALLS: u8 = 5;

pub fn eye(player: &Player, config: &Config) -> Vector {
    Vector::from(player.pos) + Vector::new(0.0, config.eye_height, 0.0)
}

/// Unit vector along the centre of the view.
pub fn view_direction(player: &Player) -> Vector {
    const RADIANS: f32 = PI / 18000.0;
    let (yaw, pitch) = (player.yaw as f32 * RADIANS, player.pitch as f32 * RADIANS);
    let level = libm::cosf(pitch);
    Vector::new(
        -libm::sinf(yaw) * level,
        libm::sinf(pitch),
        -libm::cosf(yaw) * level,
    )
}

/// Yaw and pitch in centidegrees of a view along `direction`, as in a [`Player`].
pub fn facing(direction: Vector) -> (i32, i32) {
    const CENTIDEGREES: f32 = 18000.0 / PI;
    let level = Vector::new(direction.x, 0.0, direction.z).length();
    let yaw = libm::roundf(libm::atan2f(-direction.x, -direction.z) * CENTIDEGREES);
    let pitch = libm::roundf(libm::atan2f(direction.y, level) * CENTIDEGREES);
    (
        (yaw as i32).rem_euclid(YAW_RANGE.end() + 1),
        (pitch as i32).clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end()),
    )
}

/// The point of the level under the player's crosshair, or one in the sky.
pub fn aim(player: &Player, config: &Config, level: &Level) -> Vector {
    let (eye, view) = (eye(player, config), view_direction(player));
    let distance = level.cast_ray(eye, view, f32::MAX);
    eye + view * distance.unwrap_or(SKY_DISTANCE)
}

/// The angle from the middle of a zone to its edge, `distance` metres away, in degrees.
pub fn half_width(radius: f32, distance: f32) -> f32 {
    libm::atan2f(radius, distance) * (180.0 / PI)
}

/// What `player` has up once it places `zone`. If it has one up already, or has only turned
/// away from one, it has stood still since that was placed, and only has to move its aim:
/// that takes the part of the
/// whole arm time that the angle between the two is of `aim_adjust_deg`. What the old one
/// still lacked comes on top, and what the new one takes for its width more than the old
/// one. It never takes longer than without the old one, and is then as old as if it had
/// begun to arm so much earlier.
pub fn place(player: &Player, zone: Zone, config: &Config) -> Watch {
    let eye = eye(player, config);
    let offset = |zone: &Zone| Vector::from(zone.anchor) - eye;
    let new = offset(&zone);
    let distance = new.length();
    let width = half_width(zone.radius, distance);
    let arm = config.arm_ticks(width, distance);
    let left = player.watch.or(player.lowered).map_or(arm, |watch| {
        let old = offset(&watch.zone);
        let angle = libm::atan2f(old.cross(new).length(), old.dot(new)) * (180.0 / PI);
        let lacks = f32::from(watch.arm - watch.age) / f32::from(watch.arm);
        let share = lacks + angle / config.aim_adjust_deg;
        let old_width = half_width(watch.zone.radius, old.length());
        let wider = config.width_ticks(width) - config.width_ticks(old_width);
        let ticks = f64::from(arm) * f64::from(share) + wider.max(0.0);
        libm::round(ticks).clamp(1.0, arm.into()) as u16
    });
    Watch {
        zone,
        age: arm - left,
        arm,
    }
}

/// The cone of a live zone, from the eye through the circle around the anchor and on
/// without an end: whoever is seen through that circle is in it.
#[derive(Clone, Copy, Debug)]
pub struct Cone {
    pub eye: Vector,
    /// Unit vector from the eye to the anchor.
    pub axis: Vector,
    /// From the eye to the anchor.
    pub length: f32,
    /// Around the anchor.
    pub radius: f32,
}

impl Cone {
    /// The cone of a zone that the player has up if it is live: the player is alive, the
    /// anchor is in view and no geometry hides it. The view is taken as a circle
    /// of `fov_deg` across, whatever the shape of the screen.
    pub fn live(player: &Player, zone: &Zone, config: &Config, level: &Level) -> Option<Cone> {
        if !player.is_alive() {
            return None;
        }
        let eye = eye(player, config);
        let offset = Vector::from(zone.anchor) - eye;
        let axis = offset.try_normalize()?;
        let length = offset.length();
        let view = view_direction(player);
        // Unlike the arc cosine, this is precise for small angles.
        let off_centre = libm::atan2f(view.cross(axis).length(), view.dot(axis));
        let in_view = off_centre <= config.half_fov();
        let blocked = || {
            level
                .cast_ray(eye, axis, length)
                .is_some_and(|distance| distance < length - ANCHOR_TOLERANCE)
        };
        (in_view && !blocked()).then_some(Cone {
            eye,
            axis,
            length,
            radius: zone.radius,
        })
    }

    /// Whether `point` is inside the cone.
    pub fn contains(&self, point: Vector) -> bool {
        self.touches_ball(point, 0.0)
    }

    /// Whether any part of the body that stands at `feet` is inside the cone.
    pub fn touches_body(&self, feet: Vector, config: &Config) -> bool {
        let radius = config.player_radius;
        let gap = (config.player_height - 2.0 * radius) / f32::from(BODY_BALLS - 1);
        (0..BODY_BALLS).any(|ball| {
            let height = radius + gap * f32::from(ball);
            self.touches_ball(feet + Vector::new(0.0, height, 0.0), radius)
        })
    }

    /// Whether any part of the ball around `center` is inside. One that is nearest to the
    /// tip of the cone is not.
    fn touches_ball(&self, center: Vector, radius: f32) -> bool {
        let (along, aside) = (self.along(center), self.aside(center));
        // Along the edge of the cone, and away from it.
        let edge = Vector::new(self.length, self.radius, 0.0).normalize();
        let is_ahead = along * edge.x + aside * edge.y > 0.0;
        is_ahead && aside * edge.x - along * edge.y <= radius
    }

    fn along(&self, point: Vector) -> f32 {
        (point - self.eye).dot(self.axis)
    }

    /// How far `point` is from the axis.
    pub fn aside(&self, point: Vector) -> f32 {
        (point - self.eye - self.axis * self.along(point)).length()
    }

    /// How wide the cone is where `point` is, from the axis to its edge.
    pub fn radius_at(&self, point: Vector) -> f32 {
        self.radius * self.along(point) / self.length
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::CONFIG;

    /// Down the negative z axis to an anchor 10 m away, 2 m in radius there.
    const CONE: Cone = Cone {
        eye: Vector::new(1.0, 1.6, 5.0),
        axis: Vector::new(0.0, 0.0, -1.0),
        length: 10.0,
        radius: 2.0,
    };

    #[test]
    fn cone_widens_from_the_eye() {
        // Half the way there, the cone is half as wide: 1 m.
        for (across, distance, inside) in [
            (1.99, 10.0, true),
            (2.01, 10.0, false),
            (0.99, 5.0, true),
            (1.01, 5.0, false),
            // It goes on past the anchor.
            (5.99, 30.0, true),
            (6.01, 30.0, false),
            (0.0, 0.1, true),
            (0.0, -0.1, false),
            (0.0, -10.0, false),
        ] {
            let sideways = CONE.eye + Vector::new(across, 0.0, -distance);
            let upwards = CONE.eye + Vector::new(0.0, across, -distance);
            assert_eq!(CONE.contains(sideways), inside, "{across} at {distance}");
            assert_eq!(CONE.contains(upwards), inside, "{across} at {distance}");
        }
    }

    #[test]
    fn any_part_of_a_body_counts() {
        let config = Config::parse(CONFIG).unwrap();
        // 10 m away the cone reaches from 0.4 m below the feet of somebody at eye height to
        // 3.6 m above them. The body is 1.8 m high and 0.4 m wide on each side.
        for (up, across, inside) in [
            (0.0, 0.0, true),
            (1.9, 0.0, true),
            (2.1, 0.0, false),
            (-3.7, 0.0, true),
            (-3.9, 0.0, false),
            (-0.9, 2.35, true),
            (-0.9, 2.5, false),
        ] {
            let feet = CONE.eye + Vector::new(across, up, -10.0);
            assert_eq!(CONE.touches_body(feet, &config), inside, "{up} {across}");
        }
        // Not behind the eye, however close.
        let behind = CONE.eye + Vector::new(0.0, -0.9, 0.3);
        assert!(!CONE.touches_body(behind, &config));
    }

    /// Of 6 ticks, 12 at 20 degrees and 3 for every 20 m.
    #[test]
    fn a_zone_beside_the_one_that_is_up_arms_by_the_angle_between_them() {
        let config = Config::parse(CONFIG).unwrap();
        // At the height of the eye.
        let zone = |degrees: f32, radius| {
            let angle = degrees * PI / 180.0;
            let anchor = [20.0 * libm::sinf(angle), 1.6, -20.0 * libm::cosf(angle)];
            Zone { anchor, radius }
        };
        let mut player = Player::standing_at([0.0; 3]);
        // 3.64 m are 10.3 degrees there: 6 + 6.2 + 3.
        let alone = place(&player, zone(0.0, 3.64), &config);
        assert_eq!((alone.age, alone.arm), (0, 15));
        for (age, degrees, left) in [
            (15, 0.0, 1),
            (15, 1.0, 1),
            (15, -15.0, 8),
            (15, 24.0, 12),
            (15, 30.0, 15),
            (15, 170.0, 15),
            // What the old one lacks comes on top.
            (10, 0.0, 5),
            (10, 10.0, 10),
            (0, 0.0, 15),
            (5, 24.0, 15),
        ] {
            player.watch = Some(Watch { age, ..alone });
            let placed = place(&player, zone(degrees, 3.64), &config);
            assert_eq!(placed.arm, 15);
            assert_eq!(placed.arm - placed.age, left, "{age} {degrees}");
        }
        // It is the arm time of the new one that counts: 6 + 0.9 + 3 here.
        player.watch = Some(Watch { age: 15, ..alone });
        let small = place(&player, zone(15.0, 0.5), &config);
        assert_eq!((small.age, small.arm), (5, 10));
    }

    #[test]
    fn a_zone_that_is_wider_than_the_one_that_is_up_takes_that_much_longer() {
        let config = Config::parse(CONFIG).unwrap();
        // 20 m away, at the height of the eye and `aside` metres beside the first one.
        let zone = |aside, radius| {
            let anchor = [aside, 1.6, -20.0];
            Zone { anchor, radius }
        };
        let left = |old: Watch, new| {
            let mut player = Player::standing_at([0.0; 3]);
            player.watch = Some(old);
            let placed = place(&player, new, &config);
            placed.arm - placed.age
        };
        let armed = |radius| {
            let placed = place(&Player::standing_at([0.0; 3]), zone(0.0, radius), &config);
            let age = placed.arm;
            Watch { age, ..placed }
        };
        // 1.4, 5.7 and 11.3 degrees are worth 0.9, 3.4 and 6.8 ticks.
        assert_eq!(left(armed(0.5), zone(0.0, 2.0)), 3);
        assert_eq!(left(armed(0.5), zone(0.0, 4.0)), 6);
        assert_eq!(left(armed(2.0), zone(0.0, 4.0)), 3);
        // The same width and a smaller one cost nothing.
        assert_eq!(left(armed(4.0), zone(0.0, 4.0)), 1);
        assert_eq!(left(armed(4.0), zone(0.0, 0.5)), 1);
        // With 10 degrees to go as well, that is a third of 12 ticks more.
        assert_eq!(left(armed(0.5), zone(3.527, 2.0)), 7);
        // Never more than from nothing.
        let fresh = Watch {
            age: 0,
            ..armed(0.5)
        };
        assert_eq!(left(fresh, zone(0.0, 4.0)), 16);
    }
}
