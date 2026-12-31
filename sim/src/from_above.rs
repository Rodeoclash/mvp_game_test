//! Tests that a zone fires at whoever shows in its ring, for shooters on the upper floors,
//! stairs and roofs of the maps against people below them.

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::combat::{body_points, find_target, visible_point};
use crate::config::Config;
use crate::fixtures::{CAMPUS, CONFIG, HEADQUARTERS, config_with};
use crate::level::Level;
use crate::plan::{Plan, Zone};
use crate::resolve::play;
use crate::state::{Player, State};
use crate::zone::{Cone, aim, eye, facing};

/// Somebody below that a shooter aims at, more or less.
struct Case {
    from: Vector,
    to: Vector,
    zone: Zone,
    cone: Option<Cone>,
    fires: bool,
}

/// Places inside the body that stands at `feet`, up to just below its skin on both sides
/// as seen from `eye`.
fn places_in_body(eye: Vector, feet: Vector, config: &Config) -> impl Iterator<Item = Vector> {
    let radius = config.player_radius;
    let side = (feet - eye).cross(Vector::Y).normalize_or(Vector::X);
    let bottom = feet + Vector::Y * radius;
    let segment = config.player_height - 2.0 * radius;
    (0..=4).flat_map(move |step| {
        let middle = bottom + Vector::Y * (segment * step as f32 / 4.0);
        [-0.9, 0.0, 0.9].map(|aside| middle + side * (aside * radius))
    })
}

/// Whether the player sees some of the body inside the ring, as it is on the screen: a
/// circle around the anchor that faces the eye.
fn shows_in_ring(eye: Vector, zone: &Zone, feet: Vector, config: &Config, level: &Level) -> bool {
    let axis = Vector::from(zone.anchor) - eye;
    let edge = libm::atan2f(zone.radius, axis.length());
    places_in_body(eye, feet, config).any(|place| {
        let offset = place - eye;
        let angle = libm::atan2f(axis.cross(offset).length(), axis.dot(offset));
        angle < edge && level.cast_ray(eye, offset, 1.0).is_none()
    })
}

/// Every case with somebody in the ring of a shooter who is at least a metre higher.
fn cases(sim: &Sim) -> Vec<Case> {
    let Sim { config, level, .. } = sim;
    let start = sim.spawns[0].pos.into();
    let all: Vec<Vector> = sim.nav.reachable(start, f32::MAX).collect();
    let above = all.iter().filter(|feet| feet.y > 1.0).step_by(97);
    let mut cases = Vec::new();
    for from in above {
        let below = all.iter().step_by(41).filter(|to| to.y < from.y - 1.0);
        for to in below {
            let standing = |feet: Vector| Player {
                health: config.player_health,
                ..Player::standing_at(feet.into())
            };
            let mut players = [standing(*from), standing(*to)];
            let own_eye = eye(&players[0], config);
            let side = (*to - own_eye).cross(Vector::Y).normalize_or(Vector::X);
            for radius in [0.5, 1.5, 4.0] {
                // At the feet, the knees, the middle and the head, and on the floor beside.
                let beside = side * (0.8 * radius);
                let marks = [0.02, 0.4, 0.9, 1.6].map(|height| Vector::Y * height);
                for mark in marks.into_iter().chain([beside]) {
                    let (yaw, pitch) = facing(*to + mark - own_eye);
                    (players[0].yaw, players[0].pitch) = (yaw, pitch);
                    let anchor = aim(&players[0], config, level).into();
                    let zone = Zone { anchor, radius };
                    if !shows_in_ring(own_eye, &zone, *to, config, level) {
                        continue;
                    }
                    let cone = Cone::live(&players[0], &zone, config, level);
                    let target =
                        cone.and_then(|cone| find_target(0, &cone, &players, config, level));
                    cases.push(Case {
                        from: *from,
                        to: *to,
                        zone,
                        cone,
                        fires: target.is_some(),
                    });
                }
            }
        }
    }
    cases
}

#[test]
fn a_zone_fires_at_whoever_shows_in_its_ring_below() {
    for map in [HEADQUARTERS, CAMPUS] {
        let sim = Sim::new(CONFIG, map).unwrap();
        let Sim { config, level, .. } = &sim;
        let cases = cases(&sim);
        let (mut fires, mut past_the_anchor, mut only_low) = (0, 0, 0);
        for case in &cases {
            let cone = case.cone.expect("the anchor is where the shooter looks");
            let is_in_sight = visible_point(cone.eye, case.to, config, level).is_some();
            let Case { from, to, zone, .. } = case;
            assert_eq!(case.fires, is_in_sight, "{from} {to} {zone:?}");
            if case.fires {
                fires += 1;
                let along = (case.to - cone.eye).dot(cone.axis);
                past_the_anchor += usize::from(along > cone.length + cone.radius);
                let mut upper = body_points(cone.eye, case.to, config).into_iter().take(3);
                only_low += usize::from(!upper.any(|point| cone.contains(point)));
            }
        }
        // Of the others, only a small part shows, in a corner between two obstacles.
        assert!(10 * fires > 9 * cases.len());
        assert!(past_the_anchor > 1000 && only_low > 1000);
    }
}

#[test]
fn shots_from_above_reach_whoever_they_are_fired_at() {
    for map in [HEADQUARTERS, CAMPUS] {
        // As fast as in the game.
        let sim = Sim::new(&config_with("bullet_speed", 400.0.into()), map).unwrap();
        let cases = cases(&sim);
        let (mut count, mut hurt) = (0, 0);
        for case in cases.iter().filter(|case| case.fires).step_by(23) {
            let state = sim.initial_state(2, 0).unwrap();
            let mut state = State::decode(&state).unwrap();
            state.players[0].pos = case.from.into();
            state.players[1].pos = case.to.into();
            let shooter = &mut state.players[0];
            let anchor = Vector::from(case.zone.anchor);
            (shooter.yaw, shooter.pitch) = facing(anchor - eye(shooter, &sim.config));
            let plans = [Plan::default().placing(0, case.zone), Plan::default()];
            play(&sim, &mut state, &plans, |_| {});
            count += 1;
            hurt += usize::from(state.players[1].health < sim.config.player_health);
        }
        // Whoever starts on stairs sinks a few millimetres into place, and that can hide an
        // anchor on the very edge of something.
        assert!(count > 300 && 100 * hurt >= 99 * count, "{hurt} of {count}");
    }
}
