//! Tests of the map `office02`: what it promises to two sides.

#[path = "../examples/mapgen/office02.rs"]
mod generator;

use std::sync::LazyLock;

use rapier3d::prelude::Vector;

use crate::combat::visible_point;
use crate::fixtures::{HEADQUARTERS, config_with};
use crate::map::{Map, Rise, Zone};
use crate::plan::{Frame, Plan};
use crate::state::State;
use crate::{Sim, SimError};

/// Inner edges of the lot.
const LOT: [f32; 2] = [55.0, 30.0];
/// Where the car parks begin, and the outside of the building.
const CAR_PARK: f32 = 34.0;
const BUILDING: [f32; 2] = [22.0, 14.0];

static MAP: LazyLock<Map> = LazyLock::new(|| Map::parse(HEADQUARTERS, 1.0).unwrap());
/// As fast as in the game.
static SIM: LazyLock<Sim> =
    LazyLock::new(|| Sim::new(&config_with("move_speed", 10.5.into()), HEADQUARTERS).unwrap());

fn places() -> Vec<Vector> {
    let start = Vector::from(MAP.spawns[0].pos);
    SIM.nav.reachable(start, f32::MAX).collect()
}

fn zone(name: &str) -> &'static Zone {
    MAP.zones.iter().find(|zone| zone.name == name).unwrap()
}

/// The middle of the floor of a zone.
fn middle(name: &str) -> Vector {
    let Zone { min, max, .. } = zone(name);
    Vector::new((min[0] + max[0]) / 2.0, min[1], (min[2] + max[2]) / 2.0)
}

fn sees(from: Vector, to: Vector) -> bool {
    let eye = from + Vector::Y * SIM.config.eye_height;
    visible_point(eye, to, &SIM.config, &SIM.level).is_some()
}

fn length(path: &[Vector]) -> f32 {
    path.windows(2).map(|pair| pair[0].distance(pair[1])).sum()
}

#[test]
fn the_file_is_what_the_generator_writes() {
    assert!(
        generator::json().as_bytes() == HEADQUARTERS,
        "run `just mapgen`"
    );
}

#[test]
fn each_half_is_the_mirror_image_of_the_other() {
    let flip = |[x, y, z]: [f32; 3]| [0.0 - x, y, z];
    let bounds =
        |min: [f32; 3], max: [f32; 3]| ([-max[0], min[1], min[2]], [-min[0], max[1], max[2]]);
    for cuboid in &MAP.boxes {
        let mut image = cuboid.clone();
        image.center = flip(cuboid.center);
        assert!(MAP.boxes.contains(&image), "{cuboid:?}");
    }
    for ramp in &MAP.ramps {
        let mut image = ramp.clone();
        (image.min, image.max) = bounds(ramp.min, ramp.max);
        image.rise = match ramp.rise {
            Rise::PosX => Rise::NegX,
            Rise::NegX => Rise::PosX,
            along_z => along_z,
        };
        assert!(MAP.ramps.contains(&image), "{ramp:?}");
    }
    for spawn in &MAP.spawns {
        let mut image = spawn.clone();
        image.pos = flip(spawn.pos);
        image.yaw_cdeg = (36000 - spawn.yaw_cdeg) % 36000;
        image.side = spawn.side.map(|side| 1 - side);
        assert!(MAP.spawns.contains(&image), "{spawn:?}");
    }
    for (name, other) in [("objective", "objective"), ("extract_0", "extract_1")] {
        let Zone { min, max, .. } = zone(name);
        let image = zone(other);
        assert_eq!(bounds(*min, *max), (image.min, image.max));
    }
}

#[test]
fn each_side_has_four_spawns_at_its_end_of_the_lot() {
    for side in [0, 1] {
        let spawns = MAP.spawns.iter().filter(|spawn| spawn.side == Some(side));
        let sign = if side == 0 { -1.0 } else { 1.0 };
        assert_eq!(
            spawns
                .filter(|spawn| spawn.pos[0] * sign > CAR_PARK)
                .count(),
            4
        );
        assert!(middle(&format!("extract_{side}")).x * sign > CAR_PARK);
    }
    for count in 1..=8 {
        assert!(SIM.initial_state(count, 7).is_ok());
    }
    assert_eq!(SIM.initial_state(9, 7), Err(SimError::BadPlayerCount));
}

