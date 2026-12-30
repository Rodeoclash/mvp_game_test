//! Where somebody out of view may be: a probability over the patches of the grid that
//! players walk on.

use rapier3d::prelude::Vector;

use crate::nav::Nav;

/// The bytes of a share. All of them together are about `WHOLE`.
pub const SHARE_LEN: usize = 2;
const WHOLE: f32 = 65535.0;
/// Shares smaller than this do not outlast a slice, as they are not encoded.
const LEAST: f32 = 0.5 / WHOLE;
/// Share that stays where it is in each round of a walk.
const DWELL: f32 = 0.2;
/// Rounds in which someone who walks all the time gets as far as one patch.
const ROUNDS_PER_PATCH: f32 = 2.0;
const MOST_ROUNDS: usize = 40;

/// Shares by patch that add up to 1, or nothing on a level where nobody can stand.
#[derive(Clone, Debug, PartialEq)]
pub struct Belief(Vec<f32>);

impl Belief {
    /// In proportion to `weights`, or anywhere if there are none.
    pub fn over(weights: Vec<f32>) -> Belief {
        let mut belief = Belief(weights);
        belief.normalise();
        belief
    }

    pub fn at(patch: usize, count: usize) -> Belief {
        let mut shares = vec![0.0; count];
        shares[patch] = 1.0;
        Belief(shares)
    }

    #[cfg(test)]
    pub fn shares(&self) -> &[f32] {
        &self.0
    }

    fn normalise(&mut self) {
        let sum: f32 = self.0.iter().sum();
        let count = self.0.len() as f32;
        for share in &mut self.0 {
            *share = if sum > 0.0 { *share / sum } else { 1.0 / count };
        }
    }

    /// Somebody has had the time to walk `reach` metres, but has stayed with a chance of
    /// `stay`. How much whoever walks is drawn from one patch to one next to it, compared
    /// with the others there, is up to `pull`.
    pub fn spread(&mut self, nav: &Nav, reach: f32, stay: f32, pull: impl Fn(usize, usize) -> f32) {
        let starts = (0..self.0.len()).filter(|patch| self.0[*patch] > LEAST);
        let distances = nav.patch_distances(starts, reach);
        let mut walking = self.0.clone();
        let rounds = (reach / nav.patch_size() * ROUNDS_PER_PATCH).ceil() as usize;
        let mut pulls = Vec::new();
        for _ in 0..rounds.min(MOST_ROUNDS) {
            let mut next = vec![0.0; walking.len()];
            for (patch, share) in walking.iter().enumerate() {
                if *share <= 0.0 {
                    continue;
                }
                pulls.clear();
                let links = nav.patches()[patch].links.iter();
                let links = links.map(|(link, _)| *link as usize);
                pulls.extend(
                    links
                        .filter(|link| distances[*link].is_finite())
                        .map(|link| (link, pull(patch, link))),
                );
                let sum: f32 = pulls.iter().map(|(_, pull)| pull).sum();
                if sum <= 0.0 {
                    next[patch] += share;
                    continue;
                }
                next[patch] += DWELL * share;
                for (link, pull) in &pulls {
                    next[*link] += (1.0 - DWELL) * share * pull / sum;
                }
            }
            walking = next;
        }
        for (share, walked) in self.0.iter_mut().zip(walking) {
            *share = stay * *share + (1.0 - stay) * walked;
        }
    }

    /// Whether anything of it is left without the patches that are `empty`.
    pub fn fits(&self, empty: &[bool]) -> bool {
        let is_left = |(share, is_empty): (&f32, &bool)| !is_empty && *share > LEAST;
        self.0.iter().zip(empty).any(is_left)
    }

    /// Nobody is at the patches that are `empty`. If that is everywhere, the belief was
    /// wrong, and it is anywhere else.
    pub fn clear(&mut self, empty: &[bool]) {
        let is_wrong = !self.fits(empty);
        let has_other = empty.iter().any(|is_empty| !is_empty);
        for (share, is_empty) in self.0.iter_mut().zip(empty) {
            if *is_empty {
                *share = 0.0;
            } else if is_wrong && has_other {
                *share = 1.0;
            }
        }
        self.normalise();
    }

