//! The map `office02`: an office building of three storeys in a landscaped lot, for two
//! sides. X points east, z south, y up, in metres.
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

    /// The parts of a wall along x, at `z`, that its openings leave.
    fn walls_x(&mut self, y: Span, z: f64, parts: &[Span]) {
        for x in parts {
            self.both("partition", *x, y, around(z, WALL));
        }
    }

    /// The same along z.
    fn walls_z(&mut self, y: Span, x: f64, parts: &[Span]) {
        for z in parts {
            self.both("partition", around(x, WALL), y, *z);
        }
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

    /// A parked car whose middle is at `x`, `z`.
    fn car(&mut self, x: f64, z: f64, is_along_x: bool) {
        let sizes = |along: f64, across: f64| {
            if is_along_x {
                (along, across)
            } else {
                (across, along)
            }
        };
        let (dx, dz) = sizes(4.4, 1.9);
        self.both("car", around(x, dx), [0.0, 0.95], around(z, dz));
        let (dx, dz) = sizes(2.2, 1.6);
        self.both("glass", around(x, dx), [0.95, 1.45], around(z, dz));
    }

    fn tree(&mut self, x: f64, z: f64) {
        self.both("furniture", around(x, 0.5), [0.0, 2.6], around(z, 0.5));
        self.both("foliage", around(x, 2.8), [2.6, 5.2], around(z, 2.8));
    }

    /// A hedge, which a standing player's head shows over.
    fn hedge(&mut self, y: f64, x: Span, z: Span) {
        self.both("foliage", x, [y, y + 1.2], z);
    }
}

fn around(middle: f64, size: f64) -> Span {
    [middle - size / 2.0, middle + size / 2.0]
}

/// Thickness of a wall, and of a rail.
const WALL: f64 = 0.4;
/// The storeys from floor to ceiling.
const GROUND: Span = [0.0, 3.7];
const FIRST: Span = [4.0, 7.7];
const SECOND: Span = [8.0, 11.5];
/// Rails inside. They hide the lower half of a body, and one can jump over them.
const FIRST_RAIL: Span = [4.0, 5.0];
const SECOND_RAIL: Span = [8.0, 9.0];
/// The parts of the outer walls between the windows of two storeys. They end as sills
/// and parapets that only the head shows over, and that nobody jumps over from the floor.
const FIRST_SILL: Span = [2.6, 5.25];
const SECOND_SILL: Span = [6.6, 9.25];
const EAVES: Span = [10.6, 11.8];

/// The file of the map.
pub fn json() -> String {
    let mut map = Builder::default();
    ground(&mut map);
    shell(&mut map);
    slabs(&mut map);
    stairs(&mut map);
    ground_floor(&mut map);
    first_floor(&mut map);
    second_floor(&mut map);
    car_park(&mut map);
    forecourt(&mut map);
    garden(&mut map);
    yard(&mut map);
    write(&map)
}

fn ground(map: &mut Builder) {
    let y = [-1.0, 0.0];
    map.both("asphalt", [-55.0, -34.0], y, [-30.0, 30.0]);
    map.both("paving", [-34.0, -22.0], y, [-14.0, 14.0]);
    map.mid("floor", 22.0, y, [-14.0, 14.0]);
    // The promenade along the front, and the plaza.
    map.mid("paving", 34.0, y, [14.0, 17.0]);
    map.mid("paving", 8.0, y, [17.0, 30.0]);
    map.both("grass", [-34.0, -8.0], y, [17.0, 30.0]);
    map.mid("asphalt", 34.0, y, [-24.0, -14.0]);
    map.mid("grass", 34.0, y, [-30.0, -24.0]);
    // Around the lot.
    let y = [-1.0, 5.0];
    map.mid("fence", 56.0, y, [30.0, 31.0]);
    map.mid("fence", 56.0, y, [-31.0, -30.0]);
    map.both("fence", [-56.0, -55.0], y, [-30.0, 30.0]);
}