#[test]
fn every_floor_is_reached_on_foot_from_every_spawn() {
    let objective = middle("objective");
    let count = places().len();
    for spawn in &MAP.spawns {
        let start = Vector::from(spawn.pos);
        let path = SIM.nav.path(start, objective);
        assert!(path[0].distance(start) < 0.6);
        assert!(path[path.len() - 1].distance(objective) < 0.6);
        let slices = length(&path) / SIM.config.move_speed;
        println!("{start}: {:.0} m, {slices:.1} slices", length(&path));
        assert!((6.0..11.0).contains(&slices), "{slices}");
        // All that anybody reaches, so every room of every floor.
        assert_eq!(SIM.nav.reachable(start, f32::MAX).count(), count);
        for floor in [0.0, 4.0, 8.0] {
            let on_floor = SIM.nav.reachable(start, f32::MAX);
            let on_floor = on_floor
                .filter(|feet| (feet.y - floor).abs() < 0.05)
                .count();
            assert!(on_floor > 1500, "{on_floor} at {floor}");
        }
    }
}

#[test]
fn no_stairs_and_no_door_is_the_only_way() {
    let [start, end] = [middle("extract_0"), middle("objective")];
    let way = |allowed: &dyn Fn(Vector) -> bool| {
        let path = SIM.nav.path_through(start, end, allowed);
        path.map(|path| length(&path))
    };
    println!("shortest: {:?}", way(&|_| true));
    let is_on = |index: usize, feet: Vector| {
        let ramp = &MAP.ramps[index];
        let is_between =
            |axis: usize, value: f32| (ramp.min[axis]..=ramp.max[axis]).contains(&value);
        is_between(0, feet.x) && is_between(1, feet.y - 0.01) && is_between(2, feet.z)
    };
    // By any one flight of each storey, with all others closed.
    let flights = |floor: f32| {
        let ramps = MAP.ramps.iter().enumerate();
        ramps
            .filter(move |(_, ramp)| ramp.min[1] == floor)
            .map(|(index, _)| index)
    };
    assert_eq!((flights(0.0).count(), flights(4.0).count()), (6, 5));
    for lower in flights(0.0) {
        for upper in flights(4.0) {
            let closed = |index: usize| index != lower && index != upper;
            let length =
                way(&|feet| !(0..MAP.ramps.len()).any(|index| closed(index) && is_on(index, feet)));
            println!(
                "up {:?} and {:?}: {length:?}",
                MAP.ramps[lower].min, MAP.ramps[upper].min
            );
            assert!(length.is_some());
        }
    }
    // The three openings of the objective room.
    for open in [[-7.0, -8.75], [7.0, -8.75], [0.0, -4.4]] {
        let Zone { min, max, .. } = zone("objective");
        let is_closed = |feet: Vector| {
            let edge = 0.8;
            let near =
                |value: f32, axis: usize| (min[axis] - edge..=max[axis] + edge).contains(&value);
            let inside =
                |value: f32, axis: usize| (min[axis] + edge..=max[axis] - edge).contains(&value);
            feet.y > 7.9
                && near(feet.x, 0)
                && near(feet.z, 2)
                && !(inside(feet.x, 0) && inside(feet.z, 2))
                && (feet.x - open[0]).hypot(feet.z - open[1]) > 1.8
        };
        assert!(way(&|feet| !is_closed(feet)).is_some(), "{open:?}");
    }
}

#[test]
fn nobody_sees_from_one_car_park_into_the_other() {
    let places = places();
    let inside = |side: f32| {
        let is_in = move |feet: &&Vector| feet.x * side > CAR_PARK;
        places.iter().filter(is_in).step_by(7)
    };
    for from in inside(-1.0) {
        for to in inside(1.0) {
            assert!(!sees(*from, *to), "{to} from {from}");
        }
    }
}

#[test]
fn nobody_outside_a_car_park_sees_its_spawns() {
    for spawn in &MAP.spawns {
        let [x, y, z] = spawn.pos;
        let side = x.signum();
        for feet in places() {
            if feet.x * side < CAR_PARK {
                assert!(
                    !sees(feet, Vector::new(x, y, z)),
                    "{:?} from {feet}",
                    spawn.pos
                );
            }
        }
    }
}

/// Runs and jumps from `start` along `yaw` for some slices.
fn leap_out(start: Vector, yaw: i32) -> Vector {
    let mut state = State::decode(&SIM.initial_state(1, 0).unwrap()).unwrap();
    state.players[0].pos = start.into();
    state.players[0].yaw = yaw;
    let frame = Frame {
        forward: 1,
        jump: true,
        ..Frame::default()
    };
    let ticks = SIM.ticks_per_slice() as usize;
    let plan = Plan {
        windows: vec![],
        frames: vec![frame; ticks],
    };
    let mut bytes = state.encode();
    for _ in 0..3 {
        bytes = SIM.resolve(&bytes, &plan.encode()).unwrap().state;
    }
    State::decode(&bytes).unwrap().players[0].pos.into()
}

