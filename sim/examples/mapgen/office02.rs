//! The map `office02`: an office building of three storeys in a landscaped lot, for two
//! sides, with three wide lanes between them. X points east, z south, y up, in metres.
//!
//! Everything is given for the western half and mirrored at the plane x = 0, or lies
//! across that plane and is its own mirror image.

use std::fmt::Write;

/// From and to along an axis.
type Span = [f64; 2];

struct Solid {
    kind: &'static str,
    x: Span,
    y: Span,
    z: Span,
}

struct Ramp {
    x: Span,
    y: Span,
    z: Span,
    rise: &'static str,
}

#[derive(Default)]
struct Builder {
    boxes: Vec<Solid>,
    ramps: Vec<Ramp>,
}

fn mirrored([from, to]: Span) -> Span {
    [-to, -from]
}

impl Builder {
    /// A box in the western half, and its mirror image.
    fn both(&mut self, kind: &'static str, x: Span, y: Span, z: Span) {
        assert!(x[1] <= 0.0, "{x:?} is not in the western half");
        self.boxes.push(Solid { kind, x, y, z });
        let x = mirrored(x);
        self.boxes.push(Solid { kind, x, y, z });
    }

    /// A box across the middle that reaches `half` to both sides.
    fn mid(&mut self, kind: &'static str, half: f64, y: Span, z: Span) {
        let x = [-half, half];
        self.boxes.push(Solid { kind, x, y, z });
    }

    fn stairs(&mut self, x: Span, y: Span, z: Span, rise: &'static str) {
        self.ramps.push(Ramp { x, y, z, rise });
        if x[0] != -x[1] {
            let x = mirrored(x);
            let rise = match rise {
                "+x" => "-x",
                "-x" => "+x",
                along_z => along_z,
            };
            self.ramps.push(Ramp { x, y, z, rise });
        }
    }

    /// A car whose middle is at `x`, `z`, parked along x.
    fn car(&mut self, x: f64, z: f64) {
        self.both("car", around(x, 4.4), [0.0, 0.95], around(z, 1.9));
        self.both("glass", around(x, 2.2), [0.95, 1.45], around(z, 1.6));
    }

    fn tree(&mut self, x: f64, z: f64) {
        self.both("furniture", around(x, 0.5), [0.0, 2.6], around(z, 0.5));
        self.both("foliage", around(x, 2.8), [2.6, 5.2], around(z, 2.8));
    }
}

fn around(middle: f64, size: f64) -> Span {
    [middle - size / 2.0, middle + size / 2.0]
}

/// Thickness of a wall, and of a rail.
const WALL: f64 = 0.4;
const RAIL: f64 = 0.2;
/// The storeys from floor to ceiling.
const GROUND: Span = [0.0, 3.7];
const FIRST: Span = [4.0, 7.7];
const SECOND: Span = [8.0, 11.5];
/// Rails inside. They hide the lower half of a body, and one can jump over them.
const FIRST_RAIL: Span = [4.0, 5.0];
const SECOND_RAIL: Span = [8.0, 9.0];
/// The top of the windowless wall of the ground floor, and the parapet of the roof deck.
/// Only the head shows over them, and nobody jumps over one from the floor.
const FIRST_SILL: f64 = 5.25;
const PARAPET: Span = [6.6, 9.25];
/// Cover comes in two heights: one that a head shows over, and one that hides everything.
const LOW: f64 = 1.2;
const HIGH: f64 = 2.6;

/// The file of the map.
pub fn json() -> String {
    let mut map = Builder::default();
    ground(&mut map);
    shell(&mut map);
    slabs(&mut map);
    stairs(&mut map);
    rails(&mut map);
    hall(&mut map);
    first_floor(&mut map);
    second_floor(&mut map);
    car_park(&mut map);
    lanes(&mut map);
    write(&map)
}

fn ground(map: &mut Builder) {
    let y = [-1.0, 0.0];
    map.both("asphalt", [-55.0, -34.0], y, [-30.0, 30.0]);
    map.both("paving", [-34.0, -22.0], y, [-14.0, 14.0]);
    map.mid("floor", 22.0, y, [-14.0, 14.0]);
    map.mid("paving", 34.0, y, [14.0, 20.0]);
    map.mid("grass", 34.0, y, [20.0, 30.0]);
    map.mid("asphalt", 34.0, y, [-30.0, -14.0]);
    // Around the lot.
    let y = [-1.0, 5.0];
    map.mid("fence", 56.0, y, [30.0, 31.0]);
    map.mid("fence", 56.0, y, [-31.0, -30.0]);
    map.both("fence", [-56.0, -55.0], y, [-30.0, 30.0]);
}

