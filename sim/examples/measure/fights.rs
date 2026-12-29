//! How the fights of a match go: shots, hits, kills and grenades.

use std::collections::BTreeMap;
use std::ops::AddAssign;

use fps_sim::state::Player;
use fps_sim::trace::EventKind;

use super::Who;
use crate::common::{Tick, distance};

/// Upper ends of the distance bands in metres. The last band has none.
const BANDS: [f32; 5] = [5.0, 10.0, 15.0, 20.0, 30.0];

/// How often something was the case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub of: u64,
    pub count: u64,
}

impl Share {
    pub fn note(&mut self, is_so: bool) {
        self.of += 1;
        self.count += u64::from(is_so);
    }
}

impl AddAssign for Share {
    fn add_assign(&mut self, other: Share) {
        self.of += other.of;
        self.count += other.count;
    }
}

impl std::fmt::Display for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let percent = 100.0 * self.count as f64 / self.of.max(1) as f64;
        write!(f, "{percent:5.1}%  ({} of {})", self.count, self.of)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fights {
    pub kills: u64,
    pub hits_by_distance: [Share; BANDS.len() + 1],
    pub hits_by_moving: [Share; 2],
    /// Shots at the chest and at the head, of all.
    pub shots_at: [Share; 2],
    pub target_died_first: Share,
    pub mutual_kills: Share,
    pub kills_of_unhurt: Share,
    pub throws: u64,
    pub blast_hits: u64,
    pub blast_kills: u64,
    pub blast_self_hits: u64,
    pub blast_suicides: u64,
    pub burst_ticks: [Share; Who::COUNT],
    /// Plans for a slice at whose beginning the player saw no other.
    pub saw_nobody: [Share; Who::COUNT],
}

impl Fights {
    fn add(&mut self, other: &Fights) {
        self.kills += other.kills;
        self.throws += other.throws;
        self.blast_hits += other.blast_hits;
        self.blast_kills += other.blast_kills;
        self.blast_self_hits += other.blast_self_hits;
        self.blast_suicides += other.blast_suicides;
        self.target_died_first += other.target_died_first;
        self.mutual_kills += other.mutual_kills;
        self.kills_of_unhurt += other.kills_of_unhurt;
        let add = |shares: &mut [Share], others: &[Share]| {
            for (share, other) in shares.iter_mut().zip(others) {
                *share += *other;
            }
        };
        add(&mut self.shots_at, &other.shots_at);
        add(&mut self.hits_by_distance, &other.hits_by_distance);
        add(&mut self.hits_by_moving, &other.hits_by_moving);
        add(&mut self.burst_ticks, &other.burst_ticks);
        add(&mut self.saw_nobody, &other.saw_nobody);
    }
}

/// A bullet that has not arrived yet.
struct Shot {
    target: usize,
    band: usize,
    is_moving: bool,
    target_died: bool,
}

/// Whom a shot from `muzzle` along `direction` is for: the core does not say, but it
/// is whoever is nearest to its line, seen from the shooter.
pub fn target_of(
    shooter: usize,
    muzzle: [f32; 3],
    direction: [f32; 3],
    tick: &Tick,
    alive: &[bool],
) -> Option<(usize, f32)> {
    let alignment = |index: usize| {
        let [x, y, z] = tick.players[index].pos;
        let center = [x, y + 0.9, z];
        let along: f32 = (0..3)
            .map(|axis| (center[axis] - muzzle[axis]) * direction[axis])
            .sum();
        let away = distance(center, muzzle);
        (index, away, along / away)
    };
    (0..alive.len())
        .filter(|index| *index != shooter && alive[*index])
        .map(alignment)
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(index, away, _)| (index, away))
}

/// Which part of the target the shooter aims at: 0 for the middle, 1 for the chest and
/// 2 for the head. The core does not say, but the pitch of the aim does.
fn aimed_part(tick: &Tick, shooter: usize, target: usize) -> usize {
    let [own, other] = [shooter, target].map(|index| tick.players[index]);
    let [x, y, z] = [0, 1, 2].map(|axis| other.pos[axis] - own.pos[axis]);
    let off = |height: f32| {
        let pitch = (y + height - 1.6).atan2(x.hypot(z)).to_degrees() * 100.0;
        (pitch - own.aim.1 as f32).abs()
    };
    let heights = [0.9, 1.25, 1.6].map(off).into_iter().enumerate();
    let nearest = heights.min_by(|a, b| a.1.total_cmp(&b.1));
    nearest.map_or(0, |(part, _)| part)
}

/// Follows the shots, blasts and kills of one match.
pub struct Scorer {
    full_health: u32,
    pub fights: Fights,
    in_flight: BTreeMap<u32, Shot>,
}

impl Scorer {
    pub fn new(full_health: u32) -> Scorer {
        Scorer {
            full_health,
            fights: Fights::default(),
            in_flight: BTreeMap::new(),
        }
    }

    fn finish(&mut self, shot: &Shot, is_hit: bool) {
        self.fights.hits_by_distance[shot.band].note(is_hit);
        self.fights.hits_by_moving[usize::from(shot.is_moving)].note(is_hit);
        self.fights.target_died_first.note(shot.target_died);
    }

