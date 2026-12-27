//! Where bots can walk: a grid over one floor of the level.

use std::collections::VecDeque;

use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::prelude::Vector;

use crate::config::Config;
use crate::map::Map;

/// Edge length of a cell, unless the level is too large for that.
const CELL: f32 = 0.5;
/// Most cells along one side. On a larger level the cells are larger.
const MAX_CELLS: usize = 256;
/// Metres from the origin beyond which there is no grid.
const FARTHEST: f32 = 1e6;
/// Room to leave between a player and the boxes, besides its radius.
const CLEARANCE: f32 = 0.1;
/// Cells to look around a place that is not free for one that is.
const SNAP: usize = 4;

const UNREACHED: u32 = u32::MAX;

/// The floor is the one that the lowest spawn stands on. Only boxes that a
/// player neither steps onto nor walks under are in the way. Ramps are not known
/// to the grid, nor is anything that stands on another floor.
pub struct Nav {
    /// Corner of the grid with the lowest coordinates.
    origin: Vector,
    cell: f32,
    width: usize,
    depth: usize,
    /// By cell. Those with the same x lie together.
    blocked: Vec<bool>,
}

/// How to get from one cell to the others.
struct Flood {
    /// By cell, or `UNREACHED`.
    steps: Vec<u32>,
    /// The cell before, by cell. The start is its own parent.
    parents: Vec<u32>,
}

fn flat_distance(a: Vector, b: Vector) -> f32 {
    Vector::new(a.x - b.x, 0.0, a.z - b.z).length()
}

impl Nav {
    pub fn new(map: &Map, bounds: &Aabb, config: &Config) -> Nav {
        let floor = map
            .spawns
            .iter()
            .map(|spawn| spawn.pos[1])
            .fold(f32::INFINITY, f32::min);
        let within = |value: f32| value.clamp(-FARTHEST, FARTHEST);
        let origin = Vector::new(within(bounds.mins.x), floor, within(bounds.mins.z));
        let size = [
            within(bounds.maxs.x) - origin.x,
            within(bounds.maxs.z) - origin.z,
        ];
        let cell = CELL.max(size[0].max(size[1]) / MAX_CELLS as f32);
        let [width, depth] = size.map(|size| ((size / cell).ceil() as usize).clamp(1, MAX_CELLS));
        let mut nav = Nav {
            origin,
            cell,
            width,
            depth,
            blocked: vec![false; width * depth],
        };

        let margin = config.player_radius + CLEARANCE;
        for cuboid in &map.boxes {
            let (center, half) = (Vector::from(cuboid.center), Vector::from(cuboid.half));
            let steps_onto = center.y + half.y <= floor + config.step_height;
            let walks_under = center.y - half.y >= floor + config.player_height;
            if steps_onto || walks_under {
                continue;
            }
            let reach = Vector::new(half.x + margin, 0.0, half.z + margin);
            let (from, to) = (
                nav.column_row(center - reach),
                nav.column_row(center + reach),
            );
            for x in from.0..=to.0 {
                for z in from.1..=to.1 {
                    let cell = nav.cell(x, z);
                    let offset = (nav.center(cell) - center).abs();
                    if offset.x < reach.x && offset.z < reach.z {
                        nav.blocked[cell] = true;
                    }
                }
            }
        }
        nav
    }

    fn cell(&self, x: usize, z: usize) -> usize {
        x * self.depth + z
    }

    /// The cell around `point`, or the nearest at the edge of the grid.
    fn column_row(&self, point: Vector) -> (usize, usize) {
        // Casts saturate, so what is below the grid becomes 0.
        let index = |offset: f32, count: usize| ((offset / self.cell) as usize).min(count - 1);
        (
            index(point.x - self.origin.x, self.width),
            index(point.z - self.origin.z, self.depth),
        )
    }

    /// The middle of a cell, on the floor.
    fn center(&self, cell: usize) -> Vector {
        let (x, z) = (cell / self.depth, cell % self.depth);
        self.origin + Vector::new(x as f32 + 0.5, 0.0, z as f32 + 0.5) * self.cell
    }

    /// The free cell nearest to `point`, or the one around it if all are taken.
    fn snap(&self, point: Vector) -> usize {
        let (x, z) = self.column_row(point);
        let mut best = self.cell(x, z);
        let mut best_distance = f32::INFINITY;
        for x in x.saturating_sub(SNAP)..(x + SNAP + 1).min(self.width) {
            for z in z.saturating_sub(SNAP)..(z + SNAP + 1).min(self.depth) {
                let cell = self.cell(x, z);
                let distance = flat_distance(self.center(cell), point);
                if !self.blocked[cell] && distance < best_distance {
                    (best, best_distance) = (cell, distance);
                }
            }
        }
        best
    }