/// The outer walls: closed on the ground but for an entrance of 8 m on every side, a band
/// of windows on the first floor, and a parapet around the roof deck.
fn shell(map: &mut Builder) {
    let closed = [0.0, FIRST_SILL];
    let lintel = [GROUND[1], FIRST_SILL];
    for wall in [[13.6, 14.0], [-14.0, -13.6]] {
        map.both("wall", [-22.0, -4.0], closed, wall);
        map.mid("wall", 4.0, lintel, wall);
        map.mid("wall", 22.0, PARAPET, wall);
        // Between the windows.
        map.both(
            "wall",
            [-22.1, -21.4],
            [0.0, 9.25],
            around(wall[0] + 0.2, 0.6),
        );
        map.both(
            "wall",
            around(-11.0, 0.6),
            [0.0, 9.25],
            around(wall[0] + 0.2, 0.6),
        );
    }
    let end = [-22.0, -21.6];
    map.both("wall", end, closed, [-13.6, -4.0]);
    map.both("wall", end, closed, [4.0, 13.6]);
    map.both("wall", end, lintel, [-4.0, 4.0]);
    map.both("wall", end, PARAPET, [-13.6, 13.6]);
    for z in [-4.3, 4.3] {
        map.both("wall", around(-21.8, 0.6), [0.0, 9.25], around(z, 0.6));
    }
}

/// The upper floors, around the atrium and the stairs.
fn slabs(map: &mut Builder) {
    let y = [GROUND[1], FIRST[0]];
    map.mid("floor", 21.6, y, [-9.6, -1.0]);
    map.both("floor", [-21.6, -6.6], y, [-1.0, 8.6]);
    map.mid("floor", 21.6, y, [8.6, 9.6]);
    for z in [[-13.6, -9.6], [9.6, 13.6]] {
        map.mid("floor", 11.5, y, z);
        map.both("floor", [-21.6, -18.5], y, z);
    }

    let y = [FIRST[1], SECOND[0]];
    map.mid("floor", 21.6, y, [-13.6, -8.6]);
    map.both("floor", [-21.6, -16.6], y, [-8.6, -1.6]);
    map.mid("floor", 12.6, y, [-8.6, -1.6]);
    map.mid("floor", 21.6, y, [-1.6, 1.0]);
    map.both("floor", [-21.6, -6.6], y, [1.0, 1.6]);
    map.both("floor", [-21.6, -16.6], y, [1.6, 8.6]);
    map.both("floor", [-12.6, -6.6], y, [1.6, 8.6]);
    map.mid("floor", 21.6, y, [8.6, 13.6]);
}

/// All of them are 4 m wide and open to the side.
fn stairs(map: &mut Builder) {
    let (lower, upper) = ([0.0, 4.0], [4.0, 8.0]);
    // Along the back and the front of the hall, and a pair in the atrium.
    map.stairs([-18.5, -11.5], lower, [-13.6, -9.6], "+x");
    map.stairs([-18.5, -11.5], lower, [9.6, 13.6], "+x");
    map.stairs([-6.5, -2.5], lower, [-1.0, 8.5], "-z");
    // Two on each deck, and one over the atrium.
    map.stairs([-16.6, -12.6], upper, [-8.6, -1.6], "-z");
    map.stairs([-16.6, -12.6], upper, [1.6, 8.6], "+z");
    map.stairs([-2.0, 2.0], upper, [1.0, 8.6], "-z");
}

