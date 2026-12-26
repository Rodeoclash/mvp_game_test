//! Shape casts for the character capsule.
//!
//! Parry casts by ray-casting against the Minkowski difference, in `f32`, whose
//! coordinates grow with the level: next to a 40 m floor its error exceeds the
//! tolerance it uses, so casts starting at the gap the character controller
//! keeps miss the floor at random or report a tilted normal. Players then sink
//! or lose ticks of movement. Measuring the distance from the capsule's axis
//! instead never deals with a near-zero vector, because the axis stays at least
//! a radius away from any surface.
//!
//! Other players are capsules too. Those are measured from axis to axis, which
//! has an exact solution, so that a player of the same height is met with a
//! level normal and not climbed or slid down.

use rapier3d::parry::query::details::{
    ShapeCastOptions, closest_points_segment_segment_with_locations,
    contact_support_map_support_map,
};
use rapier3d::parry::query::{
    ClosestPoints, Contact, DefaultQueryDispatcher, NonlinearRigidMotion, QueryDispatcher,
    ShapeCastHit, ShapeCastStatus, Unsupported,
};
use rapier3d::parry::query::{ShapeDistance, ShapeIntersection};
use rapier3d::parry::shape::{Capsule, Segment, Shape};
use rapier3d::prelude::{Pose, Vector};

/// Distance from the target at which a cast has arrived.
const TOLERANCE: f32 = 1e-5;
/// Normal components below this are rounding noise.
const NORMAL_NOISE: f32 = 1e-4;
/// Each step at least reaches the plane that separated the shapes, so only
/// grazing casts along edges need more than a few.
const MAX_STEPS: usize = 32;

/// Parry's default queries, except for casts of a capsule against a convex
/// shape.
pub struct CapsuleCasts;

/// Removes rounding noise from a unit normal. The controller treats a floor
/// tilted by the last bit as a slope, and drops the walking input whenever that
/// slope seems to lead down.
fn clean_normal(normal: Vector) -> Vector {
    let clean = |value: f32| {
        if value.abs() < NORMAL_NOISE {
            0.0
        } else {
            value
        }
    };
    Vector::new(clean(normal.x), clean(normal.y), clean(normal.z)).normalize()
}

/// The closest points of a capsule and a segment.
fn capsule_segment_contact(pos12: &Pose, capsule: &Capsule, segment: &Segment) -> Contact {
    let axis = &capsule.segment;
    let (on_axis, on_segment) = closest_points_segment_segment_with_locations(pos12, axis, segment);
    let (on_axis, on_segment) = (axis.point_at(&on_axis), segment.point_at(&on_segment));
    let offset = pos12 * on_segment - on_axis;
    // For two axes that meet, any normal is as good. Parry takes the same one.
    let normal1 = offset.try_normalize().unwrap_or(Vector::Y);
    Contact::new(
        on_axis + normal1 * capsule.radius,
        on_segment,
        normal1,
        pos12.rotation.inverse() * -normal1,
        offset.length() - capsule.radius,
    )
}

