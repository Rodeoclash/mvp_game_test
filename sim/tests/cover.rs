//! Shots over low things on the real maps: whoever shows the head is shot at, and the
//! shots fly at what shows.

mod common;

use common::{
    ARENA, AT_ONCE, CAMPUS, NORTH, OFFICE, distance, idle, map, match_of, play, player, sim_on_with,
};
use fps_sim::Sim;
use fps_sim::bot;
use fps_sim::state::{Player, State};
use fps_sim::trace::EventKind;
use serde_json::Value;

/// Shots at once that arrive soon and hardly hurt.
fn quick_sim_on(map: &str) -> Sim {
    let bullets = [
        ("bullet_speed", 400.0),
        ("bullet_damage", 1.0),
        ("player_health", 1000.0),
    ];
    sim_on_with(map, &[&AT_ONCE[..], &bullets].concat())
}

/// Heights above the feet that are aimed at.
const MIDDLE: f32 = 0.9;
const CHEST: f32 = 1.25;
const HEAD: f32 = 1.6;

fn above([x, y, z]: [f32; 3], height: f32) -> [f32; 3] {
    [x, y + height, z]
}

/// The boxes of a map, as middle and half size.
fn boxes(name: &str) -> Vec<[[f32; 3]; 2]> {
    let map: Value = serde_json::from_slice(map(name)).unwrap();
    let vector = |value: &Value| [0, 1, 2].map(|axis| value[axis].as_f64().unwrap() as f32);
    let boxes = map["boxes"].as_array().unwrap().iter();
    boxes
        .map(|cuboid| [vector(&cuboid["center"]), vector(&cuboid["half"])])
        .collect()
}

/// Whether a player has room to stand at `feet`, on one of the boxes.
fn can_stand(boxes: &[[[f32; 3]; 2]], feet: [f32; 3]) -> bool {
    let overlaps = |[center, half]: &[[f32; 3]; 2], low: f32, high: f32, margin: f32| {
        let beside = |axis: usize| (feet[axis] - center[axis]).abs() < half[axis] + margin;
        beside(0) && beside(2) && center[1] - half[1] < high && center[1] + half[1] > low
    };
    !boxes
        .iter()
        .any(|cuboid| overlaps(cuboid, feet[1] + 0.01, feet[1] + 1.8, 0.45))
        && boxes
            .iter()
            .any(|cuboid| overlaps(cuboid, feet[1] - 0.01, feet[1], 0.0))
}

/// Someone at `feet` who looks at `point`.
fn looking_at(feet: [f32; 3], point: [f32; 3]) -> Player {
    let eye = above(feet, HEAD);
    let [x, y, z] = [0, 1, 2].map(|axis| point[axis] - eye[axis]);
    let degrees = |radians: f32| (radians.to_degrees() * 100.0).round() as i32;
    Player {
        pitch: degrees(y.atan2(x.hypot(z))),
        health: 1000,
        ..player(feet, degrees((-x).atan2(-z)).rem_euclid(36000))
    }
}

/// The point under the crosshair of someone at `feet` who looks at `point`, if the
/// view goes on past it.
fn past(sim: &Sim, feet: [f32; 3], point: [f32; 3]) -> Option<[f32; 3]> {
    let state = match_of(&[looking_at(feet, point)]).encode();
    let wall = sim.aim(&state, 0, 0, 0).unwrap();
    let eye = above(feet, HEAD);
    (distance(eye, wall) > distance(eye, point) + 0.02).then_some(wall)
}

/// Two players on either side of something low, one of whom shows the other its head.
fn pairs(map: &str) -> Vec<([f32; 3], [f32; 3])> {
    let boxes = boxes(map);
    let mut pairs = Vec::new();
    for [center, half] in &boxes {
        let (floor, height) = (center[1] - half[1], 2.0 * half[1]);
        if !(0.6..=1.5).contains(&height) {
            continue;
        }
        for axis in [0, 2] {
            for sign in [-1.0, 1.0] {
                let beside = |away: f32| {
                    let mut feet = [center[0], floor, center[2]];
                    feet[axis] += sign * away;
                    // Not exactly in the plane where two walls meet.
                    feet[2 - axis] += 0.13;
                    feet
                };
                for near in [0.5, 1.0, 2.0, 4.0, 8.0] {
                    for far in [0.5, 1.0, 2.0, 4.0, 8.0] {
                        let from = beside(-half[axis] - near);
                        let to = beside(half[axis] + far);
                        if can_stand(&boxes, from) && can_stand(&boxes, to) {
                            pairs.push((from, to));
                        }
                    }
                }
            }
        }
    }
    pairs
}

/// The first shot of a slice in which the first player watches `anchor`, and how many
/// shots it fires and how many of them hit.
fn shots(
    sim: &Sim,
    state: &State,
    anchor: [f32; 3],
    radius: f32,
) -> (Option<[f32; 3]>, usize, usize) {
    let (_, ticks) = play(sim, state, &[idle().watch(anchor, radius), idle()]);
    let events = || ticks.iter().flat_map(|tick| &tick.events);
    let mut directions = events().filter_map(|event| match event.kind {
        EventKind::Shot { direction, .. } => Some(direction),
        _ => None,
    });
    let hits = events().filter(|event| matches!(event.kind, EventKind::Hit { .. }));
    (directions.next(), directions.count() + 1, hits.count())
}

