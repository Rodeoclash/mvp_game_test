//! Players block each other, and nobody pushes anybody.
//!
//! Within a tick everyone moves against the others as they stood before it. Two
//! players may then still have moved into the same space, so both give way. None
//! of this looks at the order of the players.

use std::cell::LazyCell;

use rapier3d::prelude::{ColliderBuilder, ColliderHandle, QueryFilter, QueryPipeline, Vector};

use crate::config::Config;
use crate::level::Level;
use crate::movement::Mover;
use crate::plan::{Frame, Input};
use crate::state::Player;

/// Overlap in metres that counts as touching. Players come to rest within about
/// 1e-4 of each other, and the skin keeps that far from getting them stuck.
const TOUCHING: f32 = 1e-3;

/// How often a player can give way before it stays where it was.
const MAX_CONCESSIONS: u8 = 3;

/// What is left of an input after giving way. First the walk goes and then the
/// jump, so that two players who meet in mid-air still fall. `None` is to stay.
fn concede(input: Input, concessions: u8) -> Option<Input> {
    let standing = Frame {
        forward: 0,
        strafe: 0,
        ..input.frame
    };
    let frame = match concessions {
        0 => input.frame,
        1 => standing,
        2 => Frame {
            jump: false,
            ..standing
        },
        _ => return None,
    };
    Some(Input { frame, ..input })
}

/// Distance between the bodies of two players, negative if they overlap.
fn separation(a: &Player, b: &Player, config: &Config) -> f32 {
    let offset = (Vector::from(a.pos) - Vector::from(b.pos)).abs();
    let segment = config.player_height - 2.0 * config.player_radius;
    let between_axes = Vector::new(offset.x, (offset.y - segment).max(0.0), offset.z);
    between_axes.length() - 2.0 * config.player_radius
}

/// The other living players, with their indices.
fn others(players: &[Player], index: usize) -> impl Iterator<Item = (usize, &Player)> {
    players
        .iter()
        .enumerate()
        .filter(move |(other, player)| *other != index && player.is_alive())
}

/// The level with every living player in it as an obstacle.
pub struct Crowd {
    level: Level,
    /// By player index. The dead have none.
    bodies: Vec<Option<ColliderHandle>>,
}

impl Crowd {
    pub fn new(level: &Level, players: &[Player], config: &Config) -> Crowd {
        // Queries may break ties by the order of insertion, so that has to come
        // from the places and not from the indices.
        let mut order: Vec<usize> = (0..players.len())
            .filter(|index| players[*index].is_alive())
            .collect();
        order.sort_by(|a, b| {
            let (a, b) = (players[*a].pos, players[*b].pos);
            a[0].total_cmp(&b[0])
                .then(a[1].total_cmp(&b[1]))
                .then(a[2].total_cmp(&b[2]))
        });

        let half_height = config.player_height / 2.0;
        let body =
            ColliderBuilder::capsule_y(half_height - config.player_radius, config.player_radius);
        let mut bodies = vec![None; players.len()];
        let mut colliders = level.colliders().clone();
        for index in order {
            let center = Vector::from(players[index].pos) + Vector::new(0.0, half_height, 0.0);
            bodies[index] = Some(colliders.insert(body.clone().translation(center)));
        }
        Crowd {
            level: Level::new(colliders),
            bodies,
        }
    }

    /// What is in the way of the player at `index`.
    pub fn around(&self, index: usize) -> QueryPipeline<'_> {
        self.level.queries().with_filter(QueryFilter {
            exclude_collider: self.bodies[index],
            ..QueryFilter::default()
        })
    }
}

/// Whether `player`, who is the one at `index`, could touch anyone else within
/// one tick if the others stay where they are. If not, it has to move through
/// the bare level: in a [`Crowd`], ties between surfaces may be broken another
/// way, and people far away would have an influence.
pub fn is_crowded(
    mover: &Mover,
    player: &Player,
    index: usize,
    players: &[Player],
    config: &Config,
) -> bool {
    others(players, index)
        .any(|(_, other)| separation(player, other, config) <= mover.reach(player))
}

/// Moves all living players by one tick, each by its input, and writes their
/// velocities.
pub fn move_players(
    players: &mut [Player],
    velocities: &mut [Vector],
    inputs: &[Input],
    mover: &Mover,
    level: &Level,
    config: &Config,
) {
    let anyone_close = (0..players.len()).any(|index| {
        let player = &players[index];
        player.is_alive()
            && others(players, index).any(|(_, other)| {
                separation(player, other, config) <= mover.reach(player) + mover.reach(other)
            })
    });
    if !anyone_close {
        for (index, (player, velocity)) in players.iter_mut().zip(velocities).enumerate() {
            *velocity = if player.is_alive() {
                mover.step(&level.queries(), player, inputs[index]) / config.dt
            } else {
                Vector::ZERO
            };
        }
        return;
    }

    let before = players.to_vec();
    let crowd = LazyCell::new(|| Crowd::new(level, &before, config));
    let attempt = |index: usize, concessions: u8| {
        let mut player = before[index];
        if !player.is_alive() {
            return (player, Vector::ZERO);
        }
        let input = inputs[index];
        if let Some(input) = concede(input, concessions) {
            let obstacles = if is_crowded(mover, &player, index, &before, config) {
                crowd.around(index)
            } else {
                level.queries()
            };
            let movement = mover.step(&obstacles, &mut player, input);
            (player, movement / config.dt)
        } else {
            player.turn(input.frame.yaw_delta.into(), input.frame.pitch_delta.into());
            // Keeping the speed would repeat the collision in every tick to come
            // and hold both in the air.
            player.vel_y = 0.0;
            (player, Vector::ZERO)
        }
    };

    for index in 0..players.len() {
        (players[index], velocities[index]) = attempt(index, 0);
    }
    let mut concessions = vec![0; players.len()];
    loop {
        // Players who overlapped before the tick may stay so, but get no closer.
        let collides = |index: usize| {
            players[index].is_alive()
                && others(players, index).any(|(other, player)| {
                    let now = separation(&players[index], player, config);
                    now < -TOUCHING && now < separation(&before[index], &before[other], config)
                })
        };
        let colliding: Vec<usize> = (0..players.len())
            .filter(|index| concessions[*index] < MAX_CONCESSIONS && collides(*index))
            .collect();
        if colliding.is_empty() {
            return;
        }
        for index in colliding {
            concessions[index] += 1;
            (players[index], velocities[index]) = attempt(index, concessions[index]);
        }
    }
}