    /// Takes over a part of `other`.
    pub fn mix(&mut self, other: &Belief, part: f32) {
        for (share, other) in self.0.iter_mut().zip(&other.0) {
            *share += part * (other - *share);
        }
    }

    /// Learns that somebody is where the `evidence` is 1, rather than where it is 0. The
    /// `trust` in that is how much it counts against what has been believed so far.
    pub fn heed(&mut self, evidence: &[f32], trust: f32) {
        if !evidence.iter().any(|weight| *weight > 0.0) {
            return;
        }
        let evident = Belief::over(evidence.to_vec());
        for (share, weight) in self.0.iter_mut().zip(evidence) {
            *share *= 1.0 - trust * (1.0 - weight);
        }
        self.normalise();
        self.mix(&evident, trust / 2.0);
    }

    /// How well it fits the `evidence`: 1 if somebody is certainly where that is 1.
    pub fn weigh(&self, evidence: &[f32]) -> f32 {
        let shares = self.0.iter().zip(evidence);
        shares.map(|(share, weight)| share * weight).sum()
    }

    /// The share within `radius` metres of `place`.
    pub fn near(&self, nav: &Nav, place: Vector, radius: f32) -> f32 {
        let patches = self.0.iter().zip(nav.patches());
        patches
            .filter(|(_, patch)| patch.feet.distance(place) <= radius)
            .map(|(share, _)| share)
            .sum()
    }