/// Advances `capsule` by the distance it can cover without touching the other
/// shape until it arrives. `contact_at` measures from that shape to the axis of
/// the capsule. Never overshoots: running out of steps reports a hit slightly
/// early.
fn cast_capsule(
    pos12: &Pose,
    velocity: Vector,
    contact_at: impl Fn(&Pose) -> Option<Contact>,
    capsule: &Capsule,
    options: ShapeCastOptions,
) -> Result<Option<ShapeCastHit>, Unsupported> {
    let mut time = 0.0;
    let mut steps = 0;
    loop {
        let pos = Pose::from_parts(pos12.translation + velocity * time, pos12.rotation);
        let contact = contact_at(&pos).ok_or(Unsupported)?;
        let normal1 = clean_normal(contact.normal1);
        let gap = contact.dist - capsule.radius - options.target_distance;
        let closing_speed = -normal1.dot(velocity);
        let starts_inside = steps == 0 && gap < 0.0;
        // Both shapes are convex, so moving away from the plane between them
        // rules out a later hit.
        if closing_speed <= 0.0 && !(starts_inside && options.stop_at_penetration) {
            return Ok(None);
        }
        if gap <= TOLERANCE || steps == MAX_STEPS {
            let normal2 = pos.rotation.inverse() * -normal1;
            return Ok(Some(ShapeCastHit {
                time_of_impact: time,
                witness1: contact.point1,
                witness2: contact.point2 + normal2 * capsule.radius,
                normal1,
                normal2,
                status: if starts_inside {
                    ShapeCastStatus::PenetratingOrWithinTargetDist
                } else {
                    ShapeCastStatus::Converged
                },
                subshape1: 0,
                subshape2: 0,
            }));
        }
        time += gap / closing_speed;
        if time > options.max_time_of_impact {
            return Ok(None);
        }
        steps += 1;
    }
}

impl QueryDispatcher for CapsuleCasts {
    fn cast_shapes(
        &self,
        pos12: &Pose,
        local_vel12: Vector,
        g1: &dyn Shape,
        g2: &dyn Shape,
        options: ShapeCastOptions,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        let Some(capsule) = g2.as_capsule() else {
            return DefaultQueryDispatcher.cast_shapes(pos12, local_vel12, g1, g2, options);
        };
        let axis = &capsule.segment;
        if let Some(target) = g1.as_capsule() {
            let contact_at = |pos: &Pose| Some(capsule_segment_contact(pos, target, axis));
            cast_capsule(pos12, local_vel12, contact_at, capsule, options)
        } else if let Some(shape) = g1.as_support_map() {
            let contact_at =
                |pos: &Pose| contact_support_map_support_map(pos, shape, axis, f32::MAX);
            cast_capsule(pos12, local_vel12, contact_at, capsule, options)
        } else {
            DefaultQueryDispatcher.cast_shapes(pos12, local_vel12, g1, g2, options)
        }
    }

    fn intersection_test(
        &self,
        pos12: &Pose,
        g1: &dyn Shape,
        g2: &dyn Shape,
    ) -> Result<ShapeIntersection, Unsupported> {
        DefaultQueryDispatcher.intersection_test(pos12, g1, g2)
    }

    fn distance(
        &self,
        pos12: &Pose,
        g1: &dyn Shape,
        g2: &dyn Shape,
    ) -> Result<ShapeDistance, Unsupported> {
        DefaultQueryDispatcher.distance(pos12, g1, g2)
    }

    fn contact(
        &self,
        pos12: &Pose,
        g1: &dyn Shape,
        g2: &dyn Shape,
        prediction: f32,
    ) -> Result<Option<Contact>, Unsupported> {
        DefaultQueryDispatcher.contact(pos12, g1, g2, prediction)
    }

    fn closest_points(
        &self,
        pos12: &Pose,
        g1: &dyn Shape,
        g2: &dyn Shape,
        max_dist: f32,
    ) -> Result<ClosestPoints, Unsupported> {
        DefaultQueryDispatcher.closest_points(pos12, g1, g2, max_dist)
    }

    fn cast_shapes_nonlinear(
        &self,
        motion1: &NonlinearRigidMotion,
        g1: &dyn Shape,
        motion2: &NonlinearRigidMotion,
        g2: &dyn Shape,
        start_time: f32,
        end_time: f32,
        stop_at_penetration: bool,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        DefaultQueryDispatcher.cast_shapes_nonlinear(
            motion1,
            g1,
            motion2,
            g2,
            start_time,
            end_time,
            stop_at_penetration,
        )
    }
}

#[cfg(test)]
mod tests {
    use rapier3d::parry::shape::{Ball, Cuboid};

    use super::*;

    const GAP: f32 = 0.02;
    const DOWN: Vector = Vector::new(0.0, -1.0, 0.0);

