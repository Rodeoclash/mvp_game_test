//! Where bots can walk: a grid over the level, with a place on every floor and
//! ramp that a player can stand on.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::iter;
use std::ops::Range;

use rapier3d::parry::bounding_volume::Aabb;
use rapier3d::prelude::Vector;

use crate::config::Config;
use crate::map::{Map, Rise};

/// Edge length of a cell, unless the level is too large for that.
const CELL: f32 = 0.5;
/// Most cells along one side. On a larger level the cells are larger.
const MAX_CELLS: usize = 256;
/// Metres from the origin beyond which there is no grid.
const FARTHEST: f32 = 1e6;
/// Room to leave between a player and what it cannot step onto, besides its
/// radius.
const CLEARANCE: f32 = 0.1;
/// Cells to look around a point for a place.
const SNAP: usize = 4;
/// Surfaces closer above each other than this count as one.
const SAME_HEIGHT: f32 = 1e-3;
/// How many metres to the side a metre between a point and a place counts for:
/// one above the point, which it would have to climb, and one below, where it
/// may be falling.
const CLIMB_WEIGHT: f32 = 4.0;
const FALL_WEIGHT: f32 = 0.5;

/// Cells along one side of a patch.
const PATCH: usize = 4;
/// Share of the height of a jump that a leap may have to clear.
const LEAP_SHARE: f32 = 0.85;
/// The longest leap, as a share of what a jump at walking speed covers on level ground,
/// and in metres.
const LEAP_LENGTH_SHARE: f32 = 0.7;
const LONGEST_LEAP: f32 = 4.0;
/// The deepest leap in metres.
const DEEPEST_LEAP: f32 = 6.0;
/// What the ways between cells cost: a step to the side, one to a corner, and what a leap
/// costs on top of its length.
const STRAIGHT: u32 = 10;
const DIAGONAL: u32 = 14;
const LEAP: u32 = 30;

const UNREACHED: u32 = u32::MAX;
const NOWHERE: u32 = u32::MAX;

/// Columns and rows from a cell to those around it. First the four next to it,
/// then the corners.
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
/// For each corner, the two directions in `NEIGHBOURS` that lead there together.
const CORNERS: [[usize; 2]; 4] = [[0, 2], [0, 3], [1, 2], [1, 3]];

/// A box or a ramp of the level.
struct Solid {
    min: Vector,
    max: Vector,
    rise: Option<Rise>,
    /// Metres that its top climbs per metre.
    slope: f32,
}

impl Solid {
    /// The height of its top at the point nearest to `x`, `z`.
    fn top(&self, x: f32, z: f32) -> f32 {
        let along = |value: f32, min: f32, max: f32| ((value - min) / (max - min)).clamp(0.0, 1.0);
        let (x, z) = (
            along(x, self.min.x, self.max.x),
            along(z, self.min.z, self.max.z),
        );
        let share = match self.rise {
            None => 1.0,
            Some(Rise::PosX) => x,
            Some(Rise::NegX) => 1.0 - x,
            Some(Rise::PosZ) => z,
            Some(Rise::NegZ) => 1.0 - z,
        };
        self.min.y + (self.max.y - self.min.y) * share
    }

    /// Whether `x` is less than `margin` away from it, seen from above.
    fn is_near_x(&self, x: f32, margin: f32) -> bool {
        self.min.x - margin < x && x < self.max.x + margin
    }

    fn is_near_z(&self, z: f32, margin: f32) -> bool {
        self.min.z - margin < z && z < self.max.z + margin
    }

    /// Whether the point is above or below it.
    fn covers(&self, x: f32, z: f32) -> bool {
        (self.min.x..=self.max.x).contains(&x) && (self.min.z..=self.max.z).contains(&z)
    }
}

fn solids(map: &Map) -> Vec<Solid> {
    let boxes = map.boxes.iter().map(|cuboid| {
        let (center, half) = (Vector::from(cuboid.center), Vector::from(cuboid.half));
        Solid {
            min: center - half,
            max: center + half,
            rise: None,
            slope: 0.0,
        }
    });
    let ramps = map.ramps.iter().map(|ramp| {
        let (min, max) = (Vector::from(ramp.min), Vector::from(ramp.max));
        let size = max - min;
        let run = match ramp.rise {
            Rise::PosX | Rise::NegX => size.x,
            Rise::PosZ | Rise::NegZ => size.z,
        };
        Solid {
            min,
            max,
            rise: Some(ramp.rise),
            slope: size.y / run,
        }
    });
    boxes.chain(ramps).collect()
}