    /// The patches with the largest shares, those first, and at most `most`.
    pub fn spots(&self, most: usize) -> Vec<(usize, f32)> {
        let mut spots: Vec<(usize, f32)> = self.0.iter().copied().enumerate().collect();
        let larger = |a: &(usize, f32), b: &(usize, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        if spots.len() > most && most > 0 {
            spots.select_nth_unstable_by(most - 1, larger);
        }
        spots.truncate(most);
        spots.retain(|(_, share)| *share > 0.0);
        spots.sort_by(larger);
        spots
    }

    /// The patch that `roll`, between 0 and 1, falls on.
    pub fn sample(&self, roll: f32) -> Option<usize> {
        let mut left = roll;
        let is_it = |share: &f32| {
            left -= share;
            left < 0.0
        };
        let found = self.0.iter().position(is_it);
        // Rounding may have left a little.
        found.or_else(|| self.0.iter().rposition(|share| *share > 0.0))
    }

    pub fn encode(&self, bytes: &mut Vec<u8>) {
        for share in &self.0 {
            bytes.extend((libm::roundf(share * WHOLE) as u16).to_le_bytes());
        }
    }

    pub fn decode(bytes: &[u8]) -> Belief {
        let (shares, _) = bytes.as_chunks::<SHARE_LEN>();
        let share = |bytes: &[u8; SHARE_LEN]| f32::from(u16::from_le_bytes(*bytes)) / WHOLE;
        Belief::over(shares.iter().map(share).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sim;
    use crate::fixtures::{CAMPUS, CONFIG, OFFICE};

    /// At a spawn in the office, with the patch of that.
    fn office() -> (Sim, usize) {
        let sim = Sim::new(CONFIG, OFFICE).unwrap();
        let patch = sim.nav.patch_at(sim.spawns[0].pos.into()).unwrap();
        (sim, patch)
    }

    fn sum(belief: &Belief) -> f32 {
        belief.shares().iter().sum()
    }

    #[test]
    fn it_spreads_no_farther_than_somebody_walks() {
        for map in [OFFICE, CAMPUS] {
            let sim = Sim::new(CONFIG, map).unwrap();
            let nav = &sim.nav;
            let start = nav.patch_at(sim.spawns[0].pos.into()).unwrap();
            let mut belief = Belief::at(start, nav.patches().len());
            for slices in 1..4 {
                belief.spread(nav, 7.0, 0.2, |_, _| 1.0);
                assert!((sum(&belief) - 1.0).abs() < 1e-3);
                let distances = nav.patch_distances([start].into_iter(), 1e4);
                let shares = belief.shares().iter().zip(&distances);
                let farthest = shares
                    .filter(|(share, _)| **share > 0.0)
                    .map(|(_, distance)| *distance)
                    .fold(0.0, f32::max);
                let most = 7.0 * slices as f32;
                assert!(farthest <= most + 0.01, "{farthest} in {slices}");
                assert!(farthest > 0.6 * most, "{farthest} in {slices}");
            }
        }
    }

    #[test]
    fn whoever_stays_is_where_they_were_and_others_go_where_they_are_drawn() {
        let (sim, start) = office();
        let nav = &sim.nav;
        let mut belief = Belief::at(start, nav.patches().len());
        belief.spread(nav, 7.0, 0.7, |_, _| 1.0);
        assert!(belief.shares()[start] > 0.7);

        let distances = nav.patch_distances([start].into_iter(), 1e4);
        let place = (0..distances.len())
            .find(|patch| (6.0..7.0).contains(&distances[*patch]))
            .unwrap();
        let to_place = nav.patch_distances([place].into_iter(), 1e4);
        let drawn = |from: usize, to: usize| {
            if to_place[to] < to_place[from] {
                4.0
            } else {
                1.0
            }
        };
        let share_there = |pull: &dyn Fn(usize, usize) -> f32| {
            let mut belief = Belief::at(start, nav.patches().len());
            belief.spread(nav, 7.0, 0.0, pull);
            belief.near(nav, nav.patches()[place].feet, 3.0)
        };
        assert!(share_there(&drawn) > 2.0 * share_there(&|_, _| 1.0));
    }

    #[test]
    fn what_is_empty_is_cleared_and_the_rest_grows() {
        let mut belief = Belief::over(vec![1.0, 2.0, 1.0, 0.0]);
        belief.clear(&[false, true, false, false]);
        assert_eq!(belief.shares(), [0.5, 0.0, 0.5, 0.0]);
        // Wrong altogether: anywhere else.
        belief.clear(&[true, false, true, false]);
        assert_eq!(belief.shares(), [0.0, 0.5, 0.0, 0.5]);
        belief.clear(&[true; 4]);
        assert_eq!(belief.shares(), [0.25; 4]);
    }

    #[test]
    fn evidence_shifts_it_even_to_where_nothing_was() {
        let mut belief = Belief::over(vec![1.0, 1.0, 0.0, 0.0]);
        belief.heed(&[0.0; 4], 1.0);
        assert_eq!(belief.shares(), [0.5, 0.5, 0.0, 0.0]);
        belief.heed(&[0.0, 1.0, 1.0, 0.0], 0.8);
        let shares = belief.shares();
        assert!(
            shares[1] > 0.6 && shares[2] > 0.15 && shares[0] < 0.2,
            "{shares:?}"
        );
        assert!((sum(&belief) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_largest_shares_are_its_spots_and_a_roll_falls_on_each() {
        let belief = Belief::over(vec![1.0, 4.0, 0.0, 3.0, 2.0]);
        let patches = |most| {
            let spots = belief.spots(most);
            spots.iter().map(|(patch, _)| *patch).collect::<Vec<_>>()
        };
        assert_eq!(patches(2), [1, 3]);
        assert_eq!(patches(9), [1, 3, 4, 0]);
        assert!(patches(0).is_empty());
        for (roll, patch) in [(0.05, 0), (0.2, 1), (0.6, 3), (0.95, 4), (1.0, 4)] {
            assert_eq!(belief.sample(roll), Some(patch), "{roll}");
        }
    }

    #[test]
    fn it_survives_encoding_but_for_rounding() {
        let belief = Belief::over(vec![1.0, 4.0, 0.0, 3.0]);
        let mut bytes = Vec::new();
        belief.encode(&mut bytes);
        assert_eq!(bytes.len(), 4 * SHARE_LEN);
        let decoded = Belief::decode(&bytes);
        for (a, b) in belief.shares().iter().zip(decoded.shares()) {
            assert!((a - b).abs() < 1e-4);
        }
    }
}