/// From each spawn of the first side out of its bay, by x and z.
const OUT: [[[f32; 2]; 4]; 4] = [
    [[-53.4, -7.0], [-53.4, -2.0], [-48.2, -2.0], [-48.2, -2.0]],
    [[-53.4, 7.0], [-53.4, 2.0], [-48.2, 2.0], [-48.2, 2.0]],
    [
        [-53.4, -21.0],
        [-53.4, -16.0],
        [-48.2, -16.0],
        [-48.2, -2.0],
    ],
    [[-53.4, 21.0], [-53.4, 16.0], [-48.2, 16.0], [-48.2, 2.0]],
];
/// On through the gate into the hall, up the stairs along the front, and over the atrium to
/// the objective room.
const UP: [([f32; 2], f32); 7] = [
    ([-32.5, 1.0], 0.0),
    ([-20.0, 1.0], 0.0),
    ([-20.0, 11.2], 0.0),
    ([-7.5, 11.2], 4.0),
    ([0.0, 11.2], 4.0),
    ([0.0, 0.0], 8.0),
    ([0.0, -9.0], 8.0),
];

#[test]
fn a_player_walks_from_every_spawn_to_the_objective() {
    for mirror in [1.0, -1.0] {
        for out in OUT {
            let mut state = State::decode(&SIM.initial_state(1, 0).unwrap()).unwrap();
            let [x, z] = out[0];
            state.players[0].pos = [x * mirror, 0.0, z];
            let walk = out.map(|point| (point, 0.0)).into_iter().chain(UP);
            for ([x, z], height) in walk {
                let target = Vector::new(x * mirror, height, z);
                for _ in 0..6 {
                    let player = &mut state.players[0];
                    let mut way = target - Vector::from(player.pos);
                    way.y = 0.0;
                    if way.length() < 0.2 {
                        break;
                    }
                    let yaw = libm::atan2f(-way.x, -way.z).to_degrees() * 100.0;
                    player.yaw = (yaw as i32).rem_euclid(36000);
                    let ticks = way.length() / (SIM.config.move_speed * SIM.config.dt);
                    let frame = Frame {
                        forward: 1,
                        ..Frame::default()
                    };
                    let plan = Plan {
                        windows: vec![],
                        frames: vec![frame; (ticks.ceil() as usize).min(60)],
                    };
                    let next = SIM.resolve(&state.encode(), &plan.encode()).unwrap().state;
                    state = State::decode(&next).unwrap();
                    state.players[0].banked = 0;
                }
                let end = Vector::from(state.players[0].pos);
                assert!(end.distance(target) < 0.4, "{end} instead of {target}");
            }
        }
    }
}

#[test]
fn nobody_leaves_the_lot() {
    let [x, z] = LOT;
    assert!(
        places()
            .iter()
            .all(|feet| feet.x.abs() < x && feet.z.abs() < z)
    );
    let apex = SIM.config.jump_velocity.powi(2) / (2.0 * SIM.config.gravity);
    let fence = 5.0;
    for cuboid in &MAP.boxes {
        let [cx, cy, cz] = cuboid.center;
        let [hx, hy, hz] = cuboid.half;
        // Nobody gets up to the crowns of trees.
        let is_high = cy - hy > 2.0;
        let is_near = cx.abs() + hx > x - 4.0 || cz.abs() + hz > z - 4.0;
        let top = cy + hy;
        // Whoever stands on it does not jump over the fence.
        assert!(
            is_high || !is_near || top == fence || top + apex + SIM.config.step_height < fence,
            "{cuboid:?}"
        );
    }
}

#[test]
fn nobody_jumps_out_of_a_window() {
    let [x, z] = BUILDING;
    let mut out = Vec::new();
    for feet in places().into_iter().filter(|feet| feet.y > 3.99) {
        let (dx, dz) = (x - feet.x.abs(), z - feet.z.abs());
        for (is_near, yaw) in [
            (dx < 1.5 && feet.x < 0.0, 9000),
            (dx < 1.5 && feet.x > 0.0, 27000),
            (dz < 1.5 && feet.z < 0.0, 0),
            (dz < 1.5 && feet.z > 0.0, 18000),
        ] {
            if is_near && (feet.y == 4.0 || feet.y == 8.0) {
                let end = leap_out(feet, yaw);
                if end.y < feet.y - 0.5 || end.y > feet.y + 1.2 {
                    out.push((feet, end));
                }
            }
        }
    }
    println!("{} jumps out, such as {:?}", out.len(), out.first());
    assert!(out.is_empty());
}