    /// The arena floor, with its top face at `y = 0.5`.
    fn floor() -> Cuboid {
        Cuboid::new(Vector::new(20.0, 0.5, 20.0))
    }

    fn capsule() -> Capsule {
        Capsule::new_y(0.5, 0.4)
    }

    /// The capsule standing `height` above the floor.
    fn above_floor(x: f32, height: f32, z: f32) -> Pose {
        Pose::from_translation(Vector::new(x, 0.5 + 0.9 + height, z))
    }

    fn options(max_time_of_impact: f32) -> ShapeCastOptions {
        ShapeCastOptions {
            max_time_of_impact,
            target_distance: GAP,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        }
    }

    fn cast(pos: Pose, velocity: Vector) -> Option<ShapeCastHit> {
        CapsuleCasts
            .cast_shapes(&pos, velocity, &floor(), &capsule(), options(1.0))
            .unwrap()
    }

    #[test]
    fn floor_is_hit_from_any_place_at_or_inside_the_gap() {
        for step in 0..400 {
            let offset = step as f32 * 0.0937 - 18.7;
            for height in [0.0, 0.0145, GAP, GAP + 1e-6] {
                let hit = cast(above_floor(offset, height, -offset), DOWN).unwrap();
                assert!(hit.time_of_impact < 2e-5, "{offset} {height}");
                assert_eq!(hit.normal1, Vector::Y);
            }
        }
    }

    #[test]
    fn falling_stops_at_the_gap() {
        let hit = cast(above_floor(16.0, 0.5, 16.0), DOWN).unwrap();
        assert!((hit.time_of_impact - (0.5 - GAP)).abs() < 1e-4);
        assert_eq!(hit.normal1, Vector::Y);
        assert!(cast(above_floor(16.0, 1.5, 16.0), DOWN).is_none());
    }

    #[test]
    fn moving_along_or_away_from_the_floor_is_free() {
        for height in [0.0, GAP] {
            let pos = above_floor(16.0, height, 16.0);
            assert!(cast(pos, Vector::X).is_none());
            assert!(cast(pos, Vector::Y).is_none());
        }
    }

    #[test]
    fn rounded_side_meets_an_edge_diagonally() {
        // Towards the vertical edge at x = z = 1 of a tall box, from (3, 3).
        let pillar = Cuboid::new(Vector::new(1.0, 5.0, 1.0));
        let pos = Pose::from_translation(Vector::new(3.0, 0.0, 3.0));
        let velocity = Vector::new(-1.0, 0.0, -1.0).normalize();
        let hit = CapsuleCasts
            .cast_shapes(&pos, velocity, &pillar, &capsule(), options(10.0))
            .unwrap()
            .unwrap();
        let expected = 2.0 * 2f32.sqrt() - 0.4 - GAP;
        assert!((hit.time_of_impact - expected).abs() < 1e-4);
        assert!((hit.normal1 + velocity).length() < 1e-3);
    }

    /// Casts towards another capsule of the same size at the origin.
    fn cast_at_capsule(from: Vector, velocity: Vector) -> Option<ShapeCastHit> {
        let pos = Pose::from_translation(from);
        CapsuleCasts
            .cast_shapes(&pos, velocity, &capsule(), &capsule(), options(10.0))
            .unwrap()
    }

    #[test]
    fn capsules_side_by_side_meet_with_a_level_normal() {
        // As long as the axes overlap in height, up to 1 m apart.
        for step in 0..=40 {
            let y = step as f32 * 0.049 - 0.98;
            let hit = cast_at_capsule(Vector::new(3.0, y, 0.0), -Vector::X).unwrap();
            assert!((hit.time_of_impact - (3.0 - 0.8 - GAP)).abs() < 1e-4, "{y}");
            assert_eq!(hit.normal1, Vector::X, "{y}");
        }
        // 0.5 off centre, they touch at sqrt(0.82^2 - 0.5^2) = 0.65.
        let hit = cast_at_capsule(Vector::new(3.0, 0.3, 0.5), -Vector::X).unwrap();
        assert!((hit.time_of_impact - (3.0 - 0.65)).abs() < 1e-3);
        assert_eq!(hit.normal1.y, 0.0);
        assert!((hit.normal1.z - 0.5 / 0.82).abs() < 1e-3);
        // And 0.83 off they pass.
        assert!(cast_at_capsule(Vector::new(3.0, 0.3, 0.83), -Vector::X).is_none());
    }