/// Shooter looking at `point`, and a target who stands at `to`.
fn facing_off(from: [f32; 3], to: [f32; 3], point: [f32; 3]) -> State {
    let target = Player {
        health: 1000,
        ..player(to, NORTH)
    };
    match_of(&[looking_at(from, point), target])
}

/// The height that a shot at someone at `to` has to go for: the first of the three
/// that is in plain view, also `below` it, or else the first that is.
fn mark(sim: &Sim, from: [f32; 3], to: [f32; 3], below: f32) -> Option<f32> {
    let shows = |height: f32| past(sim, from, above(to, height)).is_some();
    let heights = [MIDDLE, CHEST, HEAD];
    let clear = heights
        .iter()
        .find(|height| shows(**height) && shows(**height - below));
    clear
        .or(heights.iter().find(|height| shows(**height)))
        .copied()
}

#[test]
fn whoever_shows_the_head_over_something_is_shot_at() {
    for (map, least) in [(OFFICE, 50), (CAMPUS, 200), (ARENA, 0)] {
        let sim = quick_sim_on(map);
        let mut aimed_at = [0; 3];
        let mut failures = Vec::new();
        for (from, to) in pairs(map) {
            let head = above(to, HEAD);
            // With the crosshair on the head, where it is in plain view.
            let Some(anchor) = past(&sim, from, head) else {
                continue;
            };
            // The line below may just touch the edge. Then either way is right.
            let marks = [0.04, 0.06].map(|below| mark(&sim, from, to, below).unwrap());
            let expected = marks[0];
            aimed_at[usize::from(expected > MIDDLE) + usize::from(expected > CHEST)] += 1;
            let state = facing_off(from, to, head);
            for radius in [0.5, 2.25] {
                let (first, shots, hits) = shots(&sim, &state, anchor, radius);
                // Within 5 cm of that point.
                let is_at = |direction: [f32; 3], height: f32| {
                    let (eye, point) = (above(from, HEAD), above(to, height));
                    let away = distance(eye, point);
                    let reached = [0, 1, 2].map(|axis| eye[axis] + direction[axis] * away);
                    distance(reached, point) < 0.05
                };
                let is_right = first
                    .is_some_and(|direction| marks.iter().any(|height| is_at(direction, *height)));
                // The last one may still be on its way.
                if !is_right || hits + 1 < shots {
                    failures.push((from, to, radius, expected, first, shots, hits));
                }
            }
            // A bot sees whoever it could shoot at.
            assert!(bot::view(&sim, &state, 0).players[1].is_alive());
        }
        let some = &failures[..failures.len().min(5)];
        assert!(some.is_empty(), "{map}: {} like {some:?}", failures.len());
        assert!(
            aimed_at[0] > 50 && aimed_at[1..].iter().all(|count| *count >= least),
            "{map}: {aimed_at:?}"
        );
    }
}

#[test]
fn whoever_shows_nothing_is_not_shot_at() {
    for map in [OFFICE, CAMPUS] {
        let sim = quick_sim_on(map);
        let mut hidden = 0;
        for (from, to) in pairs(map) {
            // Its knees and its sides do not show either.
            let away = distance(from, to);
            let side = [to[2] - from[2], 0.0, from[0] - to[0]].map(|axis| 0.28 * axis / away);
            let sides = [-1.0, 1.0].map(|sign| {
                let to = [0, 1, 2].map(|axis| to[axis] + sign * side[axis]);
                above(to, MIDDLE)
            });
            let mut others = sides.into_iter().chain([above(to, 0.45)]);
            let shows = others.any(|point| past(&sim, from, point).is_some());
            if shows || mark(&sim, from, to, 0.05).is_some() {
                continue;
            }
            hidden += 1;
            // The zone is on the player, but on this side of what is in the way.
            let state = facing_off(from, to, above(to, HEAD));
            let anchor = sim.aim(&state.encode(), 0, 0, 0).unwrap();
            assert_eq!(shots(&sim, &state, anchor, 4.0).0, None, "{from:?} {to:?}");
            assert!(!bot::view(&sim, &state, 0).players[1].is_alive());
        }
        assert!(hidden > 10, "{map}: {hidden}");
    }
}

#[test]
fn a_small_zone_on_any_part_of_a_body_picks_it() {
    let sim = quick_sim_on(ARENA);
    // In the open, 6 m apart.
    let (from, to) = ([-12.0, 0.0, 14.0], [-12.0, 0.0, 8.0]);
    for (height, aside, is_shot_at) in [
        (MIDDLE, 0.0, true),
        (CHEST, 0.0, true),
        (HEAD, 0.0, true),
        (MIDDLE, 0.5, true),
        (MIDDLE, 0.7, false),
        (HEAD, 0.7, false),
        (2.1, 0.0, false),
    ] {
        let mut point = above(to, height);
        point[0] += aside;
        // Far behind the target, so that the smallest zone is only 23 cm wide there.
        let eye = above(from, HEAD);
        let anchor = [0, 1, 2].map(|axis| eye[axis] + 2.2 * (point[axis] - eye[axis]));
        let first = shots(&sim, &facing_off(from, to, point), anchor, 0.5).0;
        assert_eq!(first.is_some(), is_shot_at, "{height} {aside}");
        // The middle is in sight, so it is aimed at whatever the zone is on.
        if let Some([_, y, _]) = first {
            assert!((y + 0.7 / 6f32.hypot(0.7)).abs() < 1e-3, "{y}");
        }
    }
}