/// The outer walls and the roof.
fn shell(map: &mut Builder) {
    // The front, with the doors to the atrium and to the open stairs.
    let front = around(14.0, WALL);
    map.both("wall", [-22.2, -12.5], [0.0, 1.0], front);
    map.both("wall", [-10.5, -4.0], [0.0, 1.0], front);
    map.mid("wall", 1.0, [0.0, 2.6], front);
    map.mid("wall", 22.2, FIRST_SILL, front);
    map.mid("wall", 22.2, SECOND_SILL, front);
    map.mid("wall", 13.4, EAVES, front);
    // The back, with the door to the stairwell and the wide one to the terrace.
    let back = around(-14.0, WALL);
    map.both("wall", [-22.2, -11.5], [0.0, 9.25], back);
    map.both("wall", [-9.5, -1.5], [0.0, 1.0], back);
    map.mid("wall", 11.5, FIRST_SILL, back);
    map.mid("wall", 11.5, SECOND_SILL, back);
    map.mid("wall", 22.2, EAVES, back);
    // The end, with the main entrance and the fire door.
    let end = around(-22.0, WALL);
    map.both("wall", end, [0.0, 2.6], [-13.8, -11.5]);
    map.both("wall", end, [0.0, 1.0], [-9.5, -2.0]);
    map.both("wall", end, [0.0, 1.0], [2.0, 13.8]);
    map.both("wall", end, FIRST_SILL, [-13.8, 13.8]);
    map.both("wall", end, SECOND_SILL, [-13.8, 13.8]);
    map.both("wall", end, EAVES, [-13.8, 3.2]);
    // Fins between the windows. In front of the terrace they end at the parapet.
    let fin = |middle: f64| around(middle, 0.6);
    let (low, high) = ([0.0, 9.25], [0.0, 11.8]);
    for (x, z, y) in [
        (-22.0, 14.0, low),
        (-17.5, 14.0, low),
        (-13.2, 14.0, high),
        (-8.0, 14.0, high),
        (-4.3, 14.0, high),
        (-22.0, -14.0, high),
        (-11.8, -14.0, high),
        (-8.0, -14.0, high),
        (-4.5, -14.0, high),
        (-22.0, -4.3, high),
        (-22.0, 3.2, high),
    ] {
        map.both("wall", fin(x), y, fin(z));
    }
    map.mid("wall", 0.25, [2.6, 11.8], fin(14.0));

    map.mid("wall", 21.8, [11.5, 11.8], [-13.8, 3.2]);
    map.mid("wall", 13.4, [11.5, 11.8], [3.2, 13.8]);
}

/// The floors of the upper storeys, around the stairs and the atrium.
fn slabs(map: &mut Builder) {
    let y = [3.7, 4.0];
    map.mid("floor", 21.8, y, [12.0, 13.8]);
    map.both("floor", [-21.8, -10.7], y, [4.0, 12.0]);
    map.both("floor", [-8.2, -5.5], y, [4.0, 12.0]);
    map.mid("floor", 5.5, y, [11.0, 12.0]);
    map.both("floor", [-21.8, -5.5], y, [-3.5, 4.0]);
    map.mid("floor", 21.8, y, [-11.5, -3.5]);
    map.mid("floor", 12.0, y, [-13.8, -11.5]);

    let y = [7.7, 8.0];
    map.mid("floor", 21.8, y, [12.0, 13.8]);
    map.mid("floor", 5.5, y, [11.5, 12.0]);
    map.both("floor", [-21.8, -13.0], y, [3.0, 12.0]);
    map.both("floor", [-13.0, -10.7], y, [3.0, 4.0]);
    map.both("floor", [-10.7, -5.5], y, [3.0, 12.0]);
    map.mid("floor", 21.8, y, [-9.2, 3.0]);
    map.both("floor", [-21.8, -20.0], y, [-11.4, -9.2]);
    map.mid("floor", 12.0, y, [-11.4, -9.2]);
    map.mid("floor", 21.8, y, [-13.8, -11.4]);
}