fn rails(map: &mut Builder) {
    // Around the atrium.
    let edge = [-6.8, -6.6];
    map.both("wall", edge, FIRST_RAIL, [-1.2, 8.8]);
    map.mid("wall", 2.5, FIRST_RAIL, [-1.2, -1.0]);
    map.both("wall", [-6.6, -2.0], FIRST_RAIL, [8.6, 8.8]);
    map.both("wall", edge, SECOND_RAIL, [0.8, 8.8]);
    map.both("wall", [-6.6, -2.0], SECOND_RAIL, [0.8, 1.0]);
    map.mid("wall", 6.6, SECOND_RAIL, [8.6, 8.8]);
    // Over the stairs from the hall.
    for (inner, z) in [(-9.5, [-13.6, -9.4]), (9.5, [9.4, 13.6])] {
        map.both("wall", [-18.5, -11.5], FIRST_RAIL, around(inner, RAIL));
        map.both("wall", [-18.7, -18.5], FIRST_RAIL, z);
    }
    // Over those from deck to deck.
    for (z, low) in [([-8.6, -1.4], -1.5), ([1.4, 8.6], 1.5)] {
        map.both("wall", [-16.8, -16.6], SECOND_RAIL, z);
        map.both("wall", [-12.6, -12.4], SECOND_RAIL, z);
        map.both("wall", [-16.6, -12.6], SECOND_RAIL, around(low, RAIL));
    }
}

/// The ground floor: one hall from end to end.
fn hall(map: &mut Builder) {
    // The core in the middle keeps the two entrances apart: past it on either side.
    map.mid("partition", 2.5, GROUND, [-4.5, 4.5]);
    for (x, z) in [(-17.0, -6.0), (-17.0, 6.0), (-10.5, -6.0), (-10.5, 6.0)] {
        map.both("wall", around(x, 1.0), GROUND, around(z, 1.0));
    }
    map.both("furniture", [-14.8, -12.6], [0.0, LOW], [-1.2, 1.2]);
    map.mid("furniture", 1.2, [0.0, LOW], [-9.2, -7.6]);
}

/// Open decks on both sides of the atrium, and one behind it.
fn first_floor(map: &mut Builder) {
    let at = |height: f64| [4.0, 4.0 + height];
    for z in [-3.0, 12.9] {
        map.both("wall", around(-8.6, 0.8), FIRST, around(z, 0.8));
    }
    map.both("furniture", [-5.4, -3.6], at(LOW), [-7.4, -5.8]);
    map.mid("furniture", 1.2, at(2.2), [-10.6, -9.4]);
    map.both("furniture", [-11.2, -9.6], at(LOW), [2.6, 4.4]);
    map.both("furniture", [-19.9, -18.5], at(LOW), [-0.9, 0.9]);
}

/// The roof deck, with the objective room.
fn second_floor(map: &mut Builder) {
    let at = |height: f64| [8.0, 8.0 + height];
    // An opening of 5.5 m to each side, and one of 7 m to the stairs of the atrium.
    for z in [[-13.6, -11.5], [-6.0, -4.2]] {
        map.both("partition", [-7.2, -6.8], SECOND, z);
    }
    map.both("partition", [-6.8, -3.5], SECOND, around(-4.4, WALL));
    map.mid("wall", 7.2, [11.5, 11.8], [-14.0, -4.2]);
    map.both("furniture", [-4.8, -3.2], at(LOW), [-8.0, -6.4]);
    map.both("furniture", [-5.6, -4.0], at(2.2), [-12.8, -11.2]);
    // On the deck.
    map.both("foliage", [-11.0, -9.2], at(LOW), [-2.0, -0.6]);
    map.both("foliage", [-20.0, -18.8], at(LOW), [-6.0, -3.6]);
    map.both("foliage", [-20.0, -18.8], at(LOW), [3.6, 6.0]);
    map.both("foliage", [-10.8, -9.2], at(LOW), [10.4, 12.0]);
}

fn car_park(map: &mut Builder) {
    // Four bays with a spawn in each, behind a van. See `SPAWNS`.
    for z in [-14.0, 0.0, 14.0] {
        map.both("fence", [-55.0, -49.0], [0.0, HIGH], around(z, 0.3));
    }
    for [x, z] in SPAWNS {
        map.both("car", [x + 1.8, x + 4.0], [0.0, HIGH], around(z, 6.0));
    }
    // A wall with a gate to each of the three lanes.
    for z in [[-30.0, -26.0], [-17.0, -4.0], [4.0, 17.0], [26.0, 30.0]] {
        map.both("fence", [-34.2, -33.8], [0.0, 3.0], z);
    }
    map.car(-41.0, -13.0);
    map.car(-41.0, -15.8);
    map.both("car", [-43.8, -38.3], [0.0, HIGH], [12.6, 14.8]);
    map.both("furniture", [-38.6, -37.0], [0.0, LOW], [-3.8, -2.2]);
}