/// A cell has a place on each surface above it that is not too steep, leaves a
/// player room to stand, and does not end under its feet, and links to the places of the
/// cells around it that are
/// no higher or lower than a step or the slope of the surface explains. Only the
/// places that a player can walk to from some spawn, without jumping or falling,
/// are kept.
pub struct Nav {
    /// Corner of the grid with the lowest coordinates. Its height means nothing.
    origin: Vector,
    cell: f32,
    width: usize,
    depth: usize,
    /// By cell, the index of its first place. One more at the end. Cells with the
    /// same x lie together.
    first: Vec<u32>,
    places: Vec<Place>,
    /// From where to where a jump or a step off a ledge leads that is no walk, by place,
    /// ordered by where they start.
    leaps: Vec<(u32, u32)>,
    patches: Vec<Patch>,
    /// By place.
    patch_of: Vec<u32>,
}

/// Places next to each other that count as one where it does not have to be exact.
pub struct Patch {
    /// Where the feet are in about the middle of it.
    pub feet: Vector,
    /// The patches next to it, and those that a leap leads to, with the distance in
    /// centimetres.
    pub links: Vec<(u32, u32)>,
}

struct Place {
    cell: u32,
    height: f32,
    /// The place in each direction of `NEIGHBOURS`, or `NOWHERE`.
    links: [u32; 8],
}

/// How to get from one place to the others.
struct Flood {
    /// By place, or `UNREACHED`.
    steps: Vec<u32>,
    /// The place before, by place. The start is its own parent.
    parents: Vec<u32>,
}

/// See [`Nav::ways_to`].
pub struct Ways<'a> {
    nav: &'a Nav,
    flood: Flood,
}

impl Ways<'_> {
    /// The places on the way from `point`, each with a number of its own, so that what
    /// several ways have in common can be told. Empty if there is no way.
    pub fn from(&self, point: Vector) -> impl Iterator<Item = (usize, Vector)> {
        let start = self.nav.snap(point);
        let start = start.filter(|place| self.flood.steps[*place] != UNREACHED);
        iter::successors(start, |place| {
            let next = self.flood.parents[*place] as usize;
            (next != *place).then_some(next)
        })
        .map(|place| (place, self.nav.feet(place)))
    }

    /// How many metres it is to walk from `point`, more or less. 0 if there is no way.
    pub fn distance(&self, point: Vector) -> f32 {
        let steps = self.nav.snap(point).map(|place| self.flood.steps[place]);
        steps.filter(|steps| *steps != UNREACHED).unwrap_or(0) as f32 * self.nav.cell
    }
}

fn flat_distance(a: Vector, b: Vector) -> f32 {
    Vector::new(a.x - b.x, 0.0, a.z - b.z).length()
}

