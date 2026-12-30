//! What everyone gets to know of where the others went in the slice just played: of those
//! who moved, the pieces of the way on which they were in line of sight. Players and bots
//! are given exactly this.

use rapier3d::prelude::Vector;

use crate::combat::visible_point;
use crate::config::Config;
use crate::error::SimError;
use crate::level::Level;
use crate::trace::Bodies;

/// Ticks at the end of a trail that tell how fast its player was going then.
const LAST_STRETCH: usize = 10;
/// Metres at the end of a trail that tell which way its player was going.
const HEADING_LENGTH: f32 = 0.5;

/// A piece of the way that a player went in a slice.
#[derive(Clone, Debug, PartialEq)]
pub struct Trail {
    /// Its index.
    pub player: usize,
    /// The tick, counted from 0, after which it was at the first point.
    pub first_tick: usize,
    /// Where its feet were after that tick and each one that follows. Never empty.
    pub path: Vec<Vector>,
    /// For each of these points, whether it had a zone up in that tick.
    pub watching: Vec<bool>,
    /// Whether it died at the end of the path.
    pub died: bool,
}

/// The trails that the player at index `viewer` is shown, in the order of the players and
/// then of time. They are of those others who got at least `trail_min_distance` away from
/// where they were after the first tick, whether or not the viewer saw that, but only the
/// ticks in which the viewer had them in line of sight, whichever way it looked. Each run
/// of such ticks is a trail of its own. Nobody sees anything once dead.
pub fn trails(
    trace: &[u8],
    viewer: usize,
    config: &Config,
    level: &Level,
) -> Result<Vec<Trail>, SimError> {
    let bodies = Bodies::decode(trace).ok_or(SimError::BadTrace)?;
    if viewer >= bodies.player_count {
        return Err(SimError::BadPlayerIndex);
    }
    let mut trails = Vec::new();
    for player in (0..bodies.player_count).filter(|player| *player != viewer) {
        // Up to the death, that tick included.
        let mut was_alive = true;
        let way = || {
            bodies
                .of(player)
                .take_while(move |body| std::mem::replace(&mut was_alive, body.is_alive))
        };
        let Some(start) = way().next().map(|body| body.feet) else {
            continue;
        };
        if !way().any(|body| body.feet.distance(start) >= config.trail_min_distance) {
            continue;
        }
        let mut piece: Option<Trail> = None;
        for (tick, (body, own)) in way().zip(bodies.of(viewer)).enumerate() {
            let eye = own.feet + Vector::Y * config.eye_height;
            if !own.is_alive || visible_point(eye, body.feet, config, level).is_none() {
                trails.extend(piece.take());
                continue;
            }
            let piece = piece.get_or_insert_with(|| Trail {
                player,
                first_tick: tick,
                path: Vec::new(),
                watching: Vec::new(),
                died: false,
            });
            piece.path.push(body.feet);
            piece.watching.push(body.is_watching);
            piece.died = !body.is_alive;
        }
        trails.extend(piece);
    }
    Ok(trails)
}

impl Trail {
    pub fn start(&self) -> Vector {
        self.path[0]
    }

    /// Where its player was seen last in the slice.
    pub fn end(&self) -> Vector {
        self.path[self.path.len() - 1]
    }

    /// Ticks of a whole slice that were left once it ended. After 0 its player is still
    /// there, or has died there.
    pub fn ticks_ago(&self, config: &Config) -> usize {
        usize::from(config.ticks_per_slice).saturating_sub(self.first_tick + self.path.len())
    }

    /// Metres per tick at the end, which is nothing for one who has stopped.
    pub fn velocity(&self) -> Vector {
        let ticks = LAST_STRETCH.min(self.path.len() - 1).max(1);
        let before = self.path[(self.path.len() - 1).saturating_sub(ticks)];
        (self.end() - before) / ticks as f32
    }

    /// Which way its player went last, also of one who has stopped.
    pub fn heading(&self) -> Vector {
        let end = self.end();
        let is_apart = |feet: &&Vector| feet.distance(end) >= HEADING_LENGTH;
        let before = self.path.iter().rev().find(is_apart);
        end - *before.unwrap_or(&self.path[0])
    }

    /// Metres that it is long.
    pub fn length(&self) -> f32 {
        let steps = self.path.windows(2);
        steps.map(|pair| pair[0].distance(pair[1])).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trail(path: &[(f32, f32)]) -> Trail {
        Trail {
            player: 1,
            first_tick: 0,
            path: path.iter().map(|(x, z)| Vector::new(*x, 0.0, *z)).collect(),
            watching: vec![false; path.len()],
            died: false,
        }
    }

    #[test]
    fn its_end_tells_where_somebody_is_going() {
        // East for 20 ticks, then south.
        let mut path: Vec<_> = (0..20).map(|tick| (tick as f32 * 0.2, 0.0)).collect();
        path.extend((1..=15).map(|tick| (3.8, tick as f32 * 0.1)));
        let going = trail(&path);
        assert!(going.velocity().distance(Vector::new(0.0, 0.0, 0.1)) < 1e-5);
        assert!(going.heading().normalize().distance(Vector::Z) < 1e-5);
        assert!((going.length() - 5.3).abs() < 1e-3);

        // Then it stops, and looks the way it came to there.
        path.extend([(3.8, 1.5); 12]);
        let stopped = trail(&path);
        assert_eq!(stopped.velocity(), Vector::ZERO);
        assert!(stopped.heading().normalize().distance(Vector::Z) < 1e-5);
    }
}
