//! Level geometry, passed in as JSON by the host. Y is up, right-handed.

use rapier3d::prelude::{ColliderBuilder, ColliderSet, Vector};
use serde::Deserialize;

use crate::angle::YAW_RANGE;
use crate::error::SimError;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Map {
    pub name: String,
    /// Either each has a side, and both sides have some, or none has.
    pub spawns: Vec<Spawn>,
    /// Named places. No rule reads them: they are for hosts to show, and bots patrol them.
    /// `extract_0` and `extract_1` belong to the side of that number.
    #[serde(default)]
    pub zones: Vec<Zone>,
    pub boxes: Vec<Cuboid>,
    pub ramps: Vec<Ramp>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawn {
    /// Feet position.
    pub pos: [f32; 3],
    pub yaw_cdeg: i32,
    /// Whose it is, 0 or 1. See [`crate::spawning`].
    pub side: Option<u8>,
}

/// A box that is no obstacle. It stands on the floor at `min.y`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub name: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// What something looks like it is made of. Only for hosts to draw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Asphalt,
    Paving,
    Grass,
    /// Floors of a building.
    Floor,
    /// The outer walls of a building, with sills and rails.
    Wall,
    /// Its inner walls.
    Partition,
    /// Around the lot, and other walls outdoors.
    Fence,
    Car,
    Glass,
    Furniture,
    /// Hedges and the crowns of trees.
    Foliage,
    Metal,
    Stairs,
    /// Lines on the ground.
    Paint,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cuboid {
    pub center: [f32; 3],
    pub half: [f32; 3],
    pub kind: Option<Kind>,
}

/// A wedge whose top surface climbs from `min.y` to `max.y` towards `rise`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ramp {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub rise: Rise,
    pub kind: Option<Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Rise {
    #[serde(rename = "+x")]
    PosX,
    #[serde(rename = "-x")]
    NegX,
    #[serde(rename = "+z")]
    PosZ,
    #[serde(rename = "-z")]
    NegZ,
}

impl Map {
    /// Parses a map and multiplies every coordinate and extent by `scale`.
    pub fn parse(json: &[u8], scale: f32) -> Result<Map, SimError> {
        let mut map: Map = serde_json::from_slice(json).map_err(|_| SimError::BadMap)?;
        map.scale(scale);
        // Checked after scaling, which can overflow or underflow.
        if map.is_valid() {
            Ok(map)
        } else {
            Err(SimError::BadMap)
        }
    }

    /// Static level colliders: one cuboid per box, one convex hull per ramp.
    pub fn colliders(&self) -> Result<ColliderSet, SimError> {
        let mut colliders = ColliderSet::new();
        for cuboid in &self.boxes {
            let [hx, hy, hz] = cuboid.half;
            colliders.insert(
                ColliderBuilder::cuboid(hx, hy, hz).translation(Vector::from(cuboid.center)),
            );
        }
        for ramp in &self.ramps {
            let hull = ColliderBuilder::convex_hull(&ramp.points()).ok_or(SimError::BadMap)?;
            colliders.insert(hull);
        }
        Ok(colliders)
    }

    fn scale(&mut self, scale: f32) {
        let spawns = self.spawns.iter_mut().map(|spawn| &mut spawn.pos);
        let boxes = self
            .boxes
            .iter_mut()
            .flat_map(|cuboid| [&mut cuboid.center, &mut cuboid.half]);
        let ramps = self
            .ramps
            .iter_mut()
            .flat_map(|ramp| [&mut ramp.min, &mut ramp.max]);
        let zones = self
            .zones
            .iter_mut()
            .flat_map(|zone| [&mut zone.min, &mut zone.max]);
        for value in spawns.chain(boxes).chain(ramps).chain(zones).flatten() {
            *value *= scale;
        }
    }

    fn is_valid(&self) -> bool {
        let finite = |point: &[f32; 3]| point.iter().all(|value| value.is_finite());
        let has_extent = |min: &[f32; 3], max: &[f32; 3]| {
            finite(min) && finite(max) && min.iter().zip(max).all(|(min, max)| min < max)
        };
        let count = |side: Option<u8>| {
            self.spawns
                .iter()
                .filter(|spawn| spawn.side == side)
                .count()
        };
        let [free, west, east] = [None, Some(0), Some(1)].map(count);
        let is_sided = west > 0 && east > 0 && west + east == self.spawns.len();
        !self.spawns.is_empty()
            && (free == self.spawns.len() || is_sided)
            && self
                .spawns
                .iter()
                .all(|spawn| finite(&spawn.pos) && YAW_RANGE.contains(&spawn.yaw_cdeg))
            && self.boxes.iter().all(|cuboid| {
                finite(&cuboid.center)
                    && finite(&cuboid.half)
                    && cuboid.half.iter().all(|half| *half > 0.0)
            })
            && self
                .ramps
                .iter()
                .all(|ramp| has_extent(&ramp.min, &ramp.max))
            && self
                .zones
                .iter()
                .all(|zone| has_extent(&zone.min, &zone.max))
    }
}

impl Ramp {
    /// The four bottom corners, then the two top corners on the high edge.
    fn points(&self) -> [Vector; 6] {
        let [x0, y0, z0] = self.min;
        let [x1, y1, z1] = self.max;
        let [top_a, top_b] = match self.rise {
            Rise::PosX => [(x1, z0), (x1, z1)],
            Rise::NegX => [(x0, z0), (x0, z1)],
            Rise::PosZ => [(x0, z1), (x1, z1)],
            Rise::NegZ => [(x0, z0), (x1, z0)],
        };
        [
            Vector::new(x0, y0, z0),
            Vector::new(x1, y0, z0),
            Vector::new(x0, y0, z1),
            Vector::new(x1, y0, z1),
            Vector::new(top_a.0, y1, top_a.1),
            Vector::new(top_b.0, y1, top_b.1),
        ]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::fixtures::MAP;

    /// The fixture map with the value at a JSON pointer replaced.
    fn parse_with(pointer: &str, value: Value) -> Result<Map, SimError> {
        let mut map: Value = serde_json::from_slice(MAP).unwrap();
        *map.pointer_mut(pointer).unwrap() = value;
        Map::parse(map.to_string().as_bytes(), 1.0)
    }

    #[test]
    fn fixture_parses() {
        let map = Map::parse(MAP, 1.0).unwrap();
        assert_eq!(map.name, "arena01");
        assert_eq!(map.spawns.len(), 8);
        assert_eq!(map.boxes.len(), 12);
        assert_eq!(map.ramps.len(), 2);
        assert_eq!(map.colliders().unwrap().len(), 14);
    }

    #[test]
    fn scale_multiplies_spawns_boxes_and_ramps() {
        let map = Map::parse(MAP, 2.0).unwrap();
        assert_eq!(map.spawns[4].pos, [-16.0, 6.0, -32.0]);
        assert_eq!(map.spawns[4].yaw_cdeg, 18000);
        assert_eq!(map.boxes[0].center, [0.0, -1.0, 0.0]);
        assert_eq!(map.boxes[0].half, [40.0, 1.0, 40.0]);
        assert_eq!(map.ramps[0].min, [-36.0, 0.0, -24.0]);
        assert_eq!(map.ramps[0].max, [-28.0, 6.0, -8.0]);

        let colliders = map.colliders().unwrap();
        let (_, floor) = colliders.iter().next().unwrap();
        let aabb = floor.compute_aabb();
        assert_eq!(aabb.mins, Vector::new(-40.0, -2.0, -40.0));
        assert_eq!(aabb.maxs, Vector::new(40.0, 0.0, 40.0));
    }

    #[test]
    fn ramp_is_high_only_on_the_rise_edge() {
        for (rise, high_edge) in [
            ("+x", [[2.0, 0.0], [2.0, 4.0]]),
            ("-x", [[0.0, 0.0], [0.0, 4.0]]),
            ("+z", [[0.0, 4.0], [2.0, 4.0]]),
            ("-z", [[0.0, 0.0], [2.0, 0.0]]),
        ] {
            let map = parse_with(
                "/ramps",
                json!([{"min": [0, 0, 0], "max": [2, 3, 4], "rise": rise}]),
            )
            .unwrap();
            let colliders = map.colliders().unwrap();
            let (_, ramp) = colliders.iter().last().unwrap();
            let points = ramp.shape().as_convex_polyhedron().unwrap().points();
            assert_eq!(points.len(), 6);
            let mut top: Vec<_> = points
                .iter()
                .filter(|point| point.y == 3.0)
                .map(|point| [point.x, point.z])
                .collect();
            top.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert_eq!(top, high_edge, "{rise}");
        }
    }

    #[test]
    fn invalid_json_is_rejected() {
        assert_eq!(Map::parse(b"[]", 1.0), Err(SimError::BadMap));
    }

    #[test]
    fn unknown_key_is_rejected() {
        assert_eq!(
            parse_with(
                "/spawns/0",
                json!({"pos": [0, 0, 0], "yaw_cdeg": 0, "team": 1})
            ),
            Err(SimError::BadMap)
        );
    }

    #[test]
    fn marks_are_optional_and_scaled() {
        let fixture = Map::parse(MAP, 1.0).unwrap();
        assert!(fixture.spawns.iter().all(|spawn| spawn.side.is_none()));
        assert_eq!(fixture.zones, []);

        let zone = |max: Value| {
            let map = json!({
                "name": "marks",
                "spawns": [{"pos": [0, 0, 0], "yaw_cdeg": 0}],
                "zones": [{"name": "objective", "min": [1, 2, 3], "max": max}],
                "boxes": [{"center": [0, 0, 0], "half": [1, 1, 1], "kind": "grass"}],
                "ramps": [],
            });
            Map::parse(map.to_string().as_bytes(), 2.0)
        };
        let map = zone(json!([4, 5, 6])).unwrap();
        assert_eq!(map.zones[0].min, [2.0, 4.0, 6.0]);
        assert_eq!(map.zones[0].max, [8.0, 10.0, 12.0]);
        assert_eq!(map.boxes[0].kind, Some(Kind::Grass));
        assert_eq!(zone(json!([4, 2, 6])), Err(SimError::BadMap));
        assert_eq!(zone(json!([4, 1e39, 6])), Err(SimError::BadMap));
        assert_eq!(
            parse_with(
                "/boxes/0",
                json!({"center": [0, 0, 0], "half": [1, 1, 1], "kind": "lava"})
            ),
            Err(SimError::BadMap)
        );
    }

    #[test]
    fn every_spawn_has_a_side_or_none_has() {
        let with = |sides: &[Value]| {
            let spawn = |side| json!({"pos": [0, 0, 0], "yaw_cdeg": 0, "side": side});
            let spawns: Vec<Value> = sides.iter().map(spawn).collect();
            parse_with("/spawns", spawns.into()).map(drop)
        };
        assert_eq!(with(&[json!(0), json!(1), json!(1)]), Ok(()));
        assert_eq!(with(&[json!(null), json!(null)]), Ok(()));
        for bad in [
            &[json!(0), json!(null)][..],
            &[json!(0), json!(0)],
            &[json!(1)],
            &[json!(0), json!(1), json!(2)],
        ] {
            assert_eq!(with(bad), Err(SimError::BadMap), "{bad:?}");
        }
    }

    #[test]
    fn empty_spawns_are_rejected() {
        assert_eq!(parse_with("/spawns", json!([])), Err(SimError::BadMap));
    }

    #[test]
    fn non_finite_numbers_are_rejected() {
        for pointer in [
            "/spawns/0/pos/0",
            "/boxes/0/center/1",
            "/boxes/0/half/2",
            "/ramps/0/max/0",
        ] {
            assert_eq!(
                parse_with(pointer, json!(1e39)),
                Err(SimError::BadMap),
                "{pointer}"
            );
        }
        assert_eq!(
            parse_with("/ramps/0/min/0", json!(-1e39)),
            Err(SimError::BadMap)
        );
        // Finite until scaled.
        assert_eq!(Map::parse(MAP, f32::MAX), Err(SimError::BadMap));
    }

    #[test]
    fn half_extents_must_be_positive() {
        assert_eq!(
            parse_with("/boxes/0/half/1", json!(0)),
            Err(SimError::BadMap)
        );
        assert_eq!(
            parse_with("/boxes/0/half/1", json!(-1)),
            Err(SimError::BadMap)
        );
    }

    #[test]
    fn ramp_min_must_be_below_max() {
        assert_eq!(
            parse_with("/ramps/0/min/1", json!(3)),
            Err(SimError::BadMap)
        );
    }

    #[test]
    fn unknown_rise_is_rejected() {
        assert_eq!(
            parse_with("/ramps/0/rise", json!("+y")),
            Err(SimError::BadMap)
        );
    }

    #[test]
    fn spawn_yaw_must_be_in_range() {
        for yaw in [-1, 36000] {
            assert_eq!(
                parse_with("/spawns/0/yaw_cdeg", json!(yaw)),
                Err(SimError::BadMap)
            );
        }
        assert!(parse_with("/spawns/0/yaw_cdeg", json!(35999)).is_ok());
    }
}