fn stairs(map: &mut Builder) {
    let (lower, upper) = ([0.0, 4.0], [4.0, 8.0]);
    // The stairwell in the corner at the back, walled in.
    map.stairs([-20.0, -12.0], lower, [-13.8, -11.6], "+x");
    map.stairs([-20.0, -12.0], upper, [-11.4, -9.2], "-x");
    map.both("partition", [-20.0, -12.0], [0.0, 9.0], [-11.6, -11.4]);
    map.both("wall", [-12.2, -12.0], SECOND_RAIL, [-11.4, -9.2]);
    // The open stairs next to the atrium.
    map.stairs([-10.6, -8.2], lower, [4.0, 12.0], "+z");
    map.stairs([-13.0, -10.8], upper, [4.0, 12.0], "-z");
    map.both("partition", [-10.8, -10.6], [4.0, 9.0], [4.0, 12.0]);
    map.both("wall", [-10.6, -8.2], FIRST_RAIL, [3.8, 4.0]);
    map.both("wall", [-13.0, -10.8], SECOND_RAIL, [12.0, 12.2]);
    // The two in the atrium.
    map.stairs([-2.0, 2.0], lower, [-3.5, 6.0], "-z");
    map.stairs([-1.5, 1.5], upper, [3.0, 11.0], "-z");
}

fn ground_floor(map: &mut Builder) {
    let y = GROUND;
    // Between the wing and the middle.
    map.walls_z(y, -8.0, &[[-13.8, -11.0], [-9.5, -2.0], [2.0, 13.8]]);
    map.walls_x(y, -9.0, &[[-21.8, -18.0], [-16.0, -8.2]]);
    map.walls_x(y, -4.0, &[[-21.8, -20.0], [-18.0, -12.0], [-10.0, -8.2]]);
    map.walls_z(y, -15.0, &[[-8.8, -7.5], [-5.5, -4.2]]);
    map.walls_x(y, 4.0, &[[-21.8, -20.0], [-18.0, -13.0]]);
    map.walls_z(y, -17.5, &[[4.2, 11.0], [13.0, 13.8]]);
    map.walls_z(y, -13.2, &[[4.2, 7.0], [9.0, 13.8]]);
    // Between the kitchen and the atrium.
    map.walls_x(y, -6.0, &[[-7.8, -6.5]]);
    map.mid("partition", 4.5, y, around(-6.0, WALL));

    // Lobby.
    map.both("furniture", [-18.0, -16.8], [0.0, 1.1], [-1.5, 1.5]);
    map.both("furniture", [-15.5, -13.5], [0.0, 0.45], [2.8, 3.6]);
    map.both("wall", [-13.2, -12.6], y, [-3.0, -2.4]);
    // Atrium.
    for z in [-3.3, 11.2] {
        map.both("wall", around(-5.5, 0.5), y, around(z, 0.5));
    }
    map.hedge(0.0, [-5.0, -3.2], [7.5, 9.5]);
    map.mid("furniture", 1.5, [0.0, 1.1], [8.6, 9.4]);
    map.both("furniture", [-4.4, -3.8], [0.0, 0.45], [-1.0, 1.5]);
    // Kitchen.
    map.mid("furniture", 3.0, [0.0, 1.1], [-8.4, -7.6]);
    map.both("metal", [-7.8, -7.0], [0.0, 2.2], [-9.3, -7.0]);
    // Ends the line from fire door to fire door.
    map.mid("metal", 0.6, [0.0, 2.2], [-12.0, -9.4]);
    map.both("furniture", [-5.0, -3.6], [0.0, 0.75], [-11.6, -10.2]);
    // Server room and mail room.
    map.both("metal", [-12.8, -8.2], [0.0, 2.2], [-7.2, -6.4]);
    map.both("furniture", [-20.3, -17.0], [0.0, 2.0], [-7.0, -6.4]);
    // Meeting rooms.
    map.both("furniture", [-20.7, -19.1], [0.0, 0.75], [7.0, 10.2]);
    map.both("furniture", [-16.0, -14.6], [0.0, 0.75], [10.2, 11.6]);
}