    #[test]
    fn capsules_on_top_of_each_other_meet_at_the_domes() {
        let hit = cast_at_capsule(Vector::new(0.0, 3.0, 0.0), DOWN).unwrap();
        assert!((hit.time_of_impact - (3.0 - 1.8 - GAP)).abs() < 1e-4);
        assert_eq!(hit.normal1, Vector::Y);
        // The centres of the domes are 0.82 apart, 0.5 of that sideways.
        let hit = cast_at_capsule(Vector::new(0.5, 3.0, 0.0), DOWN).unwrap();
        assert!((hit.time_of_impact - (3.0 - 1.0 - 0.65)).abs() < 1e-3);
        assert!((hit.normal1.x - 0.5 / 0.82).abs() < 1e-3);
    }

    #[test]
    fn capsules_that_touch_or_overlap_can_only_move_apart() {
        for x in [0.82, 0.8, 0.3, 1e-3] {
            let from = Vector::new(x, 0.0, 0.0);
            let hit = cast_at_capsule(from, -Vector::X).unwrap();
            assert!(hit.time_of_impact < 2e-5, "{x}");
            assert!(cast_at_capsule(from, Vector::X).is_none(), "{x}");
            assert!(cast_at_capsule(from, Vector::Z).is_none(), "{x}");
            assert!(cast_at_capsule(from, DOWN).is_none(), "{x}");
        }
        // In the very same place, every way out is free.
        assert!(cast_at_capsule(Vector::ZERO, Vector::X).is_none());
    }

    #[test]
    fn every_other_query_is_answered_by_parry() {
        let (floor, capsule, ball) = (floor(), capsule(), Ball::new(0.4));
        let pos = above_floor(3.0, 0.1, -4.0);
        let (ours, parry) = (CapsuleCasts, DefaultQueryDispatcher);

        let cast = |queries: &dyn QueryDispatcher| {
            let hit = queries.cast_shapes(&pos, DOWN, &floor, &ball, options(2.0));
            hit.unwrap().unwrap().time_of_impact
        };
        assert_eq!(cast(&ours), cast(&parry));

        let nonlinear = |queries: &dyn QueryDispatcher| {
            let still = NonlinearRigidMotion::constant_position(Pose::IDENTITY);
            let falling = NonlinearRigidMotion::new(pos, Vector::ZERO, DOWN, Vector::ZERO);
            let hit =
                queries.cast_shapes_nonlinear(&still, &floor, &falling, &capsule, 0.0, 1.0, true);
            hit.unwrap().unwrap().time_of_impact
        };
        assert_eq!(nonlinear(&ours), nonlinear(&parry));

        assert_eq!(
            ours.contact(&pos, &floor, &capsule, 1.0),
            parry.contact(&pos, &floor, &capsule, 1.0)
        );
        assert_eq!(
            ours.closest_points(&pos, &floor, &capsule, 1.0),
            parry.closest_points(&pos, &floor, &capsule, 1.0)
        );
        let distance =
            |queries: &dyn QueryDispatcher| queries.distance(&pos, &floor, &capsule).unwrap();
        assert_eq!(distance(&ours).distance, distance(&parry).distance);
        let intersects = |queries: &dyn QueryDispatcher| {
            let result = queries.intersection_test(&pos, &floor, &capsule);
            result.unwrap().intersecting
        };
        assert_eq!(intersects(&ours), intersects(&parry));
    }
}
