//! What a player sees: the view, the overwatch zone and the crosshair.

use std::f32::consts::PI;

use rapier3d::prelude::Vector;

use crate::angle::{PITCH_RANGE, YAW_RANGE};
use crate::config::Config;
use crate::level::Level;
use crate::plan::Zone;
use crate::state::Player;

/// How far in front of a zone's anchor geometry may lie without blocking it, in
/// metres. Anchors sit on surfaces, give or take rounding.
const ANCHOR_TOLERANCE: f32 = 0.01;
/// How far away the crosshair is where the view hits nothing, in metres. A zone there is
/// as wide as its radius at this distance, and ends one radius behind it.
pub const SKY_DISTANCE: f32 = 30.0;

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

/// The cone of a live zone, from the eye to the circle around the anchor.
#[derive(Clone, Copy, Debug)]
pub struct Cone {
    pub eye: Vector,
    /// Unit vector from the eye to the anchor.
    pub axis: Vector,
    /// From the eye to the anchor.
    pub length: f32,
    /// Around the anchor.
    pub radius: f32,
    /// Unit vector along the centre of the view.
    pub view: Vector,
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
            view,
        })
    }

    /// Whether `point` is inside the cone, which goes on past the anchor for the
    /// length of the radius.
    pub fn contains(&self, point: Vector) -> bool {
        let along = self.along(point);
        along > 0.0
            && along <= self.length + self.radius
            && self.aside(point) * self.length <= along * self.radius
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

    /// Down the negative z axis to an anchor 10 m away, 2 m in radius there.
    const CONE: Cone = Cone {
        eye: Vector::new(1.0, 1.6, 5.0),
        axis: Vector::new(0.0, 0.0, -1.0),
        length: 10.0,
        radius: 2.0,
        view: Vector::new(0.0, 0.0, -1.0),
    };

    #[test]
    fn cone_widens_from_the_eye() {
        // Half the way there, the cone is half as wide: 1 m.
        for (across, distance, inside) in [
            (1.99, 10.0, true),
            (2.01, 10.0, false),
            (0.99, 5.0, true),
            (1.01, 5.0, false),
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
    fn cone_ends_one_radius_past_the_anchor() {
        for (across, distance, inside) in [
            (0.0, 11.99, true),
            (0.0, 12.01, false),
            // 2 / 10 * 11.5 = 2.3 m wide there.
            (2.29, 11.5, true),
            (2.31, 11.5, false),
        ] {
            let point = CONE.eye + Vector::new(across, 0.0, -distance);
            assert_eq!(CONE.contains(point), inside, "{across} at {distance}");
        }
    }
}