fn first_floor(map: &mut Builder) {
    let y = FIRST;
    let at = |height: f64| [4.0, 4.0 + height];
    map.walls_z(y, -8.0, &[[-13.8, -12.5], [-10.5, -3.0], [3.0, 12.0]]);
    map.walls_x(y, -9.0, &[[-21.8, -11.5], [-9.5, -8.2]]);
    map.walls_x(y, -6.0, &[[-7.8, -7.0]]);
    map.mid("partition", 5.0, y, around(-6.0, WALL));
    // The print room, between the stairwell and the way to the gallery.
    map.walls_z(y, -13.0, &[[-8.8, -7.5], [-5.5, -3.3]]);
    map.walls_x(y, -3.5, &[[-12.8, -12.0], [-10.0, -8.2]]);
    // A meeting room between the desks and the open stairs.
    map.walls_z(y, -16.5, &[[5.0, 7.0], [9.0, 10.5]]);
    map.walls_x(y, 5.2, &[[-16.3, -13.0]]);
    map.walls_x(y, 10.3, &[[-16.3, -15.5], [-13.5, -13.0]]);

    // Around the atrium. The gap is the short way down.
    let rail = around(-5.5, 0.2);
    map.both("wall", rail, FIRST_RAIL, [-3.6, 6.0]);
    map.both("wall", rail, FIRST_RAIL, [8.0, 11.1]);
    map.both("wall", [-5.4, -2.0], FIRST_RAIL, [-3.6, -3.4]);
    map.both("wall", [-5.4, -1.5], FIRST_RAIL, [10.9, 11.1]);

    // Desks on both sides of a screen.
    for z in [-5.0, 1.0, 7.5] {
        map.both("furniture", [-20.4, -17.6], at(1.35), around(z, 0.2));
        map.both("furniture", [-20.4, -17.6], at(0.75), around(z, 1.6));
    }
    map.both("furniture", [-15.6, -15.4], at(1.35), [-7.0, -4.0]);
    map.both("furniture", [-15.2, -14.4], at(0.75), [7.0, 8.6]);
    map.both("furniture", [-11.0, -9.4], at(0.8), [-0.8, 0.8]);
    // Lounge.
    map.both("furniture", [-4.2, -3.6], at(2.0), [-13.0, -10.0]);
    map.mid("furniture", 1.4, at(0.75), [-9.4, -8.2]);
}

