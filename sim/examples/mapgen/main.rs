//! Writes the maps that are generated, and prints a plan of each storey. Run it with
//! `just mapgen`.

mod office02;

use std::{error::Error, fs};

use fps_sim::map::Map;

const MAPS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../server/priv/static/maps");
/// Where the floors are, and what they are called.
const STOREYS: [(f32, &str); 3] = [(0.0, "Ground"), (4.0, "First floor"), (8.0, "Second floor")];

/// What stands on the floor at `height` at the point `x`, `z`.
fn symbol(map: &Map, height: f32, x: f32, z: f32) -> char {
    let covers = |min: [f32; 3], max: [f32; 3]| {
        (min[0]..=max[0]).contains(&x) && (min[2]..=max[2]).contains(&z)
    };
    let is_spawn = |pos: [f32; 3]| (pos[0] - x).abs() < 0.8 && (pos[2] - z).abs() < 0.8;
    if map
        .spawns
        .iter()
        .any(|spawn| spawn.pos[1] == height && is_spawn(spawn.pos))
    {
        return 'S';
    }
    for ramp in &map.ramps {
        if ramp.min[1] == height && covers(ramp.min, ramp.max) {
            return '/';
        }
    }
    // The highest thing that a body at that height would touch.
    let mut top = f32::MIN;
    for cuboid in &map.boxes {
        let end = |sign: f32| [0, 1, 2].map(|axis| cuboid.center[axis] + sign * cuboid.half[axis]);
        let (min, max) = (end(-1.0), end(1.0));
        if min[1] < height + 1.8 && covers(min, max) {
            top = top.max(max[1] - height);
        }
    }
    match top {
        ..-0.1 => ' ',
        ..0.3 => '.',
        ..1.6 => 'o',
        _ => '#',
    }
}

/// The same for the square metre whose corner is at `x`, `z`. Walls lie across the lines
/// between two of them.
fn tallest(map: &Map, height: f32, x: f32, z: f32) -> char {
    let points = [(0.1, 0.1), (0.1, 0.5), (0.5, 0.1), (0.5, 0.5)];
    let symbols = points.map(|(dx, dz)| symbol(map, height, x + dx, z + dz));
    let rank = |symbol: &char| " .o/#S".find(*symbol);
    symbols.into_iter().max_by_key(rank).unwrap_or(' ')
}

fn main() -> Result<(), Box<dyn Error>> {
    let json = office02::json();
    let map = Map::parse(json.as_bytes(), 1.0).map_err(|error| format!("{error:?}"))?;
    fs::write(format!("{MAPS}/{}.json", map.name), &json)?;
    let (boxes, ramps) = (map.boxes.len(), map.ramps.len());
    println!(
        "{}: {boxes} boxes, {ramps} ramps, {} bytes",
        map.name,
        json.len()
    );
    println!("# wall or higher than a head, o lower, / stairs up, S spawn, blank no floor");
    for (height, name) in STOREYS {
        // Upstairs there is only the building.
        let half = if height > 0.0 { 23 } else { 56 };
        let depth = if height > 0.0 { 15 } else { 31 };
        println!("\n{name}, x from {} to {half}, a metre each", -half);
        for z in -depth..depth {
            let z = z as f32;
            let line: String = (-half..half)
                .map(|x| tallest(&map, height, x as f32, z))
                .collect();
            println!("{z:>6} {}", line.trim_end());
        }
    }
    Ok(())
}
