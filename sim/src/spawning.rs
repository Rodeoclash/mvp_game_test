//! Where players begin, and where they come back after a death.
//!
//! On a map whose spawns have sides, the player at index `i` is of side `i % 2`. It always
//! spawns on its own side, at a place that is drawn from the match's generator. On one
//! without sides, player `i` begins at spawn `i` and comes back far from everyone.

use rapier3d::prelude::Vector;

use crate::config::Config;
use crate::map::{Map, Spawn, Zone};
use crate::rng::Rng;
use crate::state::Player;

/// A spawn with a living player this close to it, in metres, is not drawn while its side
/// has another.
const CROWDED: f32 = 5.0;

/// Whether players spawn by side.
pub fn has_sides(spawns: &[Spawn]) -> bool {
    spawns.iter().any(|spawn| spawn.side.is_some())
}

/// The spawns that the player at index `player` may come back at.
pub fn spawns_of(spawns: &[Spawn], player: usize) -> impl Iterator<Item = &Spawn> {
    spawns.iter().filter(move |spawn| {
        spawn
            .side
            .is_none_or(|side| usize::from(side) == player % 2)
    })
}

/// Where a bot of `side` goes with nobody to go for: the middle of each zone of the map
/// that is not the extraction area of the other side, or every spawn if it has no zones.
pub fn patrol(map: &Map, side: usize) -> Vec<[f32; 3]> {
    if map.zones.is_empty() {
        return map.spawns.iter().map(|spawn| spawn.pos).collect();
    }
    let others = format!("extract_{}", 1 - side);
    let zones = map.zones.iter().filter(|zone| zone.name != others);
    zones
        .map(|Zone { min, max, .. }| [(min[0] + max[0]) / 2.0, min[1], (min[2] + max[2]) / 2.0])
        .collect()
}

/// The first `count` players of a match, or `None` if there is no spawn for each.
pub fn start(
    spawns: &[Spawn],
    count: usize,
    rng: &mut Rng,
    config: &Config,
) -> Option<Vec<Player>> {
    if !has_sides(spawns) {
        let spawns = spawns.get(..count)?.iter();
        return Some(
            spawns
                .map(|spawn| Player::at_spawn(spawn, config.player_health))
                .collect(),
        );
    }
    let is_room = |side: usize| (side..count).step_by(2).len() <= spawns_of(spawns, side).count();
    if !(is_room(0) && is_room(1)) {
        return None;
    }
    let mut players = Vec::with_capacity(count);
    for index in 0..count {
        let spawn = draw(&players, index, spawns, rng);
        players.push(Player::at_spawn(spawn, config.player_health));
    }
    Some(players)
}

/// Puts every dead player back, in index order. Each counts as living for the next, so
/// two never pick the same spot while there is another.
pub fn respawn_dead(players: &mut [Player], spawns: &[Spawn], rng: &mut Rng, config: &Config) {
    for index in 0..players.len() {
        if players[index].is_alive() {
            continue;
        }
        // Whoever had it in the zone does not keep it there.
        for player in players.iter_mut() {
            player
                .focus
                .take_if(|focus| usize::from(focus.target) == index);
        }
        let spawn = if has_sides(spawns) {
            draw(players, index, spawns, rng)
        } else {
            farthest(players, index, spawns)
        };
        players[index] = Player {
            frags: players[index].frags,
            ..Player::at_spawn(spawn, config.player_health)
        };
    }
}

/// The square of the distance from `spawn` to the nearest living player.
fn nearest(players: &[Player], spawn: &Spawn) -> f32 {
    players
        .iter()
        .filter(|player| player.is_alive())
        .map(|player| Vector::from(player.pos).distance_squared(spawn.pos.into()))
        .fold(f32::INFINITY, f32::min)
}

/// Of the spawns of the player at `index`, the one farthest from the living player that is
/// nearest to it, or the one with the lowest index among equals.
fn farthest<'a>(players: &[Player], index: usize, spawns: &'a [Spawn]) -> &'a Spawn {
    let (mut best, mut best_distance) = (None, f32::NEG_INFINITY);
    for spawn in spawns_of(spawns, index) {
        let distance = nearest(players, spawn);
        if distance > best_distance {
            (best, best_distance) = (Some(spawn), distance);
        }
    }
    // A valid map has spawns for everyone.
    best.unwrap_or(&spawns[0])
}