fn second_floor(map: &mut Builder) {
    let y = SECOND;
    let at = |height: f64| [8.0, 8.0 + height];
    // The objective room: a door to each side, and one to the stairs of the atrium.
    map.walls_z(y, -6.0, &[[-11.7, -8.5], [-6.5, -2.8]]);
    map.mid("partition", 5.8, y, [-11.7, -11.3]);
    map.walls_x(y, -3.0, &[[-5.8, -4.5]]);
    map.both("wall", [-4.5, -1.5], SECOND_RAIL, around(-3.0, WALL));
    map.both("furniture", [-4.6, -3.2], at(1.1), [-5.6, -4.8]);
    map.both("furniture", [-3.8, -3.2], at(2.0), [-11.3, -9.6]);

    // Offices.
    map.walls_x(y, -9.0, &[[-20.0, -12.0], [-10.0, -9.3]]);
    map.walls_z(y, -9.5, &[[-8.8, -6.0], [-4.0, -0.8]]);
    map.walls_z(y, -15.5, &[[-8.8, -4.0], [-2.0, -1.2]]);
    map.walls_x(y, -1.0, &[[-21.8, -19.5], [-17.5, -13.0], [-11.0, -9.7]]);
    map.both("furniture", [-19.8, -18.0], at(0.75), [-6.2, -5.4]);
    map.both("furniture", [-13.8, -12.0], at(0.75), [-6.2, -5.4]);
    // The corridor from end to end, and the way around the objective room.
    map.both("furniture", [-17.0, -16.0], at(1.1), [-0.8, 0.2]);
    map.both("metal", [-15.0, -14.0], at(1.8), [1.8, 2.8]);
    map.hedge(8.0, [-8.4, -7.4], [-2.2, 0.8]);
    map.hedge(8.0, [-4.4, -2.8], [0.2, 1.2]);
    // The gallery, wide enough for a seat.
    map.both("furniture", [-8.6, -7.8], at(0.9), [6.0, 9.0]);
    let rail = around(-5.5, 0.2);
    map.both("wall", rail, SECOND_RAIL, [2.9, 11.6]);
    map.both("wall", [-5.4, -1.5], SECOND_RAIL, [2.9, 3.1]);
    map.mid("wall", 5.4, SECOND_RAIL, [11.4, 11.6]);

    // The roof terrace.
    map.walls_z(y, -13.2, &[[3.2, 12.0]]);
    map.walls_x(y, 3.0, &[[-21.7, -19.5], [-17.5, -13.0]]);
    map.hedge(8.0, [-17.6, -16.4], [6.0, 10.0]);
}

fn car_park(map: &mut Builder) {
    // Four bays with a spawn in each, behind a van. See `SPAWNS`.
    for z in [-14.0, 0.0, 14.0] {
        map.both("fence", [-55.0, -49.0], [0.0, 2.6], around(z, 0.3));
    }
    for [x, z] in SPAWNS {
        map.both("car", [x + 1.8, x + 4.0], [0.0, 2.6], around(z, 6.0));
    }
    for z in [-24.4, -18.8, -16.0, -7.5, 8.5, 14.0, 19.6, 25.2] {
        map.car(-41.2, z, true);
    }
    map.car(-35.6, -10.0, false);
    map.car(-35.6, 11.0, false);
    // Roofs over the cars, which also hide them from the upper storeys.
    for (from, to) in [(-20.5, -6.0), (7.0, 18.5)] {
        map.both("metal", [-44.0, -38.4], [2.9, 3.1], [from, to]);
        let middle = (from + to) / 2.0;
        map.both(
            "metal",
            around(-41.2, 0.25),
            [0.0, 2.9],
            around(middle, 0.25),
        );
    }
    for z in [-23.0, -20.2, -17.4, -14.6, 9.9, 12.6, 21.0] {
        map.both("paint", [-43.4, -39.0], [0.0, 0.02], around(z, 0.12));
    }
    for z in [-12.5, 12.0] {
        map.hedge(0.0, around(-46.5, 1.4), around(z, 3.0));
        map.both("metal", around(-46.5, 0.25), [1.2, 6.0], around(z, 0.25));
        map.both("metal", around(-46.5, 1.2), [6.0, 6.15], around(z, 0.4));
    }
    // Between the car park and the grounds.
    for z in [[-28.0, -18.5], [-13.0, -4.0], [4.0, 13.0], [24.5, 29.0]] {
        map.both("foliage", [-34.0, -33.2], [0.0, 1.2], z);
    }
}

fn forecourt(map: &mut Builder) {
    map.both("wall", [-26.0, -22.2], [3.0, 3.3], [-3.0, 3.0]);
    for z in [-2.7, 2.7] {
        map.both("metal", [-25.9, -25.6], [0.0, 3.0], around(z, 0.3));
    }
    map.hedge(0.0, [-30.0, -28.4], [-5.0, -1.2]);
    // This one hides who comes from the car park, also from the windows.
    map.both("foliage", [-30.0, -28.4], [0.0, 2.4], [3.0, 7.0]);
    map.hedge(0.0, [-26.5, -25.0], [7.5, 11.0]);
    map.hedge(0.0, [-26.5, -25.0], [-10.5, -7.0]);
    map.tree(-31.0, 10.5);
    map.tree(-30.5, -11.8);
}