    pub fn slice(&mut self, before: &[Player], seats: &[Who], ticks: &[Tick]) {
        let mut positions: Vec<_> = before.iter().map(|player| player.pos).collect();
        let mut alive = vec![true; before.len()];
        let mut kills = Vec::new();
        for tick in ticks {
            for (index, who) in seats.iter().enumerate() {
                if alive[index] {
                    self.fights.burst_ticks[who.index()].note(tick.players[index].burst);
                }
            }
            for event in &tick.events {
                let owner = usize::from(event.owner);
                let mut killed_now = None;
                match event.kind {
                    EventKind::Shot { bullet, direction } => {
                        let found = target_of(owner, event.point, direction, tick, &alive);
                        let Some((target, away)) = found else {
                            continue;
                        };
                        let part = aimed_part(tick, owner, target);
                        for (index, share) in self.fights.shots_at.iter_mut().enumerate() {
                            share.note(part == index + 1);
                        }
                        let shot = Shot {
                            target,
                            band: BANDS.iter().filter(|end| away >= **end).count(),
                            is_moving: distance(positions[owner], tick.players[owner].pos) > 0.01,
                            target_died: false,
                        };
                        self.in_flight.insert(bullet, shot);
                    }
                    EventKind::Hit {
                        bullet,
                        victim,
                        killed,
                    } => {
                        if let Some(shot) = self.in_flight.remove(&bullet) {
                            self.finish(&shot, true);
                        }
                        killed_now = killed.then_some(victim);
                    }
                    EventKind::Impact { bullet } => {
                        if let Some(shot) = self.in_flight.remove(&bullet) {
                            self.finish(&shot, false);
                        }
                    }
                    EventKind::Blast => {}
                    EventKind::BlastHit { victim, killed, .. } => {
                        let is_self = event.owner == victim;
                        self.fights.blast_hits += u64::from(!is_self);
                        self.fights.blast_self_hits += u64::from(is_self);
                        self.fights.blast_kills += u64::from(killed && !is_self);
                        self.fights.blast_suicides += u64::from(killed && is_self);
                        killed_now = killed.then_some(victim);
                    }
                }
                if let Some(victim) = killed_now.map(usize::from) {
                    alive[victim] = false;
                    for shot in self.in_flight.values_mut() {
                        shot.target_died |= shot.target == victim;
                    }
                    if victim != owner {
                        kills.push((owner, victim));
                    }
                }
            }
            for (position, player) in positions.iter_mut().zip(&tick.players) {
                *position = player.pos;
            }
            // Those that left the level do so without an event.
            let gone: Vec<u32> = self
                .in_flight
                .keys()
                .filter(|id| !tick.bullets.iter().any(|bullet| bullet.id == **id))
                .copied()
                .collect();
            for id in gone {
                let shot = self.in_flight.remove(&id).expect("it was listed");
                self.finish(&shot, false);
            }
        }
        self.fights.kills += kills.len() as u64;
        for (killer, victim) in &kills {
            let is_mutual = kills.contains(&(*victim, *killer));
            self.fights.mutual_kills.note(is_mutual);
            let was_unhurt = before[*victim].health == self.full_health;
            self.fights.kills_of_unhurt.note(was_unhurt);
        }
    }
}

/// Prints the sums over matches, each given with its number of players.
pub fn print<'a>(matches: impl Iterator<Item = (usize, &'a Fights)>) {
    let mut total = Fights::default();
    let mut kills = BTreeMap::new();
    for (players, fights) in matches {
        total.add(fights);
        let (sum, count) = kills.entry(players).or_insert((0, 0));
        *sum += fights.kills;
        *count += 1;
    }
    for (players, (sum, count)) in kills {
        let mean = sum as f64 / f64::from(count);
        println!("  kills per match of {players} players: {mean:.1}  ({count} matches)");
    }
    let line = |label: &str, share: Share| println!("  {label:<46}{share}");
    let mut hits = total.hits_by_moving[0];
    hits += total.hits_by_moving[1];
    line("shots that hit", hits);
    for (index, share) in total.hits_by_distance.into_iter().enumerate() {
        let from = if index == 0 { 0.0 } else { BANDS[index - 1] };
        let range = BANDS
            .get(index)
            .map_or(format!("over {from} m"), |to| format!("{from} to {to} m"));
        line(&format!("  from a distance of {range}"), share);
    }
    line("  by a shooter who stands", total.hits_by_moving[0]);
    line("  by a shooter who moves", total.hits_by_moving[1]);
    line("shots at the chest", total.shots_at[0]);
    line("shots at the head", total.shots_at[1]);
    line(
        "shots whose target died before they arrived",
        total.target_died_first,
    );
    line("kills that were mutual in a slice", total.mutual_kills);
    line(
        "kills of who was unhurt as the slice began",
        total.kills_of_unhurt,
    );
    println!(
        "  grenades: {} thrown, {} blast hits, {} blast kills, {} self-hits, {} suicides",
        total.throws,
        total.blast_hits,
        total.blast_kills,
        total.blast_self_hits,
        total.blast_suicides
    );
    for (label, shares) in [
        ("ticks alive that were burst frames", total.burst_ticks),
        ("slices that began with nobody in view", total.saw_nobody),
    ] {
        let mut all = Share::default();
        for share in shares {
            all += share;
        }
        line(label, all);
        for who in Who::all().filter(|who| shares[who.index()].of > 0) {
            line(&format!("  {who}"), shares[who.index()]);
        }
    }
}