impl Nav {
    pub fn new(map: &Map, bounds: &Aabb, config: &Config) -> Nav {
        let within = |value: f32| value.clamp(-FARTHEST, FARTHEST);
        let origin = Vector::new(within(bounds.mins.x), 0.0, within(bounds.mins.z));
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
            first: vec![0],
            places: Vec::new(),
            leaps: Vec::new(),
            patches: Vec::new(),
            patch_of: Vec::new(),
        };
        let solids = solids(map);
        let slopes = nav.add_places(&solids, config);
        nav.link(&slopes, config.step_height);
        nav.keep_reachable(map.spawns.iter().map(|spawn| spawn.pos.into()));
        nav.add_patches();
        nav.add_leaps(&solids, config);
        nav
    }

    /// Groups the places that are linked with each other within a square of cells.
    fn add_patches(&mut self) {
        let square = |place: &Place| {
            let cell = place.cell as usize;
            (cell / self.depth / PATCH, cell % self.depth / PATCH)
        };
        let mut patch_of = vec![NOWHERE; self.places.len()];
        let mut patches = Vec::new();
        for start in 0..self.places.len() {
            if patch_of[start] != NOWHERE {
                continue;
            }
            patch_of[start] = patches.len() as u32;
            let mut members = vec![start];
            let mut next = 0;
            while let Some(place) = members.get(next).map(|index| &self.places[*index]) {
                next += 1;
                for link in place.links.iter().filter(|link| **link != NOWHERE) {
                    let index = *link as usize;
                    if patch_of[index] == NOWHERE && square(&self.places[index]) == square(place) {
                        patch_of[index] = patches.len() as u32;
                        members.push(index);
                    }
                }
            }
            let sum: Vector = members.iter().map(|place| self.feet(*place)).sum();
            let middle = sum / members.len() as f32;
            let distance = |place: usize| self.feet(place).distance_squared(middle);
            let nearest = members
                .into_iter()
                .min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
            patches.push(Patch {
                feet: self.feet(nearest.unwrap_or(start)),
                links: Vec::new(),
            });
        }
        (self.patches, self.patch_of) = (patches, patch_of);
        for place in 0..self.places.len() {
            for link in self.places[place].links {
                if link != NOWHERE {
                    self.link_patches(place, link as usize);
                }
            }
        }
    }

    fn link_patches(&mut self, from: usize, to: usize) {
        let (from, to) = (self.patch_of[from], self.patch_of[to]);
        let distance = self.patches[from as usize]
            .feet
            .distance(self.patches[to as usize].feet);
        let links = &mut self.patches[from as usize].links;
        if from != to && !links.iter().any(|(patch, _)| *patch == to) {
            links.push((to, (distance * 100.0) as u32));
        }
    }

    /// Finds where a player gets by a jump straight along the grid, or a step off a
    /// ledge, from places with no way on.
    fn add_leaps(&mut self, solids: &[Solid], config: &Config) {
        let apex = config.jump_velocity * config.jump_velocity / (2.0 * config.gravity);
        let climb = LEAP_SHARE * apex;
        let across = 2.0 * config.jump_velocity / config.gravity * config.move_speed;
        let length = (LEAP_LENGTH_SHARE * across).min(LONGEST_LEAP);
        let mut leaps = Vec::new();
        for (index, place) in self.places.iter().enumerate() {
            let cell = place.cell as usize;
            let (column, row) = (cell / self.depth, cell % self.depth);
            for (direction, (columns, rows)) in NEIGHBOURS[..4].iter().enumerate() {
                if place.links[direction] != NOWHERE {
                    continue;
                }
                let landing = (2..=(length / self.cell) as isize).find_map(|cells| {
                    let column = column.checked_add_signed(cells * columns)?;
                    let row = row.checked_add_signed(cells * rows)?;
                    if column >= self.width || row >= self.depth {
                        return None;
                    }
                    let heights = place.height - DEEPEST_LEAP..=place.height + climb;
                    // The highest of them, as whoever falls lands on that one.
                    self.places_of(column, row)
                        .filter(|next| heights.contains(&self.places[*next].height))
                        .max_by(|a, b| self.places[*a].height.total_cmp(&self.places[*b].height))
                });
                let Some(landing) = landing else { continue };
                let [from, to] = [index, landing].map(|place| self.patch_of[place]);
                let links = &self.patches[from as usize].links;
                if from == to || links.iter().any(|(patch, _)| *patch == to) {
                    continue;
                }
                let (start, end) = (self.feet(index), self.feet(landing));
                let margin = config.player_radius + CLEARANCE;
                let (min, max) = (start.min(end), start.max(end));
                let is_in_the_way = |solid: &Solid| {
                    solid.min.x < max.x + margin
                        && solid.max.x > min.x - margin
                        && solid.min.z < max.z + margin
                        && solid.max.z > min.z - margin
                        && solid.max.y > place.height + climb
                        && solid.min.y < place.height + config.player_height + apex
                };
                // Nothing may catch it on the way down either.
                let is_below = |solid: &Solid| {
                    solid.is_near_x(end.x, margin)
                        && solid.is_near_z(end.z, margin)
                        && solid.max.y > end.y + config.step_height
                        && solid.min.y < start.y
                };
                if !solids
                    .iter()
                    .any(|solid| is_in_the_way(solid) || is_below(solid))
                {
                    leaps.push((index as u32, landing as u32));
                }
            }
        }
        for (from, to) in &leaps {
            self.link_patches(*from as usize, *to as usize);
        }
        self.leaps = leaps;
    }

    /// In no certain order. There are none if there is no place at all.
    pub fn patches(&self) -> &[Patch] {
        &self.patches
    }

    /// The index of the patch where someone with the feet at `point` stands.
    pub fn patch_at(&self, point: Vector) -> Option<usize> {
        self.snap(point).map(|place| self.patch_of[place] as usize)
    }

    /// Edge length of a patch, in metres.
    pub fn patch_size(&self) -> f32 {
        self.cell * PATCH as f32
    }

    /// Metres to walk, more or less, to the nearest of the patches `starts` from each
    /// patch that is not farther than `limit` from it, by the links of the patches. Infinite
    /// for the others.
    pub fn patch_distances(&self, starts: impl Iterator<Item = usize>, limit: f32) -> Vec<f32> {
        let limit = (limit * 100.0) as u32;
        let mut costs = vec![UNREACHED; self.patches.len()];
        let mut queue = BinaryHeap::new();
        for start in starts {
            costs[start] = 0;
            queue.push(Reverse((0, start)));
        }
        while let Some(Reverse((cost, patch))) = queue.pop() {
            if cost > costs[patch] {
                continue;
            }
            for (next, distance) in &self.patches[patch].links {
                let (next, cost) = (*next as usize, cost.saturating_add(*distance));
                if cost <= limit && cost < costs[next] {
                    costs[next] = cost;
                    queue.push(Reverse((cost, next)));
                }
            }
        }
        let metres = |cost: u32| match cost {
            UNREACHED => f32::INFINITY,
            cost => cost as f32 / 100.0,
        };
        costs.into_iter().map(metres).collect()
    }

    /// The shortest way from `from` to `to` through points that are `allowed`, for
    /// someone who also leaps. A leap leads from one point to the next that is more
    /// than a cell away. `None` if there is no way.
    pub fn route(
        &self,
        from: Vector,
        to: Vector,
        allowed: impl Fn(Vector) -> bool,
    ) -> Option<Vec<Vector>> {
        let (start, goal) = (self.snap(from)?, self.snap(to)?);
        let mut costs = vec![UNREACHED; self.places.len()];
        let mut parents = vec![0; self.places.len()];
        costs[start] = 0;
        let mut queue = BinaryHeap::from([Reverse((0, start))]);
        while let Some(Reverse((cost, place))) = queue.pop() {
            if place == goal {
                break;
            }
            if cost > costs[place] {
                continue;
            }
            let walks = self.places[place].links.iter().enumerate();
            let walks = walks
                .map(|(direction, next)| (*next, if direction < 4 { STRAIGHT } else { DIAGONAL }));
            let first = self.leaps.partition_point(|leap| (leap.0 as usize) < place);
            let leaps = self.leaps[first..].iter();
            let leaps = leaps
                .take_while(|leap| leap.0 as usize == place)
                .map(|leap| {
                    let length = flat_distance(self.feet(place), self.feet(leap.1 as usize));
                    (leap.1, LEAP + (length / self.cell) as u32 * STRAIGHT)
                });
            for (next, step) in walks.filter(|(next, _)| *next != NOWHERE).chain(leaps) {
                let (next, cost) = (next as usize, cost + step);
                if cost < costs[next] && allowed(self.feet(next)) {
                    costs[next] = cost;
                    parents[next] = place;
                    queue.push(Reverse((cost, next)));
                }
            }
        }
        (costs[goal] != UNREACHED).then(|| {
            let mut route: Vec<_> = iter::successors(Some(goal), |place| {
                (*place != start).then(|| parents[*place])
            })
            .map(|place| self.feet(place))
            .collect();
            route.reverse();
            route
        })
    }

    /// From where to where the leaps lead.
    #[cfg(test)]
    pub fn leaps(&self) -> impl Iterator<Item = (Vector, Vector)> {
        let ends = self.leaps.iter();
        ends.map(|(from, to)| (self.feet(*from as usize), self.feet(*to as usize)))
    }

    /// The shortest ways to `to` on foot, from everywhere.
    pub fn ways_to(&self, to: Vector) -> Ways<'_> {
        Ways {
            nav: self,
            flood: self.flood(self.snap(to).as_slice(), UNREACHED - 1, None, |_| true),
        }
    }

    /// Finds the places of every cell. Returns the slope of the surface of each.
    fn add_places(&mut self, solids: &[Solid], config: &Config) -> Vec<f32> {
        let margin = config.player_radius + CLEARANCE;
        // A little more, so that rounding does not decide about a ramp of just that.
        let steepest = libm::tanf(config.max_slope_deg.to_radians()) * 1.0001;
        let mut slopes = Vec::new();
        for column in 0..self.width {
            let x = self.middle(column, 0).0;
            let slab: Vec<&Solid> = solids
                .iter()
                .filter(|solid| solid.is_near_x(x, margin))
                .collect();
            for row in 0..self.depth {
                let z = self.middle(column, row).1;
                let near = || slab.iter().filter(|solid| solid.is_near_z(z, margin));
                for (index, ground) in near().enumerate() {
                    if !ground.covers(x, z) || ground.slope > steepest {
                        continue;
                    }
                    let height = ground.top(x, z);
                    let head = height + config.player_height;
                    let step = height + config.step_height + margin * ground.slope;
                    let is_in_the_way = |(other, solid): (usize, &&Solid)| {
                        let top = solid.top(x, z);
                        if other == index || solid.min.y >= head {
                            false
                        } else if solid.covers(x, z) {
                            // The first of several surfaces at one height counts.
                            top > height + SAME_HEIGHT
                                || (other < index && top >= height - SAME_HEIGHT)
                        } else {
                            top > step
                        }
                    };
                    // Highest ground beside the feet that is not a wall, on each side.
                    let drop = config.step_height + margin * ground.slope;
                    let is_ledge = |(across, along): (f32, f32)| {
                        let (x, z) = (x + across, z + along);
                        let below = near().filter(|solid| solid.covers(x, z) && solid.min.y < head);
                        let ground = below.map(|solid| solid.top(x, z));
                        ground.fold(f32::NEG_INFINITY, f32::max) < height - drop
                    };
                    let radius = config.player_radius;
                    let sides = [(radius, 0.0), (-radius, 0.0), (0.0, radius), (0.0, -radius)];
                    if !near().enumerate().any(is_in_the_way) && !sides.into_iter().any(is_ledge) {
                        self.places.push(Place {
                            cell: (self.first.len() - 1) as u32,
                            height,
                            links: [NOWHERE; 8],
                        });
                        slopes.push(ground.slope);
                    }
                }
                self.first.push(self.places.len() as u32);
            }
        }
        slopes
    }

    fn link(&mut self, slopes: &[f32], step_height: f32) {
        for index in 0..self.places.len() {
            let (cell, height) = (self.places[index].cell as usize, self.places[index].height);
            let (column, row) = (cell / self.depth, cell % self.depth);
            for (direction, (columns, rows)) in NEIGHBOURS[..4].iter().enumerate() {
                let column = column.checked_add_signed(*columns);
                let row = row.checked_add_signed(*rows);
                let (Some(column), Some(row)) = (
                    column.filter(|column| *column < self.width),
                    row.filter(|row| *row < self.depth),
                ) else {
                    continue;
                };
                // Places of one cell are a player's height apart, so at most one is
                // within reach.
                let next = self.places_of(column, row).find(|next| {
                    let climb = step_height + self.cell * slopes[index].max(slopes[*next]);
                    (self.places[*next].height - height).abs() <= climb
                });
                if let Some(next) = next {
                    self.places[index].links[direction] = next as u32;
                }
            }
        }
        // Never cuts the corner of something in the way: both ways around have to
        // lead to the same place.
        for index in 0..self.places.len() {
            for (corner, [a, b]) in CORNERS.into_iter().enumerate() {
                let through = |first: usize, second: usize| {
                    let between = self.places[index].links[first];
                    let between = self.places.get(between as usize)?;
                    Some(between.links[second]).filter(|next| *next != NOWHERE)
                };
                if let Some(next) = through(a, b)
                    && through(b, a) == Some(next)
                {
                    self.places[index].links[4 + corner] = next;
                }
            }
        }
    }

    /// Forgets the places that nobody can walk to from one of `spawns`, such as the
    /// tops of furniture.
    fn keep_reachable(&mut self, spawns: impl Iterator<Item = Vector>) {
        let starts: Vec<usize> = spawns.filter_map(|spawn| self.snap(spawn)).collect();
        let steps = self.flood(&starts, UNREACHED - 1, None, |_| true).steps;
        let mut kept = 0;
        let mut renumbered = Vec::with_capacity(steps.len() + 1);
        for steps in &steps {
            renumbered.push(kept);
            kept += u32::from(*steps != UNREACHED);
        }
        renumbered.push(kept);
        for first in &mut self.first {
            *first = renumbered[*first as usize];
        }
        let mut index = 0;
        self.places.retain_mut(|place| {
            index += 1;
            // Whatever a kept place links to is reachable, too.
            for link in place.links.iter_mut().filter(|link| **link != NOWHERE) {
                *link = renumbered[*link as usize];
            }
            steps[index - 1] != UNREACHED
        });
    }

    /// The x and z of the middle of a cell.
    fn middle(&self, column: usize, row: usize) -> (f32, f32) {
        (
            self.origin.x + (column as f32 + 0.5) * self.cell,
            self.origin.z + (row as f32 + 0.5) * self.cell,
        )
    }

    fn places_of(&self, column: usize, row: usize) -> Range<usize> {
        let cell = column * self.depth + row;
        self.first[cell] as usize..self.first[cell + 1] as usize
    }

    /// Where the feet are in the middle of a place.
    fn feet(&self, place: usize) -> Vector {
        let Place { cell, height, .. } = self.places[place];
        let cell = cell as usize;
        let (x, z) = self.middle(cell / self.depth, cell % self.depth);
        Vector::new(x, height, z)
    }

    /// The place where someone with the feet at `point` stands or is about to, or
    /// the nearest to it. `None` if there are no places at all.
    fn snap(&self, point: Vector) -> Option<usize> {
        // Casts saturate, so what is below the grid becomes 0.
        let index = |offset: f32, count: usize| ((offset / self.cell) as usize).min(count - 1);
        let column = index(point.x - self.origin.x, self.width);
        let row = index(point.z - self.origin.z, self.depth);
        let distance = |place: &usize| {
            let feet = self.feet(*place);
            let climb = feet.y - point.y;
            let weight = if climb > 0.0 {
                CLIMB_WEIGHT
            } else {
                -FALL_WEIGHT
            };
            flat_distance(feet, point) + climb * weight
        };
        let nearest = |a: &usize, b: &usize| distance(a).total_cmp(&distance(b));
        let around = |center: usize, count: usize| {
            center.saturating_sub(SNAP)..(center + SNAP + 1).min(count)
        };
        around(column, self.width)
            .flat_map(|column| around(row, self.depth).map(move |row| (column, row)))
            .flat_map(|(column, row)| self.places_of(column, row))
            .min_by(nearest)
            .or_else(|| (0..self.places.len()).min_by(nearest))
    }

    /// Walks in all directions from `starts` over the places that are `allowed`,
    /// for at most `limit` steps or until `goal` is reached.
    fn flood(
        &self,
        starts: &[usize],
        limit: u32,
        goal: Option<usize>,
        allowed: impl Fn(Vector) -> bool,
    ) -> Flood {
        let mut steps = vec![UNREACHED; self.places.len()];
        let mut parents = vec![0; self.places.len()];
        let mut queue = VecDeque::new();
        for start in starts {
            steps[*start] = 0;
            parents[*start] = *start as u32;
            queue.push_back(*start);
        }
        while let Some(place) = queue.pop_front() {
            if Some(place) == goal {
                break;
            }
            if steps[place] >= limit {
                continue;
            }
            for next in self.places[place].links {
                let index = next as usize;
                if next != NOWHERE && steps[index] == UNREACHED && allowed(self.feet(index)) {
                    steps[index] = steps[place] + 1;
                    parents[index] = place as u32;
                    queue.push_back(index);
                }
            }
        }
        Flood { steps, parents }
    }

    /// Points to walk through from `from` to `to`, a cell apart, with the feet on
    /// the ground. Only the first if there is no way.
    pub fn path(&self, from: Vector, to: Vector) -> Vec<Vector> {
        self.path_through(from, to, |_| true)
            .unwrap_or_else(|| vec![self.snap(from).map_or(from, |start| self.feet(start))])
    }

    /// The same, but only through points that are `allowed`, wherever it starts.
    pub fn path_through(
        &self,
        from: Vector,
        to: Vector,
        allowed: impl Fn(Vector) -> bool,
    ) -> Option<Vec<Vector>> {
        let (start, goal) = (self.snap(from)?, self.snap(to)?);
        let flood = self.flood(&[start], UNREACHED - 1, Some(goal), allowed);
        if flood.steps[goal] == UNREACHED {
            return None;
        }
        let mut path = Vec::with_capacity(flood.steps[goal] as usize + 1);
        let mut place = goal;
        while place != start {
            path.push(self.feet(place));
            place = flood.parents[place] as usize;
        }
        path.push(self.feet(start));
        path.reverse();
        Some(path)
    }

    /// Edge length of a cell, in metres.
    pub fn cell(&self) -> f32 {
        self.cell
    }

    /// How many metres it is to walk to `to`, more or less, from any point.
    pub fn distances(&self, to: Vector) -> impl Fn(Vector) -> f32 {
        let ways = self.ways_to(to);
        move |from| ways.distance(from)
    }

    /// Every point within about `distance` metres of walking, on all floors.
    pub fn reachable(&self, from: Vector, distance: f32) -> impl Iterator<Item = Vector> {
        let limit = (distance / self.cell) as u32;
        let start = self.snap(from);
        let flood = self.flood(start.as_slice(), limit, None, |_| true);
        flood
            .steps
            .into_iter()
            .enumerate()
            .filter(|(_, steps)| *steps != UNREACHED)
            .map(|(place, _)| self.feet(place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::visible_point;
    use crate::fixtures::{CAMPUS, CONFIG, MAP, OFFICE};
    use crate::level::Level;

    fn nav(map: impl AsRef<[u8]>) -> Nav {
        let config = Config::parse(CONFIG).unwrap();
        let map = Map::parse(map.as_ref(), 1.0).unwrap();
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
            // The step is 0.2 m high.
            let on_step = (101.5..=102.5).contains(&point.x);
            assert!(
                (point.y - if on_step { 2.2 } else { 2.0 }).abs() < 1e-3,
                "{point}"
            );
            // The wall ends at z = -46. A body is 0.4 m in radius.
            assert!((point.x - 105.0).abs() > 0.6 || point.z > -45.6, "{point}");
        }
    }

    #[test]
    fn there_may_be_no_way() {
        let divided = ROOM.replace("\"half\": [0.2, 1.5, 2]", "\"half\": [0.2, 1.5, 9]");
        let from = Vector::new(101.0, 2.0, -48.0);
        let to = Vector::new(109.0, 2.0, -48.0);
        let both = divided.replace(
            "yaw_cdeg\": 0}",
            "yaw_cdeg\": 0}, {\"pos\": [109, 2, -48], \"yaw_cdeg\": 0}",
        );
        let both = nav(both);
        assert_eq!(both.path(from, to).len(), 1);
        assert!(both.reachable(from, 100.0).all(|point| point.x < 105.0));
        // Where nobody can ever be, the nearest place to it has to do.
        let path = nav(&divided).path(from, to);
        assert!((103.5..104.5).contains(&path[path.len() - 1].x));
    }

    #[test]
    fn huge_levels_get_larger_cells() {
        let nav = nav(ROOM.replace("\"half\": [5, 0.5, 3]", "\"half\": [3e38, 0.5, 3]"));
        assert_eq!((nav.width, nav.depth), (256, 1));
        let path = nav.path(Vector::ZERO, Vector::new(1e30, 0.0, 0.0));
        assert!(path.iter().all(|point| point.is_finite()));
    }

    /// Two floors, 3 m apart, the upper one over a part of the lower, and a table.
    fn house(ramp: &str) -> Nav {
        nav(format!(
            r#"{{"name": "house", "spawns": [{{"pos": [-4, 0, 4], "yaw_cdeg": 0}}],
            "boxes": [
                {{"center": [0, -0.5, 0], "half": [5, 0.5, 10]}},
                {{"center": [0, 2.9, -7], "half": [5, 0.1, 3]}},
                {{"center": [-3, 0.4, 7], "half": [1.5, 0.4, 1.5]}}
            ],
            "ramps": [{ramp}]}}"#
        ))
    }

    const RAMP: &str = r#"{"min": [2, 0, -4], "max": [5, 3, 4], "rise": "-z"}"#;
    const DOWNSTAIRS: Vector = Vector::new(-3.0, 0.0, -8.0);
    const UPSTAIRS: Vector = Vector::new(-3.0, 3.0, -8.0);

    #[test]
    fn paths_lead_from_floor_to_floor_over_a_ramp() {
        let nav = house(RAMP);
        for (from, to) in [(DOWNSTAIRS, UPSTAIRS), (UPSTAIRS, DOWNSTAIRS)] {
            let path = nav.path(from, to);
            assert!((path[0].y - from.y).abs() < 1e-3);
            assert!((path[path.len() - 1].y - to.y).abs() < 1e-3);
            for pair in path.windows(2) {
                assert!(flat_distance(pair[0], pair[1]) < 0.75);
                // A step, or 0.5 m of a slope of 3 in 8 on top of it.
                assert!((pair[0].y - pair[1].y).abs() < 0.5, "{pair:?}");
            }
            for point in path.iter().filter(|point| (0.1..2.9).contains(&point.y)) {
                assert!((2.0..=5.0).contains(&point.x) && point.z.abs() <= 4.0);
            }
        }
    }

    #[test]
    fn a_way_can_avoid_places() {
        let nav = house(RAMP);
        assert!(
            nav.path_through(DOWNSTAIRS, UPSTAIRS, |point| point.y < 1.0)
                .is_none()
        );
        let to = Vector::new(-4.0, 0.0, 2.0);
        let around = nav
            .path_through(DOWNSTAIRS, to, |point| {
                point.z < -4.0 || point.z > -2.0 || point.x > 0.0
            })
            .unwrap();
        assert!(around.len() > nav.path(DOWNSTAIRS, to).len());
    }

    #[test]
    fn too_steep_a_ramp_leads_nowhere() {
        // 3 m up within 2.9 m.
        let nav = house(r#"{"min": [2, 0, -4], "max": [5, 3, -1.1], "rise": "-z"}"#);
        assert!(nav.reachable(DOWNSTAIRS, 100.0).all(|point| point.y == 0.0));
        let nav = house(r#"{"min": [2, 0, -4], "max": [5, 3, -1], "rise": "-z"}"#);
        assert_eq!(nav.path(DOWNSTAIRS, UPSTAIRS).last().unwrap().y, 3.0);
    }

    #[test]
    fn a_point_belongs_to_the_floor_below_it() {
        let nav = house(RAMP);
        let height = |x, y, z| nav.feet(nav.snap(Vector::new(x, y, z)).unwrap()).y;
        assert_eq!(height(-3.0, 0.8, -8.0), 0.0);
        assert_eq!(height(-3.0, 3.9, -8.0), 3.0);
        // Over the edge of the upper floor, half-way down.
        assert_eq!(height(-3.0, 1.5, -3.5), 0.0);
        // Nobody walks onto the table, so it belongs to the floor around it.
        assert_eq!(height(-3.0, 0.8, 7.0), 0.0);
        assert!(nav.reachable(DOWNSTAIRS, 100.0).all(|point| {
            // Free of the table by more than the radius of a player.
            (point.x + 3.0).abs() > 1.9 || (point.z - 7.0).abs() > 1.9
        }));
    }

    #[test]
    fn every_spawn_is_within_walking_distance_of_every_other() {
        for json in [OFFICE, MAP, CAMPUS] {
            let nav = nav(json);
            let spawns = Map::parse(json, 1.0).unwrap().spawns;
            for from in &spawns {
                for to in &spawns {
                    let path = nav.path(from.pos.into(), to.pos.into());
                    for (point, spawn) in [(path[0], from), (path[path.len() - 1], to)] {
                        assert!(point.distance(spawn.pos.into()) < 0.6, "{from:?} to {to:?}");
                    }
                }
            }
        }
    }

    /// Whoever dies respawns as far as possible from the living. If that place could
    /// be watched from there, a lone enemy would never have to move again.
    #[test]
    fn nobody_sees_the_spawn_farthest_from_it_on_the_maps_of_the_rooms() {
        for json in [OFFICE, CAMPUS] {
            let config = Config::parse(CONFIG).unwrap();
            let map = Map::parse(json, 1.0).unwrap();
            let level = Level::new(map.colliders().unwrap());
            let nav = nav(json);
            let spawns: Vec<Vector> = map.spawns.iter().map(|spawn| spawn.pos.into()).collect();
            for place in 0..nav.places.len() {
                let feet = nav.feet(place);
                let distance = |spawn: &Vector| spawn.distance(feet);
                let farthest = spawns
                    .iter()
                    .max_by(|a, b| distance(a).total_cmp(&distance(b)))
                    .unwrap();
                let eye = feet + Vector::Y * config.eye_height;
                let seen = visible_point(eye, *farthest, &config, &level);
                assert!(seen.is_none(), "{farthest} is in sight of {feet}");
            }
        }
    }
}