/// In front of the building.
fn garden(map: &mut Builder) {
    // The portico of the atrium cuts the promenade in two.
    map.both("wall", [-6.4, -6.0], [0.0, 3.4], [14.2, 17.0]);
    map.mid("wall", 6.4, [3.4, 3.6], [14.3, 17.0]);
    map.hedge(0.0, [-20.0, -17.0], [15.6, 16.6]);
    // The garden axis runs between two rows of hedges.
    let hedge = [0.0, 1.3];
    for x in [[-32.0, -26.0], [-22.5, -13.5]] {
        map.both("foliage", x, hedge, [19.5, 20.3]);
    }
    for x in [[-30.0, -22.0], [-18.0, -10.0]] {
        map.both("foliage", x, hedge, [24.0, 24.8]);
    }
    map.both("furniture", [-20.5, -18.5], [0.0, 0.45], [20.5, 21.1]);
    map.hedge(0.0, [-25.5, -23.5], [22.6, 23.8]);
    map.hedge(0.0, [-13.0, -11.0], [20.6, 21.8]);
    for (x, z) in [(-29.0, 18.0), (-19.0, 27.4)] {
        map.tree(x, z);
    }
    // The gardener's shed.
    map.both("wall", [-28.5, -25.0], [0.0, 2.6], [26.2, 30.0]);
    // The plaza is a court of its own, with high hedges around and a sculpture that keeps
    // the garden axes of the two sides apart.
    map.both("foliage", [-9.0, -6.0], [0.0, 2.6], [17.0, 18.0]);
    map.both("foliage", [-9.0, -8.0], [0.0, 2.6], [18.0, 19.8]);
    map.both("foliage", [-9.0, -8.0], [0.0, 2.6], [24.5, 28.0]);
    map.mid("metal", 0.6, [0.0, 3.6], [19.6, 24.7]);
}

/// Behind the building.
fn yard(map: &mut Builder) {
    map.both("metal", [-25.0, -19.0], [0.0, 2.6], [-20.6, -17.4]);
    map.both("metal", [-16.5, -14.5], [0.0, 1.8], [-16.4, -14.2]);
    map.both("metal", [-11.0, -8.5], [0.0, 1.8], [-21.5, -20.0]);
    // The plant room and the sheds end the lines from one car park to the other.
    map.mid("wall", 3.0, [0.0, 2.8], [-26.6, -19.5]);
    map.both("wall", [-24.0, -20.5], [0.0, 2.6], [-30.0, -26.4]);
    map.both("car", [-32.0, -26.5], [0.0, 2.6], [-17.6, -15.4]);
    map.both("car", [-31.5, -29.3], [0.0, 2.6], [-26.5, -21.5]);
    map.both("foliage", [-16.0, -7.0], [0.0, 1.2], [-24.8, -24.0]);
    map.tree(-13.0, -27.4);
    // The tables outside the kitchen.
    map.both("fence", [-6.0, -2.0], [0.0, 1.1], [-18.0, -17.7]);
    map.both("furniture", [-4.6, -3.4], [0.0, 0.75], [-16.4, -15.2]);
}

/// The x and z of the spawns of the western side.
const SPAWNS: [[f64; 2]; 4] = [[-53.4, -7.0], [-53.4, 7.0], [-53.4, -21.0], [-53.4, 21.0]];

/// Named boxes, of the western half where there are two.
const OBJECTIVE: [Span; 3] = [[-5.8, 5.8], [8.0, 11.0], [-11.3, -3.2]];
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
