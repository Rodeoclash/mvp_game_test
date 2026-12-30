//! What everyone gets to know of the slice just played, whatever they saw of it: where
//! the others went, through walls, but only those who moved. Players and bots are given
//! exactly this.

use rapier3d::prelude::Vector;

use crate::config::Config;
use crate::error::SimError;
use crate::trace::Bodies;

/// Ticks at the end of a trail that tell how fast its player was going then.
const LAST_STRETCH: usize = 10;
/// Metres at the end of a trail that tell which way its player was going.
const HEADING_LENGTH: f32 = 0.5;

/// Where a player went in a slice.
#[derive(Clone, Debug, PartialEq)]
pub struct Trail {
    /// Its index.
    pub player: usize,
    /// Where its feet were after each tick, up to the one in which it died if it did.
    /// Never empty.
    pub path: Vec<Vector>,
    /// Whether it died at the end of the path.
    pub died: bool,
}

/// The trails that the player at index `viewer` is shown, in the order of the players:
/// those of all others who got at least `trail_min_distance` away from where they were
/// after the first tick.
pub fn trails(trace: &[u8], viewer: usize, config: &Config) -> Result<Vec<Trail>, SimError> {
    let bodies = Bodies::decode(trace).ok_or(SimError::BadTrace)?;
    if viewer >= bodies.player_count {
        return Err(SimError::BadPlayerIndex);
    }
    let trail = |player: usize| {
        let mut path = Vec::new();
        let mut died = false;
        for (feet, is_alive) in bodies.of(player) {
            path.push(feet);
            if !is_alive {
                died = true;
                break;
            }
        }
        let start = *path.first()?;
        let has_moved = path
            .iter()
            .any(|feet| feet.distance(start) >= config.trail_min_distance);
        has_moved.then_some(Trail { player, path, died })
    };
    let others = (0..bodies.player_count).filter(|player| *player != viewer);
    Ok(others.filter_map(trail).collect())
}

impl Trail {
    pub fn start(&self) -> Vector {
        self.path[0]
    }

    /// Where its player is now, unless it died.
    pub fn end(&self) -> Vector {
        self.path[self.path.len() - 1]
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
            path: path.iter().map(|(x, z)| Vector::new(*x, 0.0, *z)).collect(),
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
