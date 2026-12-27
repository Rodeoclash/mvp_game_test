//! The static level: collision and ray queries against geometry that never
//! changes.

use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d::parry::partitioning::{Bvh, BvhBuildStrategy};
use rapier3d::prelude::{
    CoefficientCombineRule, Collider, ColliderSet, QueryFilter, QueryPipeline, Ray, RigidBodySet,
    Vector,
};

use crate::cast::CapsuleCasts;

/// How a grenade combines its friction and restitution with the level's. The
/// level has none of either, so the larger value is always the grenade's own.
pub const GRENADE_RULE: CoefficientCombineRule = CoefficientCombineRule::Max;

pub struct Level {
    colliders: ColliderSet,
    /// Leaves are collider indices, as `QueryPipeline` expects.
    bvh: Bvh,
    /// Always empty: queries need a body set, but level colliders have no body.
    bodies: RigidBodySet,
}

impl Level {
    pub fn new(mut colliders: ColliderSet) -> Level {
        for (_, collider) in colliders.iter_mut() {
            collider.set_friction(0.0);
            collider.set_restitution(0.0);
        }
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

    /// The colliders whose bounding boxes touch `space`, in the map's order.
    pub fn within(&self, space: &Aabb) -> impl Iterator<Item = &Collider> {
        let space = *space;
        let mut indices: Vec<u32> = self
            .bvh
            .leaves(move |node| node.aabb().intersects(&space))
            .collect();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|index| self.colliders.get_unknown_gen(index))
            .map(|(collider, _handle)| collider)
    }
}