/// The two lanes outside, and the forecourts where they meet the one through the hall.
///
/// In each lane a block at the building and one at the fence, in the middle, reach just as
/// far as each other. So one crosses from side to side twice, and no line goes through.
fn lanes(map: &mut Builder) {
    // In front of the building.
    map.both("foliage", [-15.5, -12.5], [0.0, HIGH], [14.0, 22.0]);
    map.mid("fence", 3.0, [0.0, 3.0], [22.0, 30.0]);
    map.both("foliage", [-26.0, -23.0], [0.0, LOW], [21.0, 22.2]);
    map.both("furniture", [-9.0, -7.0], [0.0, LOW], [24.6, 26.4]);
    map.tree(-28.5, 27.0);
    // Behind it.
    map.both("metal", [-15.5, -12.5], [0.0, HIGH], [-22.0, -14.0]);
    map.mid("fence", 3.0, [0.0, 3.0], [-30.0, -22.0]);
    map.both("furniture", [-26.0, -23.0], [0.0, LOW], [-22.6, -21.4]);
    map.both("car", [-9.2, -7.0], [0.0, HIGH], [-28.6, -24.0]);
    // The forecourt.
    map.both("metal", [-29.5, -26.5], [0.0, HIGH], [-12.0, -9.6]);
    map.both("foliage", [-29.2, -27.6], [0.0, LOW], [-4.0, -1.0]);
    map.both("foliage", [-29.5, -26.5], [0.0, LOW], [8.6, 10.2]);
}

/// The x and z of the spawns of the western side.
const SPAWNS: [[f64; 2]; 4] = [[-53.4, -7.0], [-53.4, 7.0], [-53.4, -21.0], [-53.4, 21.0]];

/// Named boxes, of the western half where there are two.
const OBJECTIVE: [Span; 3] = [[-6.8, 6.8], [8.0, 11.0], [-13.4, -4.6]];
const EXTRACT: [Span; 3] = [[-48.0, -39.5], [0.0, 3.0], [-4.5, 4.5]];

fn point(values: [f64; 3]) -> String {
    // Centres and halves of bounds in centimetres have no more digits than this. Adding
    // zero turns -0 into 0.
    let values = values.map(|value| ((value * 1e4).round() / 1e4 + 0.0).to_string());
    format!("[{}]", values.join(", "))
}

fn write(map: &Builder) -> String {
    let mut spawns = Vec::new();
    for [x, z] in SPAWNS {
        // Along its van to the end where one walks out, towards the middle of the lot.
        let yaw = if z < 0.0 { 18000 } else { 0 };
        for (side, x, yaw) in [(0, x, yaw), (1, -x, (36000 - yaw) % 36000)] {
            let pos = point([x, 0.0, z]);
            spawns.push(format!(
                r#"{{"pos": {pos}, "yaw_cdeg": {yaw}, "side": {side}}}"#
            ));
        }
    }
    let [x, y, z] = EXTRACT;
    let zones = [
        ("objective", OBJECTIVE),
        ("extract_0", EXTRACT),
        ("extract_1", [mirrored(x), y, z]),
    ]
    .map(|(name, [x, y, z])| {
        let (min, max) = (point([x[0], y[0], z[0]]), point([x[1], y[1], z[1]]));
        format!(r#"{{"name": "{name}", "min": {min}, "max": {max}}}"#)
    });
    let boxes: Vec<_> = map
        .boxes
        .iter()
        .map(|Solid { kind, x, y, z }| {
            let center = point([x, y, z].map(|span| (span[0] + span[1]) / 2.0));
            let half = point([x, y, z].map(|span| (span[1] - span[0]) / 2.0));
            format!(r#"{{"center": {center}, "half": {half}, "kind": "{kind}"}}"#)
        })
        .collect();
    let ramps: Vec<_> = map
        .ramps
        .iter()
        .map(|Ramp { x, y, z, rise }| {
            let (min, max) = (point([x[0], y[0], z[0]]), point([x[1], y[1], z[1]]));
            format!(r#"{{"min": {min}, "max": {max}, "rise": "{rise}", "kind": "stairs"}}"#)
        })
        .collect();

    let mut json = String::from("{\n  \"name\": \"office02\"");
    for (key, lines) in [
        ("spawns", &spawns[..]),
        ("zones", &zones),
        ("boxes", &boxes),
        ("ramps", &ramps),
    ] {
        let lines = lines.join(",\n    ");
        write!(json, ",\n  \"{key}\": [\n    {lines}\n  ]").expect("a string takes everything");
    }
    json + "\n}\n"
}