/// One of the spawns of the player at `index` with nobody around, by chance. The farthest
/// if there is none like that.
fn draw<'a>(players: &[Player], index: usize, spawns: &'a [Spawn], rng: &mut Rng) -> &'a Spawn {
    let free =
        || spawns_of(spawns, index).filter(|spawn| nearest(players, spawn) > CROWDED * CROWDED);
    let count = free().count();
    if count == 0 {
        return farthest(players, index, spawns);
    }
    let pick = (rng.unit() * count as f32) as usize;
    free()
        .nth(pick)
        .unwrap_or_else(|| farthest(players, index, spawns))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::CONFIG;

    /// Four spawns a side, 10 m apart, the sides 100 m apart.
    fn spawns() -> Vec<Spawn> {
        let spawn = |index: u8| Spawn {
            pos: [
                100.0 * f32::from(index % 2),
                0.0,
                10.0 * f32::from(index / 2),
            ],
            yaw_cdeg: 0,
            side: Some(index % 2),
        };
        (0..8).map(spawn).collect()
    }

    fn begin(count: usize, seed: u64) -> Vec<Player> {
        let config = Config::parse(CONFIG).unwrap();
        start(&spawns(), count, &mut Rng(seed), &config).unwrap()
    }

    #[test]
    fn players_are_dealt_to_the_sides_in_turn() {
        let mut firsts = Vec::new();
        for seed in 0..40 {
            let players = begin(8, seed);
            for (index, player) in players.iter().enumerate() {
                assert_eq!(player.pos[0], 100.0 * (index % 2) as f32);
                let others = players[..index].iter();
                assert!(others.into_iter().all(|other| other.pos != player.pos));
            }
            assert_eq!(players, begin(8, seed));
            firsts.push(players[0].pos[2] as i32);
        }
        // The seed picks among all of them.
        firsts.sort_unstable();
        firsts.dedup();
        assert_eq!(firsts, [0, 10, 20, 30]);
    }

    #[test]
    fn there_has_to_be_a_spawn_for_each_player_of_a_side() {
        let config = Config::parse(CONFIG).unwrap();
        // One on side 0, four on side 1.
        let mut spawns = spawns();
        spawns.retain(|spawn| spawn.side == Some(1) || spawn.pos[2] == 0.0);
        let start = |count| start(&spawns, count, &mut Rng(0), &config);
        assert!(start(2).is_some());
        assert!(start(3).is_none());
    }

    #[test]
    fn the_dead_come_back_on_their_side_where_nobody_is() {
        let config = Config::parse(CONFIG).unwrap();
        let mut seen = Vec::new();
        for seed in 0..40 {
            let mut players = begin(4, seed);
            for index in [0, 2] {
                players[index].health = 0;
                players[index].frags = 3;
            }
            // Next to one of the spawns of the others' side.
            players[1].pos = [2.0, 0.0, 11.0];
            respawn_dead(&mut players, &spawns(), &mut Rng(seed), &config);
            for index in [0, 2] {
                let player = players[index];
                assert!(player.is_alive() && player.frags == 3);
                assert_eq!(player.pos[0], 0.0);
                assert_ne!(player.pos[2], 10.0);
                seen.push(player.pos[2] as i32);
            }
            assert_ne!(players[0].pos, players[2].pos);
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, [0, 20, 30]);
    }

    #[test]
    fn without_a_free_spawn_it_is_the_farthest() {
        let config = Config::parse(CONFIG).unwrap();
        let mut players = begin(6, 1);
        for (index, z) in [(1, 1.0), (2, 12.0), (3, 24.0), (4, 33.0)] {
            players[index].pos = [0.0, 0.0, z];
        }
        players[0].health = 0;
        let mut rng = Rng(5);
        respawn_dead(&mut players, &spawns(), &mut rng, &config);
        assert_eq!(players[0].pos, [0.0, 0.0, 20.0]);
        assert_eq!(rng, Rng(5));
    }
}
