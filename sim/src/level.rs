//! The static level: collision and ray queries against geometry that never
//! changes.

use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::{
    Capsule, ColliderSet, Pose, QueryFilter, QueryPipeline, Ray, RigidBodySet, Vector,
};

use crate::cast::CapsuleCasts;

pub struct Level {
    colliders: ColliderSet,
    /// Leaves are collider indices, as `QueryPipeline` expects.
    bvh: Bvh,
    /// Always empty: queries need a body set, but level colliders have no body.
    bodies: RigidBodySet,
}

impl Level {
    pub fn new(colliders: ColliderSet) -> Level {
        let bvh = Bvh::from_iter(
            BvhBuildStrategy::Binned,
            colliders.iter().map(|(handle, collider)| {
                let (index, _generation) = handle.into_raw_parts();
                (index as usize, collider.compute_aabb())
            }),
        );
        Level {
            colliders,
            bvh,
            bodies: RigidBodySet::new(),
        }
    }

    pub fn colliders(&self) -> &ColliderSet {
        &self.colliders
    }

    /// The smallest box around all geometry.
    pub fn bounds(&self) -> Aabb {
        self.bvh.root_aabb()
    }

    pub fn queries(&self) -> QueryPipeline<'_> {
        QueryPipeline {
            dispatcher: &CapsuleCasts,
            bvh: &self.bvh,
            bodies: &self.bodies,
            colliders: &self.colliders,
            filter: QueryFilter::default(),
        }
    }

    /// The first surface met by `origin + direction * t` for `t` in `0..=max`,
    /// as the value of `t`. A ray that starts inside geometry hits at 0.
    ///
    /// Precise to well under a millimetre on boxes. On ramps, Parry is off by more
    /// than 1 cm for about one ray in 7000 (measured on the arena's ramp).
    pub fn cast_ray(&self, origin: Vector, direction: Vector, max: f32) -> Option<f32> {
        self.queries()
            .cast_ray(&Ray::new(origin, direction), max, true)
            .map(|(_collider, time)| time)
    }

    /// The first touch of a ball that moves from `center` at `velocity` for
    /// `max` seconds: when, and the unit normal of the surface. Surfaces that it
    /// touches from the start only count if it moves towards them.
    pub fn cast_ball(
        &self,
        center: Vector,
        velocity: Vector,
        radius: f32,
        max: f32,
    ) -> Option<(f32, Vector)> {
        // A capsule without length, because `CapsuleCasts` is precise and Parry's
        // casts are not.
        let ball = Capsule::new(Vector::ZERO, Vector::ZERO, radius);
        let options = ShapeCastOptions {
            stop_at_penetration: false,
            ..ShapeCastOptions::with_max_time_of_impact(max)
        };
        self.queries()
            .cast_shape(&Pose::from_translation(center), velocity, &ball, options)
            .map(|(_collider, hit)| (hit.time_of_impact, hit.normal1))
    }
}