    /// Walks in all directions from `start`, for at most `limit` steps or until
    /// `goal` is reached. Never cuts the corner of something in the way.
    fn flood(&self, start: usize, limit: u32, goal: Option<usize>) -> Flood {
        const NEIGHBOURS: [(isize, isize); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ];
        let mut steps = vec![UNREACHED; self.blocked.len()];
        let mut parents = vec![0; self.blocked.len()];
        let mut queue = VecDeque::from([start]);
        steps[start] = 0;
        parents[start] = start as u32;
        while let Some(cell) = queue.pop_front() {
            if Some(cell) == goal {
                break;
            }
            if steps[cell] >= limit {
                continue;
            }
            let (x, z) = (cell / self.depth, cell % self.depth);
            for (dx, dz) in NEIGHBOURS {
                let column = x.checked_add_signed(dx).filter(|x| *x < self.width);
                let row = z.checked_add_signed(dz).filter(|z| *z < self.depth);
                let (Some(column), Some(row)) = (column, row) else {
                    continue;
                };
                let next = self.cell(column, row);
                if steps[next] == UNREACHED
                    && !self.blocked[next]
                    && !self.blocked[self.cell(column, z)]
                    && !self.blocked[self.cell(x, row)]
                {
                    steps[next] = steps[cell] + 1;
                    parents[next] = cell as u32;
                    queue.push_back(next);
                }
            }
        }
        Flood { steps, parents }
    }

    /// Points on the floor to walk through from `from` to `to`, a cell apart.
    /// Only the first if there is no way.
    pub fn path(&self, from: Vector, to: Vector) -> Vec<Vector> {
        let (start, goal) = (self.snap(from), self.snap(to));
        let flood = self.flood(start, UNREACHED - 1, Some(goal));
        if flood.steps[goal] == UNREACHED {
            return vec![self.center(start)];
        }
        let mut path = Vec::with_capacity(flood.steps[goal] as usize + 1);
        let mut cell = goal;
        while cell != start {
            path.push(self.center(cell));
            cell = flood.parents[cell] as usize;
        }
        path.push(self.center(start));
        path.reverse();
        path
    }

    /// Every point on the floor within about `distance` metres of walking.
    pub fn reachable(&self, from: Vector, distance: f32) -> impl Iterator<Item = Vector> {
        let limit = (distance / self.cell) as u32;
        let flood = self.flood(self.snap(from), limit, None);
        flood
            .steps
            .into_iter()
            .enumerate()
            .filter(|(_, steps)| *steps != UNREACHED)
            .map(|(cell, _)| self.center(cell))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::CONFIG;
    use crate::level::Level;

    fn nav(map: &str) -> Nav {
        let config = Config::parse(CONFIG).unwrap();
        let map = Map::parse(map.as_bytes(), 1.0).unwrap();
        let bounds = Level::new(map.colliders().unwrap()).bounds();
        Nav::new(&map, &bounds, &config)
    }

    /// A floor of 10 x 6 m away from the origin, with a wall across it at x = 105
    /// that leaves the last 2 m open, a low step and a beam overhead.
    const ROOM: &str = r#"{"name": "room", "spawns": [{"pos": [101, 2, -48], "yaw_cdeg": 0}],
        "boxes": [
            {"center": [105, 1.5, -47], "half": [5, 0.5, 3]},
            {"center": [105, 3.5, -48], "half": [0.2, 1.5, 2]},
            {"center": [102, 2.1, -47], "half": [0.5, 0.1, 3]},
            {"center": [103, 5, -47], "half": [0.5, 0.5, 3]}
        ],
        "ramps": []}"#;

    #[test]
    fn paths_go_around_walls_and_over_steps() {
        let nav = nav(ROOM);
        let path = nav.path(
            Vector::new(101.0, 2.0, -48.0),
            Vector::new(109.0, 2.0, -48.0),
        );
        assert!(flat_distance(path[0], Vector::new(101.0, 0.0, -48.0)) < 0.5);
        assert!(flat_distance(path[path.len() - 1], Vector::new(109.0, 0.0, -48.0)) < 0.5);
        for pair in path.windows(2) {
            assert!(flat_distance(pair[0], pair[1]) < 0.75);
        }
        for point in &path {
            assert_eq!(point.y, 2.0);
            // The wall ends at z = -46. A body is 0.4 m in radius.
            assert!((point.x - 105.0).abs() > 0.6 || point.z > -45.6, "{point}");
        }
    }

    #[test]
    fn there_may_be_no_way() {
        let nav = nav(&ROOM.replace("\"half\": [0.2, 1.5, 2]", "\"half\": [0.2, 1.5, 9]"));
        let from = Vector::new(101.0, 2.0, -48.0);
        assert_eq!(nav.path(from, Vector::new(109.0, 2.0, -48.0)).len(), 1);
        assert!(nav.reachable(from, 100.0).all(|point| point.x < 105.0));
    }

    #[test]
    fn huge_levels_get_larger_cells() {
        let nav = nav(&ROOM.replace("\"half\": [5, 0.5, 3]", "\"half\": [3e38, 0.5, 3]"));
        assert_eq!((nav.width, nav.depth), (256, 1));
        let path = nav.path(Vector::ZERO, Vector::new(1e30, 0.0, 0.0));
        assert!(path.iter().all(|point| point.is_finite()));
    }
}