/// The longest level lines of sight at eye height that have nothing much in common.
fn lines(floor: f32) -> Vec<(Vector, Vector)> {
    let places: Vec<Vector> = places()
        .into_iter()
        .filter(|feet| (feet.y - floor).abs() < 0.05)
        .collect();
    let mut lines = Vec::new();
    for feet in places.iter().filter(|feet| {
        // One in four.
        (feet.x.abs() * 2.0) as i32 % 2 == 0 && (feet.z.abs() * 2.0) as i32 % 2 == 0
    }) {
        let eye = *feet + Vector::Y * SIM.config.eye_height;
        for step in 0..90 {
            let angle = (step as f32 * 2.0).to_radians();
            let ray = Vector::new(libm::cosf(angle), 0.0, libm::sinf(angle));
            // Upstairs, no farther than the building.
            let [x, z] = if floor > 0.0 { BUILDING } else { LOT };
            let edge = |ray: Vector| {
                let along = |ray: f32, at: f32, edge: f32| (edge * ray.signum() - at) / ray;
                along(ray.x, eye.x, x).min(along(ray.z, eye.z, z))
            };
            let free = |ray: Vector| {
                SIM.level
                    .cast_ray(eye, ray, 200.0)
                    .unwrap_or(200.0)
                    .min(edge(ray))
            };
            let (ahead, behind) = (free(ray), free(-ray));
            lines.push((*feet - ray * (behind - 0.5), *feet + ray * (ahead - 0.5)));
        }
    }
    let size = |(a, b): &(Vector, Vector)| a.distance(*b);
    lines.sort_by(|a, b| size(b).total_cmp(&size(a)));
    let mut picked: Vec<(Vector, Vector)> = Vec::new();
    for line in lines {
        let is_new = picked.iter().all(|other| {
            let same = line.0.distance(other.0).max(line.1.distance(other.1));
            let turned = line.0.distance(other.1).max(line.1.distance(other.0));
            same.min(turned) > 12.0
        });
        if is_new {
            picked.push(line);
        }
        if picked.len() == 24 {
            break;
        }
    }
    picked
}

/// The most metres along a line without a place within 4 m that hides a whole body from
/// both its ends.
fn exposed(places: &[Vector], (from, to): (Vector, Vector)) -> f32 {
    let steps = from.distance(to) as usize;
    let (mut run, mut longest) = (0, 0);
    for step in 0..=steps {
        let point = from.lerp(to, step as f32 / steps as f32);
        let near = places.iter().filter(|feet| feet.distance(point) < 4.0);
        let is_covered = near
            .into_iter()
            .any(|feet| !sees(from, *feet) && !sees(to, *feet));
        run = if is_covered { 0 } else { run + 1 };
        longest = longest.max(run);
    }
    longest as f32
}

#[test]
fn the_windows_overlook_the_lot() {
    let (upper, lower): (Vec<_>, Vec<_>) = places().into_iter().partition(|feet| feet.y > 2.0);
    for floor in [4.0, 8.0] {
        let at_a_window = |feet: &&Vector| {
            feet.y == floor
                && (BUILDING[0] - feet.x.abs() < 1.5 || BUILDING[1] - feet.z.abs() < 1.5)
        };
        let windows: Vec<Vector> = upper.iter().filter(at_a_window).copied().collect();
        let outside = lower
            .iter()
            .filter(|feet| feet.x.abs() > 23.0 || feet.z.abs() > 15.0)
            .step_by(16);
        let (mut seen, mut count, mut farthest) = (0, 0, 0.0_f32);
        for feet in outside {
            count += 1;
            let watched = windows
                .iter()
                .step_by(3)
                .filter(|window| sees(**window, *feet));
            let distance = watched
                .map(|window| window.distance(*feet))
                .fold(0.0, f32::max);
            seen += usize::from(distance > 0.0);
            farthest = farthest.max(distance);
        }
        println!("from {floor}: {seen} of {count} places outside, up to {farthest:.0} m");
        assert!(farthest > 40.0 && seen < count);
    }
}

#[test]
fn long_lines_have_cover_along_them() {
    let places = places();
    let (mut worst, mut longest) = (0.0_f32, 0.0_f32);
    for floor in [0.0, 4.0, 8.0] {
        println!("at {floor}");
        for line in lines(floor) {
            let exposed = exposed(&places, line);
            println!(
                "  {:5.1} m from {:6.1} {:6.1} to {:6.1} {:6.1}, {exposed} m exposed",
                line.0.distance(line.1),
                line.0.x,
                line.0.z,
                line.1.x,
                line.1.z
            );
            worst = worst.max(exposed);
            longest = longest.max(line.0.distance(line.1));
        }
    }
    println!("{worst} m exposed, {longest} m long");
    // The longest run is across the lanes in front of the building.
    assert!(worst <= 60.0 && longest < 85.0);
}
