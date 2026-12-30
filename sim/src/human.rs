//! The bot that plays like a person. Four things set it apart from the adaptive one,
//! whose tactics and forecast it uses, see [`crate::adaptive`]:
//!
//! 1. For every enemy out of view it has a [`Belief`] of where that one may be. It
//!    starts from where that one was in sight last, spreads with the time since, and goes on
//!    to the middle of the slice. The bot watches where somebody is likely to show
//!    first, not only whom it sees.
//! 2. It has a goal for several slices: to hunt, to flank, to hold a place, to recover
//!    out of sight, or to deny a place with a grenade. It picks one by playing each
//!    through for a few slices against enemies where they may be, and drops it when it
//!    is reached, takes too long, or no longer fits what it believes. The tactics of a
//!    single slice carry it out.
//! 3. It learns the habits of each enemy, from trails and from what it sees: beside what the
//!    adaptive bot learns, the ways that they take, how fast they go, when in a slice they
//!    have a zone up and when not, how long they hold a place, whether they come back to a
//!    corner, and whether they throw grenades at somebody who stands.
//! 4. It has the limits of a [`Skill`]: it is slow when something new shows up, puts its
//!    zone a little off, forgets, and weighs only so much.
//!
//! Like every bot it knows nothing but its view as a slice begins, the trails that everyone
//! is shown, and its memory. SPEC.md section 7.1 compares that with what a person has.
//!
//! What it remembers beside what every bot does stands behind that, little-endian:
//! `u8 kind` of its goal, or 255, `u8 target`, the index of the enemy that it is about,
//! `u8 age` in slices, `u8 hope`, how sure it was of the enemy as it picked the goal, up
//! to 255, `place: 3 x f32`, `shun: 3 x f32`, what the way there stays away from, `u8
//! since_death` in slices, `u8 repeats`, how often in a row it has picked the same tactic,
//! `went: 2 x 3 x f32`, where its last plan leads after half of the slice and at the end,
//! then per player:
//!
//! - `frags: i32`,
//! - `streak: u8`, for how many slices it has seen that player hold a place, `holds: u8`,
//!   how long that one usually does, in sixteenths of a slice, `returns: u8`, how much it
//!   tends to come back to where it was seen last, `throws: u8`, how much it tends to throw
//!   at somebody who stands, both up to 255,
//! - `pace: u8`, how fast it goes when it goes, up to 255 for a burst, or 0 if it does not
//!   know,
//! - `rhythm: 6 x u8`, for each sixth of a slice how much it tends to have a zone up then, up
//!   to 255, and 128 before the bot has seen it,
//! - per patch of the grid `haunt: u8`, how much that player has been there,
//! - per patch `share: u16`, the belief.
//!
//! The record of its own seat means nothing. Then follow the lessons of an adaptive bot.

use std::collections::BTreeMap;
use std::ops::Range;

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::adaptive::{
    Case, EXPERIENCE, Forecast, Habits, Lessons, Move, Rival, Tactic, bystanders, caution, chances,
    impatience, is_reborn, leanings, options,
};
use crate::belief::{Belief, SHARE_LEN};
use crate::bot::{Bot, Coming, Style, Target, flat, is_body_in_view, prefixed};
use crate::grenade::Blast;
use crate::memory::Memory;
use crate::nav::Ways;
use crate::plan::{Frame, Plan, Window, Zone};
use crate::resolve;
use crate::rng::Rng;
use crate::skill::Skill;
use crate::spawning::spawns_of;
use crate::state::{Bullet, Player, State, put_vector, state_hash};
use crate::trail::Trail;
use crate::zone::{Cone, eye};

const HEADER_LEN: usize = 54;
const HABITS_LEN: usize = 9 + BEATS;
const NO_GOAL: u8 = u8::MAX;

/// Closer to a place than this, in metres, it has got there.
const REACHED: f32 = 3.0;
/// Slices after which it gives up on a way.
const PATIENCE: u8 = 12;
/// Slices for which it holds a place, before chance and what it knows of the enemy.
const HOLD_FOR: u8 = 2;
/// A goal is off once less than this share of what it hoped for is left.
const DOUBTFUL: f32 = 0.4;
/// Metres around a place in which somebody counts as there.
const AROUND: f32 = 5.0;
/// How far a flank stays from where the enemy would see it first, and how many times
/// as long as the shortest way it is at most.
const DETOUR_RADIUS: f32 = 5.0;
const LONGEST_DETOUR: usize = 3;
/// How sure it has to be that somebody is close to a place to throw there.
const WORTH_A_GRENADE: f32 = 0.35;
/// How sure to fight an enemy out of view as if it were there.
const SURE: f32 = 0.5;

/// Share of the slice for which everybody stays where they are, and what is added for
/// those who tend to stand, to hold a place for long, and to be found where they were
/// before.
const STAYS: f32 = 0.15;
const STILL_STAYS: f32 = 0.3;
const HOLDS_STAYS: f32 = 0.15;
const RETURNS_STAYS: f32 = 0.35;
/// What is left of that for one who is on the move.
const MOVING_STAYS: f32 = 0.5;
/// How much somebody's haunts, a tendency to rush, and the way that a trail ends draw them
/// along.
const HAUNT_PULL: f32 = 3.0;
const RUSH_PULL: f32 = 2.0;
const WAY_PULL: f32 = 3.0;
/// Into how many parts it divides a slice to tell when somebody watches, for how many ticks
/// it has to see one of them, what it takes a part for that it has not seen, below what
/// somebody rarely watches then, and above what usually.
const BEATS: usize = 6;
const LEAST_BEAT: usize = 3;
const UNKNOWN_BEAT: u8 = 128;
const RARELY: u8 = 80;
const USUALLY: u8 = 176;
/// The share of all places where somebody may be that has to come into sight for it to
/// expect a contact, and how many ticks at a time it thinks ahead to find out when.
const CONTACT: f32 = 0.2;
const CONTACT_STEP: usize = 5;
/// The part of a slice for which it stops to watch in the end if it expects none.
const LOOKOUT_PART: usize = 4;
/// It looks at every so manieth point of a trail.
const TRAIL_STEP: usize = 5;
/// What having been at a place adds to a haunt, and the share that it loses in a slice.
const HAUNT: u8 = 64;
const HAUNT_FADES: u8 = 32;
/// How much it trusts what it concludes from a bullet, a grenade, and being hurt.
const TRUST_BULLET: f32 = 0.97;
const TRUST_GRENADE: f32 = 0.5;
const TRUST_HURT: f32 = 0.8;

/// How likely it has to have been that somebody was where it is hurt from for that to be
/// no surprise, and what that adds to the haunts there.
const EXPECTED: f32 = 0.3;
const HURT_HAUNT: f32 = 48.0;

/// How many of the likeliest places it thinks about, all enemies together.
const SPOTS: usize = 20;
/// How much less it minds where somebody would show than where somebody may be in sight.
const SHOWS: f32 = 0.7;
/// Somebody this many metres away matters half as much as next to it.
const NEARNESS: f32 = 20.0;
/// The zones it thinks of, in metres, before the limits of the config.
const RADII: [f32; 4] = [0.5, 1.0, 1.75, 3.0];
/// How much every tick that a zone takes to aim takes off its worth: after four of them,
/// half is left. So a zone is only as large as it is unsure where somebody shows.
const LATE: f32 = 0.25;
/// What a whole slice of turning costs of all that there is to watch.
const TURNING: f32 = 0.8;
/// Its zones are at least this many times as large as they are usually off.
const MARGIN: f32 = 1.5;
/// The zone that it raises without anything to expect.
const WALKING_RADIUS: f32 = 1.0;
/// Nobody watches a place closer than this.
const NEAREST_WATCHED: f32 = 1.5;

/// What a tactic that serves the goal is worth on top of what it brings, in percent of a
/// life, and what every repetition of a tactic costs.
const PURPOSE: f32 = 6.0;
const REPETITION: f32 = 4.0;
/// What the next slice counts, compared with this one, when it plays a goal through.
const LATER: f32 = 0.8;
/// Enemies farther away than this do not matter for the slice, nor do those out of view
/// but for the nearest few.
const FAR: f32 = 45.0;
const IMAGINED: usize = 2;
/// Slices for which a death makes it reckless.
const TILTED_FOR: u8 = 3;
/// How many places it looks at for one to hold.
const PLACES: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    /// Goes to where the enemy most likely is.
    Hunt = 0,
    /// The same by another way than the shortest.
    Flank = 1,
    /// Watches from a good place how the enemy would come.
    Hold = 2,
    /// Gets out of sight, banks time, and waits there.
    Recover = 3,
    /// Throws a grenade at where the enemy most likely is, and waits.
    Deny = 4,
}

const KINDS: [Kind; 5] = [
    Kind::Hunt,
    Kind::Flank,
    Kind::Hold,
    Kind::Recover,
    Kind::Deny,
];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Goal {
    kind: Kind,
    /// Whom it is about.
    target: usize,
    age: u8,
    /// Share of the belief that was around the enemy's place as it was picked.
    hope: u8,
    /// Where it leads.
    place: [f32; 3],
    /// Where the enemy would be. For a flank, where the shortest way comes into its view.
    shun: [f32; 3],
}

/// What it knows of another player, beside the lessons.
#[derive(Clone, Debug, PartialEq)]
struct Opponent {
    frags: i32,
    streak: u8,
    holds: u8,
    returns: u8,
    throws: u8,
    /// How fast it goes when it goes, as a share of a burst. 0 before it has seen that.
    pace: u8,
    /// By part of a slice, how much it tends to have a zone up then.
    rhythm: [u8; BEATS],
    haunts: Vec<u8>,
    belief: Belief,
}

#[derive(Clone, Debug, PartialEq)]
struct Mind {
    goal: Option<Goal>,
    since_death: u8,
    repeats: u8,
    /// Where its last plan leads after half of the slice and at the end.
    went: [[f32; 3]; 2],
    /// By player index.
    opponents: Vec<Opponent>,
}

fn share(value: u8) -> f32 {
    f32::from(value) / 255.0
}

/// A tendency after another chance to show it, which counts a quarter.
fn tend(habit: &mut u8, is_so: bool) {
    let goal = if is_so { u16::from(u8::MAX) } else { 0 };
    *habit = ((3 * u16::from(*habit) + goal) / 4) as u8;
}

/// Somebody of whom only the place matters.
fn someone_at(feet: Vector, player: &Player) -> Player {
    Player {
        pos: feet.into(),
        ..*player
    }
}

impl Mind {
    /// Before it has seen anything: everyone is at some spawn point of theirs.
    fn new(sim: &Sim, seen: &State) -> Mind {
        let count = sim.nav.patches().len();
        // Sides repeat after two players, and without sides all have the same spawns.
        let beliefs = [0, 1].map(|player| {
            let mut spawns = vec![0.0; count];
            for spawn in spawns_of(&sim.spawns, player) {
                if let Some(patch) = sim.nav.patch_at(spawn.pos.into()) {
                    spawns[patch] = 1.0;
                }
            }
            Belief::over(spawns)
        });
        let opponent = |(index, player): (usize, &Player)| Opponent {
            frags: player.frags,
            streak: 0,
            holds: 0,
            returns: 0,
            throws: 0,
            pace: 0,
            rhythm: [UNKNOWN_BEAT; BEATS],
            haunts: vec![0; count],
            belief: beliefs[index % 2].clone(),
        };
        Mind {
            goal: None,
            since_death: u8::MAX,
            repeats: 0,
            went: [[0.0; 3]; 2],
            opponents: seen.players.iter().enumerate().map(opponent).collect(),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (header, places) = self
            .goal
            .map_or(([NO_GOAL, 0, 0, 0], [[0.0; 3]; 2]), |goal| {
                let header = [goal.kind as u8, goal.target as u8, goal.age, goal.hope];
                (header, [goal.place, goal.shun])
            });
        bytes.extend(header);
        for place in places {
            put_vector(&mut bytes, place);
        }
        bytes.extend([self.since_death, self.repeats]);
        for place in self.went {
            put_vector(&mut bytes, place);
        }
        for opponent in &self.opponents {
            bytes.extend(opponent.frags.to_le_bytes());
            bytes.extend([
                opponent.streak,
                opponent.holds,
                opponent.returns,
                opponent.throws,
                opponent.pace,
            ]);
            bytes.extend(opponent.rhythm);
            bytes.extend(&opponent.haunts);
            opponent.belief.encode(&mut bytes);
        }
        bytes
    }

    /// The mind at the start of `bytes`, and what comes after it.
    fn decode(bytes: &[u8], player_count: usize, patch_count: usize) -> Option<(Mind, &[u8])> {
        let (header, bytes) = bytes.split_first_chunk::<HEADER_LEN>()?;
        let ([kind, target, age, hope], header) = header.split_first_chunk()?;
        let (places, header) = header.split_first_chunk::<24>()?;
        let ([since_death, repeats], went) = header.split_first_chunk()?;
        let place = |bytes: &[u8], index: usize| {
            let (words, _) = bytes.as_chunks::<4>();
            let place = [0, 1, 2].map(|axis| f32::from_le_bytes(words[3 * index + axis]));
            place.iter().all(|value| value.is_finite()).then_some(place)
        };
        let goal = if *kind == NO_GOAL {
            None
        } else {
            Some(Goal {
                kind: *KINDS.get(usize::from(*kind))?,
                target: usize::from(*target),
                age: *age,
                hope: *hope,
                place: place(places, 0)?,
                shun: place(places, 1)?,
            })
        };
        if usize::from(*target) >= player_count {
            return None;
        }
        let record_len = HABITS_LEN + (1 + SHARE_LEN) * patch_count;
        let (records, lessons) = bytes.split_at_checked(record_len * player_count)?;
        let opponent = |record: &[u8]| {
            let (frags, record) = record.split_first_chunk()?;
            let ([streak, holds, returns, throws, pace], record) = record.split_first_chunk()?;
            let (rhythm, record) = record.split_first_chunk()?;
            let (haunts, belief) = record.split_at_checked(patch_count)?;
            Some(Opponent {
                frags: i32::from_le_bytes(*frags),
                streak: *streak,
                holds: *holds,
                returns: *returns,
                throws: *throws,
                pace: *pace,
                rhythm: *rhythm,
                haunts: haunts.to_vec(),
                belief: Belief::decode(belief),
            })
        };
        let mind = Mind {
            goal,
            since_death: *since_death,
            repeats: *repeats,
            went: [place(went, 0)?, place(went, 1)?],
            opponents: records
                .chunks_exact(record_len)
                .map(opponent)
                .collect::<Option<_>>()?,
        };
        Some((mind, lessons))
    }

    /// Takes in what the bot sees as a slice begins, and what may have happened since it
    /// planned the one `before`. Returns whether anything of that is new to it.
    fn observe(&mut self, bot: &Bot, before: &Memory, lessons: &Lessons, skill: &Skill) -> bool {
        let Bot { sim, own, .. } = *bot;
        let Sim { config, nav, .. } = sim;
        let seen = &bot.state.players;
        let was = before.own();
        let has_died = is_reborn(&was, &own, config, &sim.spawns);
        let is_hurt = has_died || own.health < was.health;
        self.since_death = if has_died {
            0
        } else {
            self.since_death.saturating_add(1)
        };
        if let Some(goal) = &mut self.goal {
            goal.age = goal.age.saturating_add(1);
        }
        let is_in_view = |index: usize| index != bot.index && seen[index].is_alive();
        let sees_anyone = (0..seen.len()).any(is_in_view);

        let was_in_view = |index: usize| before.in_view(index).is_some();
        let deaths = self.deaths(bot, before, has_died);

        let eye_height = Vector::Y * config.eye_height;
        let patches = nav.patches();
        let empty: Vec<bool> = patches
            .iter()
            .map(|patch| is_body_in_view(sim, &own, &someone_at(patch.feet, &own)))
            .collect();
        let reborn = [0, 1].map(|player| self.reborn(bot, player));
        let others = || (0..seen.len()).filter(|index| *index != bot.index);
        // Those of whom neither a trail nor the view tells where they are now.
        let is_at_large = |index: &usize| !is_in_view(*index) && !bot.is_settled(*index);
        let at_large = others().filter(is_at_large).count();

        // Who can have hurt it: who sees where it is, or where it was. Most fights are
        // late in a slice, when somebody has got somewhere.
        let [middle, end] = self.went;
        let sees_it = |feet: Vector| {
            let other = someone_at(feet, &own);
            let places = [(was.pos, 0.2), (middle, 0.4), (end, 0.4)].into_iter();
            let seen = places.filter(|(place, _)| bot.is_seen_at((*place).into(), &other));
            seen.map(|(_, weight)| weight).sum::<f32>()
        };
        let hurt_from: Option<Vec<f32>> = (is_hurt && !sees_anyone)
            .then(|| patches.iter().map(|patch| sees_it(patch.feet)).collect());
        // Of the others, whoever came by such a place.
        let places_of = |index: usize| {
            let trails = bot.trails_of(index);
            trails.flat_map(|trail| trail.path.iter().step_by(TRAIL_STEP))
        };
        let suspects = if hurt_from.is_some() {
            let came_by = |index: &usize| places_of(*index).any(|feet| sees_it(*feet) > 0.0);
            let settled = others().filter(|index| bot.is_settled(*index));
            settled.filter(came_by).count()
        } else {
            0
        };

        // Where each bullet in view can have come from. Nobody can see whose it is, so it
        // tells nothing if somebody whose place is known can have fired it.
        let origins = |bullet: &Bullet| {
            let (pos, back) = (Vector::from(bullet.pos), -Vector::from(bullet.vel));
            let back = back.normalize_or(Vector::Y);
            let wall = sim.level.cast_ray(pos, back, FAR * 4.0);
            let wall = wall.unwrap_or(FAR * 4.0);
            let is_on_line = |feet: Vector| {
                let eye = feet + eye_height;
                let along = (eye - pos).dot(back).clamp(0.0, wall);
                let aside = pos + back * along - eye;
                // Not on the other side of a wall beside it.
                aside.length() < nav.patch_size() && sim.level.cast_ray(eye, aside, 1.0).is_none()
            };
            let is_known = others().any(|index| {
                places_of(index).any(|feet| is_on_line(*feet))
                    || is_in_view(index) && is_on_line(seen[index].pos.into())
            });
            let weigh = |feet: Vector| if is_on_line(feet) { 1.0 } else { 0.0 };
            (!is_known)
                .then(|| -> Vec<f32> { patches.iter().map(|patch| weigh(patch.feet)).collect() })
        };
        let bullets = bot.state.bullets.iter();
        let bullets = bullets.filter(|bullet| usize::from(bullet.owner) != bot.index);
        let bullets: Vec<Vec<f32>> = bullets.filter_map(origins).collect();

        let to_own = bot.patches_to_own();
        let elapsed = bot.state.slice_index.wrapping_sub(before.slice_index);
        let ticks = f32::from(config.ticks_per_slice) * elapsed as f32;
        let is_standing = flat(Vector::from(own.pos) - Vector::from(was.pos)).length()
            < config.stride(false) * 10.0;

        let mut has_news = is_hurt && !sees_anyone;
        for (index, opponent) in self.opponents.iter_mut().enumerate() {
            let player = &seen[index];
            opponent.frags = player.frags;
            if index == bot.index {
                continue;
            }
            for haunt in &mut opponent.haunts {
                *haunt -= haunt.div_ceil(HAUNT_FADES);
            }
            let grenades = bot.state.grenades.iter();
            // One that was thrown in the slice before.
            let thrown = grenades.copied().find(|grenade| {
                usize::from(grenade.owner) == index
                    && grenade.wait == config.grenade_cooldown_slices
            });
            has_news |= thrown.is_some_and(|grenade| grenade.is_live());
            if is_standing && (thrown.is_some() || is_in_view(index)) {
                tend(&mut opponent.throws, thrown.is_some());
            }

            let trail = bot.trails_of(index).next_back();
            if trail.is_some() {
                opponent.follow(bot, index);
            }
            if is_in_view(index) {
                has_news |= !was_in_view(index);
                if let Some(patch) = nav.patch_at(player.pos.into()) {
                    opponent.belief = Belief::at(patch, patches.len());
                    if trail.is_none() {
                        opponent.sight(sim, patch, before.last_seen_at(index), player);
                    }
                }
                continue;
            }
            if trail.is_some_and(|trail| trail.died) {
                opponent.belief = reborn[index % 2].clone();
                opponent.belief.clear(&empty);
                continue;
            }
            let end = trail.and_then(|trail| nav.patch_at(trail.end()));
            if let Some(end) = end {
                opponent.belief = Belief::at(end, patches.len());
                if bot.is_settled(index) {
                    continue;
                }
            }
            // It may have stood still or gone anywhere, since it was in sight last if it was.
            opponent.end_streak();
            let ticks = trail.map_or(ticks, |trail| trail.ticks_ago(config) as f32);
            let habits = lessons.habits(index);
            opponent.belief = opponent.later(bot, index, habits, &to_own, ticks);
            opponent.belief.mix(&reborn[index % 2], deaths[index]);
            let belief = &mut opponent.belief;
            belief.clear(&empty);

            for evidence in &bullets {
                belief.heed(evidence, TRUST_BULLET / at_large as f32);
                belief.clear(&empty);
            }
            if let Some(grenade) = thrown {
                let ticks = i32::from(config.grenade_fuse_ticks) - grenade.fuse;
                let pos = Vector::from(grenade.pos);
                let flown = config.grenade_speed * config.dt * ticks.max(1) as f32;
                let weigh = |feet: Vector| {
                    let eye = feet + eye_height;
                    let above = pos + eye_height;
                    let is_near = eye.distance(pos) < flown;
                    let is_open = || sim.level.cast_ray(eye, above - eye, 1.0).is_none();
                    if is_near && is_open() { 1.0 } else { 0.0 }
                };
                let evidence: Vec<f32> = patches.iter().map(|patch| weigh(patch.feet)).collect();
                belief.heed(&evidence, TRUST_GRENADE);
                belief.clear(&empty);
            }
            if let Some(evidence) = &hurt_from {
                // If that is where it thought, the enemy is one who stays.
                let expected: f32 = belief.weigh(evidence);
                if at_large == 1 && suspects == 0 {
                    tend(&mut opponent.returns, expected > EXPECTED);
                    for (haunt, weight) in opponent.haunts.iter_mut().zip(evidence) {
                        *haunt = haunt.saturating_add((HURT_HAUNT * weight) as u8);
                    }
                }
                belief.heed(evidence, TRUST_HURT / (at_large + suspects) as f32);
                belief.clear(&empty);
            }
            // Forgets a little.
            let anywhere = |is_empty: &bool| if *is_empty { 0.0 } else { 1.0 };
            let anywhere = Belief::over(empty.iter().map(anywhere).collect());
            belief.mix(&anywhere, skill.blur);
        }
        if hurt_from.is_some() {
            self.goal = None;
        }
        has_news
    }

    /// How likely each player is to have died in the slice before, by what it saw of that and
    /// by what everyone has scored since.
    fn deaths(&self, bot: &Bot, before: &Memory, has_died: bool) -> Vec<f32> {
        let seen = &bot.state.players;
        let scored: Vec<i32> = self
            .opponents
            .iter()
            .zip(seen)
            .map(|(opponent, player)| player.frags.saturating_sub(opponent.frags).max(0))
            .collect();
        let was_in_view = |index: usize| before.in_view(index).is_some();
        let known = || bot.trails.iter().filter(|trail| trail.died);
        let is_unclear =
            |index: usize| index != bot.index && !seen[index].is_alive() && !bot.is_settled(index);
        let count = |is_it: &dyn Fn(usize) -> bool| {
            (0..seen.len()).filter(|index| is_it(*index)).count() as i32
        };
        let unclear = count(&is_unclear);
        let gone = count(&|index| is_unclear(index) && was_in_view(index));

        // Whom it saw is whom it shot, as a rule.
        let own_known = known().filter(|trail| was_in_view(trail.player)).count() as i32;
        let own_known = own_known.min(scored[bot.index]);
        let own_kills = (scored[bot.index] - own_known) as f32;
        // What the others have scored, less those of whom it is clear whom they killed.
        let all_others = scored.iter().sum::<i32>() - scored[bot.index];
        let explained = known().count() as i32 - own_known + i32::from(has_died);
        let left = (all_others - explained).max(0) as f32 / all_others.max(1) as f32;

        let died = |index: usize| {
            if !is_unclear(index) {
                return if known().any(|trail| trail.player == index) {
                    1.0
                } else {
                    0.0
                };
            }
            let by_own = match gone {
                0 => own_kills / unclear as f32,
                gone if was_in_view(index) => own_kills / gone as f32,
                _ => 0.0,
            };
            let killers = scored.iter().enumerate();
            let killers = killers.filter(|(other, _)| *other != bot.index && *other != index);
            let by_others = killers.map(|(other, scored)| {
                // Nobody scores by their own death.
                let victims = unclear - i32::from(is_unclear(other));
                *scored as f32 / victims.max(1) as f32
            });
            (by_own + left * by_others.sum::<f32>()).min(1.0)
        };
        (0..seen.len()).map(died).collect()
    }

    /// Where the player at index `player`, or another one of its side, would be if it had
    /// just died: at the spawn point that is farthest from everybody else, of whom it knows
    /// where some are. On a map with sides, at any of its own.
    fn reborn(&self, bot: &Bot, player: usize) -> Belief {
        let sim = bot.sim;
        let mut weights = vec![0.0; sim.nav.patches().len()];
        if sim.has_sides() {
            let spawns = spawns_of(&sim.spawns, player);
            for patch in spawns.filter_map(|spawn| sim.nav.patch_at(spawn.pos.into())) {
                weights[patch] = 1.0;
            }
            return Belief::over(weights);
        }
        let in_view = bot.state.players.iter().filter(|player| player.is_alive());
        let others = (0..bot.state.players.len()).filter_map(|index| bot.trail_of(index));
        let living: Vec<Vector> = in_view
            .map(|player| player.pos.into())
            .chain(others.map(Trail::end))
            .collect();
        let nearest = |pos: [f32; 3]| {
            let distances = living.iter().map(|feet| feet.distance(pos.into()));
            distances.fold(f32::INFINITY, f32::min)
        };
        let farthest = sim
            .spawns
            .iter()
            .map(|spawn| nearest(spawn.pos))
            .fold(0.0, f32::max);
        for spawn in &sim.spawns {
            if let Some(patch) = sim.nav.patch_at(spawn.pos.into()) {
                let share = nearest(spawn.pos) / farthest.max(1.0);
                weights[patch] += share * share * share * share;
            }
        }
        Belief::over(weights)
    }
}

impl Bot<'_> {
    /// Metres to walk to where it is, by patch.
    fn patches_to_own(&self) -> Vec<f32> {
        let nav = &self.sim.nav;
        let own_patch = nav.patch_at(self.own.pos.into());
        nav.patch_distances(own_patch.into_iter(), f32::INFINITY)
    }

    /// Whether the trail of the player at `index` tells what has become of it: it was in
    /// sight up to the end of the slice, or up to its death.
    fn is_settled(&self, index: usize) -> bool {
        let last = self.trails_of(index).next_back();
        last.is_some_and(|trail| trail.died || trail.ticks_ago(&self.sim.config) == 0)
    }
}

impl Opponent {
    /// Learns from where it went in the slice before, as the player at `index`, as far as
    /// the bot had it in sight.
    fn follow(&mut self, bot: &Bot, index: usize) {
        let Sim { config, nav, .. } = bot.sim;
        self.end_streak();
        let steps: usize = bot.trails_of(index).map(|trail| trail.path.len() - 1).sum();
        // A glimpse does not tell how fast it goes.
        if steps >= TRAIL_STEP {
            let length: f32 = bot.trails_of(index).map(Trail::length).sum();
            let most = config.stride(true) * steps as f32;
            let pace = (255.0 * length / most).clamp(1.0, 255.0);
            self.pace = if self.pace == 0 {
                pace as u8
            } else {
                ((3.0 * f32::from(self.pace) + pace) / 4.0) as u8
            };
        }
        let mut beats = [(0, 0); BEATS];
        for trail in bot.trails_of(index) {
            for (tick, is_watching) in (trail.first_tick..).zip(&trail.watching) {
                let (seen, watched) = &mut beats[beat(tick, config.ticks_per_slice)];
                *seen += 1;
                *watched += usize::from(*is_watching);
            }
        }
        for (rhythm, (seen, watched)) in self.rhythm.iter_mut().zip(beats) {
            if seen >= LEAST_BEAT {
                *rhythm = ((3 * usize::from(*rhythm) + 255 * watched / seen) / 4) as u8;
            }
        }
        if let Some(trail) = bot.trail_of(index).filter(|_| bot.is_settled(index))
            && let Some(end) = nav.patch_at(trail.end())
        {
            let is_back = self.haunts[end] >= HAUNT / 2;
            tend(&mut self.returns, is_back);
        }
        let places = bot.trails_of(index).flat_map(|trail| {
            let places = trail.path.iter().step_by(TRAIL_STEP).copied();
            places.chain([trail.end()])
        });
        self.haunt(places.filter_map(|feet| nav.patch_at(feet)).collect());
    }

    /// Sees that it is at `patch`, and that it was at `last` some slices ago.
    fn sight(&mut self, sim: &Sim, patch: usize, last: Option<([f32; 3], u8)>, now: &Player) {
        let nav = &sim.nav;
        let mut patches = vec![patch];
        if let Some((pos, age)) = last {
            let moved = Vector::from(pos).distance(now.pos.into());
            if age == 0 {
                if moved < sim.config.player_radius {
                    self.streak = self.streak.saturating_add(1);
                } else {
                    self.end_streak();
                }
                let path = nav.path(pos.into(), now.pos.into());
                patches.extend(path.into_iter().filter_map(|feet| nav.patch_at(feet)));
            } else {
                self.end_streak();
                tend(&mut self.returns, moved < REACHED);
            }
        }
        self.haunt(patches);
    }

    /// The first part of a slice in which it rarely has a zone up, if it usually has one in
    /// another.
    fn gap(&self) -> Option<usize> {
        let has_rhythm = self.rhythm.iter().any(|beat| *beat > USUALLY);
        let gap = self.rhythm.iter().position(|beat| *beat < RARELY);
        gap.filter(|_| has_rhythm)
    }

    /// The `plan` that somebody else would make in its place, without a zone when it rarely
    /// has one up.
    fn in_rhythm(&self, mut plan: Plan, ticks: u16) -> Plan {
        if self.gap().is_none() {
            return plan;
        }
        let mut windows = Vec::new();
        for window in &plan.windows {
            let mut start = window.start;
            let watched: Vec<bool> = (window.start..window.end)
                .map(|tick| self.rhythm[beat(tick.into(), ticks)] >= RARELY)
                .collect();
            for run in watched.chunk_by(|a, b| a == b) {
                let end = start + run.len() as u16;
                if run[0] {
                    let kept = window.kept && start == window.start;
                    windows.push(Window {
                        start,
                        end,
                        kept,
                        ..*window
                    });
                }
                start = end;
            }
        }
        plan.windows = windows;
        plan
    }

    /// It has been at all these patches.
    fn haunt(&mut self, mut patches: Vec<usize>) {
        patches.sort_unstable();
        patches.dedup();
        for patch in patches {
            self.haunts[patch] = self.haunts[patch].saturating_add(HAUNT);
        }
    }

    fn end_streak(&mut self) {
        if self.streak > 0 {
            let slices = u16::from(self.streak.min(15)) * 16;
            self.holds = ((u16::from(self.holds) + slices) / 2) as u8;
            self.streak = 0;
        }
    }

    /// Where it may be once `ticks` more are over, as the player at `index` with these
    /// `habits`: it stays or goes, as fast as it usually does, and more likely on the way
    /// that its trail ends, along its haunts, and to the bot if it is one who comes.
    fn later(&self, bot: &Bot, index: usize, habits: Habits, to_own: &[f32], ticks: f32) -> Belief {
        let Sim { config, nav, .. } = bot.sim;
        let velocity = bot.trail_of(index).map_or(Vector::ZERO, Trail::velocity);
        let way = flat(velocity).normalize_or_zero();
        let stay = STAYS
            + STILL_STAYS * share(habits.still)
            + HOLDS_STAYS * share(self.holds)
            + RETURNS_STAYS * share(self.returns);
        let stay = if way != Vector::ZERO {
            MOVING_STAYS * stay
        } else {
            stay
        };
        // Until it knows better, as fast as anyone can.
        let pace = if self.pace == 0 {
            1.0
        } else {
            share(self.pace)
        };
        let rushes = share(habits.rushes);
        let patches = nav.patches();
        let mut belief = self.belief.clone();
        let reach = ticks * config.stride(true) * pace;
        belief.spread(nav, reach, stay, |from, to| {
            let comes = if to_own[to] < to_own[from] {
                1.0 + RUSH_PULL * rushes
            } else {
                1.0
            };
            let step = flat(patches[to].feet - patches[from].feet).normalize_or_zero();
            comes
                * (1.0 + HAUNT_PULL * share(self.haunts[to]))
                * (1.0 + WAY_PULL * step.dot(way).max(0.0))
        });
        belief
    }
}

/// The part of a slice of so many `ticks` that a tick is in.
fn beat(tick: usize, ticks: u16) -> usize {
    (tick * BEATS / usize::from(ticks)).min(BEATS - 1)
}

/// Plans a slice for the player that `bot` is.
pub fn plan(bot: &Bot, skill: &Skill, memory: &[u8]) -> (Plan, Vec<u8>) {
    let Bot {
        sim,
        state: seen,
        index,
        ..
    } = *bot;
    let count = seen.players.len();
    let decoded = Memory::decode(memory, index, count).and_then(|(memory, more)| {
        let (mind, lessons) = Mind::decode(more, count, sim.nav.patches().len())?;
        Some((memory, mind, Lessons::decode(lessons, count)))
    });
    let is_first = decoded.is_none();
    let (mut memory, mut mind, mut lessons) = decoded.unwrap_or_else(|| {
        let lessons = Lessons::decode(&[], count);
        (Memory::new(seen, index), Mind::new(sim, seen), lessons)
    });

    lessons.learn(&memory, bot);
    // Whoever moves shows where it is to those who have it in sight.
    let moved = Vector::from(memory.own().pos).distance(bot.own.pos.into());
    let has_moved = moved >= sim.config.trail_min_distance;
    let is_new = is_first || memory.slice_index != seen.slice_index;
    // The same state again tells it nothing.
    let is_surprised = is_new && mind.observe(bot, &memory, &lessons, skill);
    bot.update(&mut memory, true);
    let plan = if bot.own.is_alive() {
        let mut thinker = Thinker::new(bot, &memory, &mut mind, &mut lessons, skill);
        thinker.has_moved = has_moved;
        thinker.act(is_surprised)
    } else {
        Plan::default()
    };
    let more = [mind.encode(), lessons.encode()].concat();
    (plan, memory.encode(&more))
}

/// Somewhere an enemy out of view may be.
struct Spot {
    feet: Vector,
    /// How likely it is there, and how much that matters.
    weight: f32,
    player: usize,
}

/// A goal with what it takes to follow it.
struct Way {
    goal: Goal,
    route: Vec<Vector>,
    /// The frames of the throw and its blast, for [`Kind::Deny`].
    throw: Option<(Vec<Frame>, Blast)>,
}

/// The bot in front of its slice, with all that it knows.
struct Thinker<'a> {
    bot: &'a Bot<'a>,
    memory: &'a Memory,
    mind: &'a mut Mind,
    lessons: &'a mut Lessons,
    skill: &'a Skill,
    /// Whether it left a trail for those who had it in sight.
    has_moved: bool,
    /// Where those out of view may be in the middle of the slice, by player. `None` for
    /// the others.
    soon: Vec<Option<Belief>>,
    spots: Vec<Spot>,
    /// The ways to where it is.
    ways: Ways<'a>,
}

impl<'a> Thinker<'a> {
    fn new(
        bot: &'a Bot<'a>,
        memory: &'a Memory,
        mind: &'a mut Mind,
        lessons: &'a mut Lessons,
        skill: &'a Skill,
    ) -> Thinker<'a> {
        let nav = &bot.sim.nav;
        let ways = nav.ways_to(bot.own.pos.into());
        let unseen = || {
            let players = bot.state.players.iter().enumerate();
            let unseen =
                players.filter(|(index, player)| *index != bot.index && !player.is_alive());
            unseen.map(|(index, _)| index)
        };
        let most = SPOTS / unseen().count().max(1);
        let mut spots = Vec::new();
        let mut soon = vec![None; bot.state.players.len()];
        let to_own = bot.patches_to_own();
        let half = bot.ticks as f32 / 2.0;
        for player in unseen() {
            let habits = lessons.habits(player);
            let belief = mind.opponents[player].later(bot, player, habits, &to_own, half);
            let belief = soon[player].insert(belief);
            for (patch, share) in belief.spots(most.max(4)) {
                let feet = nav.patches()[patch].feet;
                let weight = share / (1.0 + ways.distance(feet) / NEARNESS);
                spots.push(Spot {
                    feet,
                    weight,
                    player,
                });
            }
        }
        Thinker {
            bot,
            memory,
            mind,
            lessons,
            skill,
            has_moved: false,
            soon,
            spots,
            ways,
        }
    }

    /// Where the player may be in the middle of the slice.
    fn soon(&self, player: usize) -> &Belief {
        let belief = self.soon[player].as_ref();
        belief.unwrap_or(&self.mind.opponents[player].belief)
    }

    /// A hunt goes after its enemy wherever a trail shows that one to go.
    fn chase(&mut self) {
        let bot = self.bot;
        let hunt = self.mind.goal.filter(|goal| goal.kind == Kind::Hunt);
        if let Some(goal) = hunt
            && let Some(trail) = bot.trail_of(goal.target)
        {
            let place = bot.soon(goal.target, trail.end());
            let sure = self.soon(goal.target).near(&bot.sim.nav, place, AROUND);
            self.mind.goal = Some(Goal {
                hope: (sure * 255.0) as u8,
                place: place.into(),
                shun: place.into(),
                ..goal
            });
        }
    }

    /// Chance, which is the same whenever it sees the same.
    fn dice(&self, salt: u8) -> Rng {
        let own = &self.bot.own;
        let mut bytes = self.bot.state.slice_index.to_le_bytes().to_vec();
        bytes.extend([self.bot.index as u8, salt]);
        bytes.extend(own.frags.to_le_bytes());
        put_vector(&mut bytes, own.pos);
        Rng(state_hash(&bytes))
    }

    fn act(&mut self, is_surprised: bool) -> Plan {
        let bot = self.bot;
        self.chase();
        let mut blasts = bot.blasts();
        let mut first = Vec::new();
        if is_surprised {
            let ticks = self.skill.hesitation * bot.ticks as f32;
            first.resize((ticks as usize).min(bot.ticks), Frame::default());
        }
        let rest = bot.after(&first);
        let waited = first.len();
        let coming: Vec<Coming> = blasts
            .iter()
            .filter_map(|(tick, blast)| Some((tick.checked_sub(waited)?, *blast)))
            .collect();
        let mut throw = None;
        if let Some(escape) = rest.flee(&coming) {
            first.extend(escape);
        } else {
            let unaware = rest.target().filter(|target| {
                target.is_hidden || !is_body_in_view(bot.sim, &target.player, &bot.own)
            });
            // Also at where it is fairly sure that somebody is.
            let supposed = || {
                let (player, place) = self.likeliest()?;
                let is_likely = self.is_worth_a_grenade(player, place);
                (is_likely && rest.target().is_none()).then(|| self.target_at(&rest, player, place))
            };
            throw = unaware
                .or_else(supposed)
                .and_then(|target| rest.throw(&target.player));
            if rest.target().is_none()
                && let Some(goal) = self.mind.goal
                && !self.is_worthwhile(&goal)
            {
                self.mind.goal = None;
            }
            if rest.target().is_none()
                && self.mind.goal.is_none()
                && let Some(way) = self.pick_goal(&rest)
            {
                self.mind.goal = Some(way.goal);
                throw = way.throw.or(throw);
            }
        }
        if let Some((frames, blast)) = throw {
            blasts.push((
                first.len() + frames.len() + usize::from(bot.sim.config.grenade_fuse_ticks),
                blast,
            ));
            first.extend(frames);
        }
        let rest = bot.after(&first);

        let target = rest.target().or_else(|| self.prey(&rest));
        let plan = match target {
            Some(target) => self.choose(&rest, &first, &target),
            // Nobody else plays.
            None => rest.approach(&rest.way_to(self.memory.goal), Style::Human, None),
        };
        let plan = self.blunder(&rest, plan);
        let plan = prefixed(&first, rest.avoid(&blasts, plan));
        self.mind.went = [bot.ticks / 2, bot.ticks].map(|ticks| bot.at(&plan, ticks).pos);
        plan
    }

    /// The enemy out of view that it is after, where that one most likely is.
    fn prey(&self, rest: &Bot) -> Option<Target> {
        let (player, place) = match self.mind.goal {
            Some(goal) if matches!(goal.kind, Kind::Hunt | Kind::Flank) => {
                (goal.target, goal.place.into())
            }
            _ => self.likeliest()?,
        };
        Some(self.target_at(rest, player, place))
    }

    /// The `player` as a target out of view at `place`.
    fn target_at(&self, rest: &Bot, player: usize, place: Vector) -> Target {
        let frags = self.bot.state.players[player].frags;
        let known = self.memory.sighting(player).filter(|(_, age)| {
            let has_died = place.distance(rest.own.pos.into()) > FAR;
            *age <= self.skill.forgets_after && !has_died
        });
        let known = known.map(|(sighting, _)| sighting.player(frags));
        let health = known.map_or(self.bot.sim.config.player_health, |player| player.health);
        let to_bot = Vector::from(rest.own.pos) - place;
        Target {
            index: player,
            player: Player {
                yaw: known.map_or(crate::zone::facing(to_bot).0, |player| player.yaw),
                health,
                frags,
                ..Player::standing_at(place.into())
            },
            is_hidden: true,
            distance: to_bot.length(),
            soon: place.into(),
        }
    }

    /// Where it most likely finds somebody soon, and whom.
    fn likeliest(&self) -> Option<(usize, Vector)> {
        let nav = &self.bot.sim.nav;
        let value = |spot: &Spot| {
            let belief = self.soon(spot.player);
            belief.near(nav, spot.feet, AROUND) / (NEARNESS + self.ways.distance(spot.feet))
        };
        let spots = self.spots.iter().map(|spot| (value(spot), spot));
        let (_, best) = spots.rev().max_by(|a, b| a.0.total_cmp(&b.0))?;
        Some((best.player, best.feet))
    }

    /// Whether the player is likely enough to be at `place` to throw there. Whoever is on
    /// the move has left before the blast.
    fn is_worth_a_grenade(&self, player: usize, place: Vector) -> bool {
        self.soon(player)
            .near(&self.bot.sim.nav, place, AROUND / 2.0)
            > WORTH_A_GRENADE
    }

    /// Whether it goes on with a goal.
    fn is_worthwhile(&self, goal: &Goal) -> bool {
        let own = Vector::from(self.bot.own.pos);
        let is_there = own.distance(goal.place.into()) < REACHED;
        let opponent = &self.mind.opponents[goal.target];
        let enemy = match goal.kind {
            Kind::Hunt | Kind::Flank => goal.place,
            _ => goal.shun,
        };
        let left = self
            .soon(goal.target)
            .near(&self.bot.sim.nav, enemy.into(), AROUND);
        let is_likely = left >= DOUBTFUL * share(goal.hope);
        match goal.kind {
            Kind::Hunt | Kind::Flank => is_likely && !is_there && goal.age < PATIENCE,
            Kind::Hold | Kind::Recover => {
                // Not for long in front of somebody who throws, but longer for one who
                // comes back.
                let luck = (self.dice(1).unit() * 3.0) as u8;
                let throws = u8::from(opponent.throws > 60);
                let returns = u8::from(opponent.returns > 120);
                let patience = HOLD_FOR + luck + returns - throws;
                // The way there does not count.
                let patience = if is_there { patience } else { PATIENCE };
                is_likely && goal.age < patience
            }
            Kind::Deny => goal.age == 0,
        }
    }

    /// The goal that comes out best, played through for some slices.
    fn pick_goal(&self, rest: &Bot) -> Option<Way> {
        let mut ways = self.goals(rest)?;
        // Always the hunt, and what comes to its mind of the rest.
        let mut dice = self.dice(2);
        while ways.len() > self.skill.goals.max(1) {
            let index = 1 + (dice.unit() * (ways.len() - 1) as f32) as usize;
            ways.remove(index);
        }
        if ways.len() == 1 {
            return ways.pop();
        }
        let count = self.skill.cases.clamp(1, 2);
        let starts: Vec<State> = (0..count)
            .map(|number| self.imagine(rest, number, count, None))
            .collect();
        let caution = self.caution();
        let worth = |way: &Way| {
            let sum: f32 = starts
                .iter()
                .map(|start| self.play_through(rest, way, start, caution))
                .sum();
            sum / count as f32
        };
        let values: Vec<f32> = ways
            .iter()
            .map(|way| worth(way) + self.skill.whim * dice.unit())
            .collect();
        let best = (0..ways.len())
            .rev()
            .max_by(|a, b| values[*a].total_cmp(&values[*b]))?;
        Some(ways.swap_remove(best))
    }

    /// The goals that it could have now, the hunt first. `None` without anyone to think
    /// of.
    fn goals(&self, rest: &Bot) -> Option<Vec<Way>> {
        let nav = &rest.sim.nav;
        let own = Vector::from(rest.own.pos);
        let (target, enemy) = self.likeliest()?;
        let hope = (self.soon(target).near(nav, enemy, AROUND) * 255.0) as u8;
        let goal = |kind, place: Vector, shun: Vector| Goal {
            kind,
            target,
            age: 0,
            hope,
            place: place.into(),
            shun: shun.into(),
        };
        let way = |goal: Goal| Way {
            route: self.route(&goal),
            goal,
            throw: None,
        };
        let hunt = way(goal(Kind::Hunt, enemy, enemy));
        let target = self.target_at(rest, target, enemy);
        let mut ways = Vec::new();

        let seen = hunt
            .route
            .iter()
            .find(|feet| rest.is_seen_at(**feet, &target.player));
        if let Some(seen) = seen.copied()
            && [own, enemy]
                .iter()
                .all(|end| end.distance(seen) > DETOUR_RADIUS)
        {
            let flank = way(goal(Kind::Flank, enemy, seen));
            if flank.route.len() > hunt.route.len()
                && flank.route.len() <= LONGEST_DETOUR * hunt.route.len()
            {
                ways.push(flank);
            }
        }
        let [post, shelter] = self.posts(rest, &hunt.route);
        ways.extend(post.map(|place| way(goal(Kind::Hold, place, enemy))));
        if rest.own.health < rest.sim.config.player_health || self.mind.since_death < TILTED_FOR {
            ways.extend(shelter.map(|place| way(goal(Kind::Recover, place, enemy))));
        }
        if self.is_worth_a_grenade(target.index, enemy)
            && let Some(throw) = rest.throw(&target.player)
        {
            ways.push(Way {
                throw: Some(throw),
                ..way(goal(Kind::Deny, own, enemy))
            });
        }
        ways.insert(0, hunt);
        Some(ways)
    }

    /// The way to a goal, over ledges and what it can jump over where that is shorter.
    fn route(&self, goal: &Goal) -> Vec<Vector> {
        let nav = &self.bot.sim.nav;
        let (own, place) = (self.bot.own.pos.into(), goal.place.into());
        let shun = Vector::from(goal.shun);
        let around = |feet: Vector| feet.distance(shun) > DETOUR_RADIUS;
        let flank = (goal.kind == Kind::Flank)
            .then(|| nav.route(own, place, around))
            .flatten();
        flank
            .or_else(|| nav.route(own, place, |_| true))
            .unwrap_or_else(|| nav.path(own, place))
    }

    /// The best place nearby to watch how somebody comes along `route` from its end, and
    /// the best one out of sight of all that it thinks of.
    fn posts(&self, rest: &Bot, route: &[Vector]) -> [Option<Vector>; 2] {
        let own = Vector::from(rest.own.pos);
        let near: Vec<Vector> = rest
            .sim
            .nav
            .reachable(own, rest.range(rest.ticks))
            .collect();
        // What comes into view closer than that leaves no time.
        let approach: Vec<Vector> = route.iter().rev().step_by(4).take(12).copied().collect();
        let all: f32 = self.spots.iter().map(|spot| spot.weight).sum();
        let (mut post, mut best_post) = (None, f32::NEG_INFINITY);
        let (mut shelter, mut best_shelter) = (None, f32::NEG_INFINITY);
        for feet in near.iter().step_by(near.len().div_ceil(PLACES).max(1)) {
            let viewer = someone_at(*feet, &rest.own);
            let exposed: f32 = self
                .spots
                .iter()
                .filter(|spot| rest.is_seen_at(*feet, &someone_at(spot.feet, &rest.own)))
                .map(|spot| spot.weight)
                .sum();
            let exposed = exposed / all.max(f32::MIN_POSITIVE);
            let away = feet.distance(own) / rest.range(rest.ticks).max(1.0);
            let watched = approach
                .iter()
                .filter(|point| point.distance(*feet) > AROUND)
                .filter(|point| rest.is_seen_at(**point, &viewer))
                .count();
            let watched = watched as f32 / approach.len().max(1) as f32;
            // A narrow view of the way is enough, and safer than one of all of it.
            let value = watched.min(0.4) * 2.0 - exposed - 0.3 * away;
            if watched > 0.0 && value > best_post {
                (post, best_post) = (Some(*feet), value);
            }
            let value = -2.0 * exposed - 0.3 * away - 0.5 * watched;
            if value > best_shelter {
                (shelter, best_shelter) = (Some(*feet), value);
            }
        }
        [post, shelter]
    }

    /// The state with those out of view who are close somewhere they may be, the `number`th
    /// of `count` different ones. `target` is where it says.
    fn imagine(&self, rest: &Bot, number: usize, count: usize, target: Option<&Target>) -> State {
        let mut state = self.bot.state.clone();
        let mut dice = self.dice(3);
        let mut close = Vec::new();
        for (index, player) in state.players.iter().enumerate() {
            if index == self.bot.index || player.is_alive() {
                continue;
            }
            // Spread evenly over what is possible.
            let roll = (number as f32 + dice.unit()) / count as f32;
            let belief = &self.mind.opponents[index].belief;
            if let Some(patch) = belief.sample(roll.min(1.0)) {
                let feet = self.bot.sim.nav.patches()[patch].feet;
                let distance = feet.distance(self.bot.own.pos.into());
                if distance < FAR {
                    close.push((distance, index, feet));
                }
            }
        }
        close.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, index, feet) in close.into_iter().take(IMAGINED) {
            state.players[index] = self.target_at(rest, index, feet).player;
        }
        if let Some(target) = target {
            state.players[target.index] = target.player;
        }
        state
    }

    /// How much more it minds losing than it likes winning.
    fn caution(&self) -> f32 {
        let left = TILTED_FOR.saturating_sub(self.mind.since_death);
        let tilt = self.skill.tilt * f32::from(left) / f32::from(TILTED_FOR);
        caution(self.bot.state, self.bot.index) * (1.0 - tilt)
    }

    /// What following a goal for some slices from `start` on brings, in percent of a life.
    /// It does not use what it cannot know: it fights whom it gets to see, and else goes
    /// on.
    fn play_through(&self, rest: &Bot, way: &Way, start: &State, caution: f32) -> f32 {
        let sim = rest.sim;
        let place = Vector::from(way.goal.place);
        let mut state = start.clone();
        let mut value = 0.0;
        let mut weight = 1.0;
        let mut route = way.route.clone();
        let prey = self.target_at(rest, way.goal.target, way.goal.shun.into());
        for slice in 0..self.skill.depth.max(1) {
            let begin = state.clone();
            let own = Bot::new(sim, &begin, rest.index, rest.side);
            let mut nearest: Option<Target> = None;
            let mut plans = vec![Plan::default(); begin.players.len()];
            for (index, player) in begin.players.iter().enumerate() {
                if index == rest.index || !player.is_alive() {
                    continue;
                }
                if is_body_in_view(sim, &own.own, player) {
                    let target = own.target_at(index);
                    if nearest
                        .as_ref()
                        .is_none_or(|last| target.distance < last.distance)
                    {
                        nearest = Some(target);
                    }
                }
                let other = Bot::new(sim, &begin, index, 1);
                let itself = other.target_at(rest.index);
                let style = self.style_of(index);
                plans[index] = if !itself.is_hidden {
                    other.fight(&itself, style)
                } else {
                    let to = self.headed_for(index, own.own.pos);
                    other.approach(&other.way_to(to), style, Some(&itself))
                };
            }
            let throw = way.throw.as_ref().filter(|_| slice == 0);
            plans[rest.index] = if let Some((frames, _)) = throw {
                let after = own.after(frames);
                prefixed(frames, after.hold(&[way.goal.shun.into()], 1.5))
            } else if let Some(target) = &nearest {
                own.fight(target, Style::Peeker)
            } else if Vector::from(own.own.pos).distance(place) > REACHED {
                if slice > 0 {
                    route = sim.nav.path(own.own.pos.into(), place);
                }
                own.approach(&route, Style::Peeker, Some(&prey))
            } else {
                own.hold(&own.way_to(way.goal.shun), 1.5)
            };
            resolve::play(sim, &mut state, &plans, |_| {});
            let forecast = Forecast {
                bot: rest,
                target: way.goal.target,
                cases: Vec::new(),
                distance: Box::new(|_| 0.0),
                impatience: 0.0,
                caution,
            };
            value += weight * forecast.outcome(&begin, &state);
            weight *= LATER;
            if !state.players[rest.index].is_alive() {
                break;
            }
            for (player, plan) in state.players.iter_mut().zip(&plans) {
                player.banked = plan.banks(&sim.config);
            }
        }
        // Quiet slices make it want to meet somebody.
        let end = Vector::from(state.players[rest.index].pos);
        let hunted = Vector::from(way.goal.shun);
        let hunted = if way.goal.kind == Kind::Flank {
            place
        } else {
            hunted
        };
        let closed = hunted.distance(rest.own.pos.into()) - hunted.distance(end);
        value + impatience(self.lessons.quiet()) * closed
    }

    /// Where a player goes who does not see the bot, which is at `own`: on the way that its
    /// trail ends, unless that leads to the bot. There if that one may know, or else to some
    /// place to patrol, like anyone who looks around.
    fn headed_for(&self, player: usize, own: [f32; 3]) -> [f32; 3] {
        let patrol = &self.bot.sim.patrol[player % 2];
        if let Some(trail) = self.bot.trail_of(player) {
            let end = trail.end();
            let soon = self.bot.soon(player, end);
            let left = |feet: Vector| feet.distance(own.into());
            if soon != end {
                return if left(soon) < left(end) {
                    own
                } else {
                    soon.into()
                };
            }
        }
        // Whom it had in sight had it in sight as well.
        let is_known = self.has_moved && self.bot.trail_of(player).is_some();
        if is_known || self.lessons.quiet() == 0 {
            return own;
        }
        let roll = self.dice(7 + player as u8).unit();
        patrol[(roll * patrol.len() as f32) as usize]
    }

    /// How a player tends to play, as one of the plain styles.
    fn style_of(&self, player: usize) -> Style {
        let likely = chances(self.lessons.habits(player));
        let (likeliest, _) = likely
            .into_iter()
            .rev()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .expect("there are four");
        match likeliest {
            Move::Stand | Move::Retreat => Style::Camper,
            Move::Come => Style::Rusher,
            Move::Dodge => Style::Peeker,
        }
    }

    /// The best thing to do with the `rest` of the slice.
    fn choose(&mut self, rest: &Bot, first: &[Frame], target: &Target) -> Plan {
        let goal = self.mind.goal.filter(|_| target.is_hidden);
        let route = goal.map_or_else(Vec::new, |goal| {
            let here = Goal { ..goal };
            self.route_from(rest, &here)
        });
        let mut all = self.options(rest, target, goal.as_ref(), &route);
        let failed = self.lessons.failed(target.index);
        if all.iter().any(|(tactic, _)| Some(*tactic) != failed) {
            all.retain(|(tactic, _)| Some(*tactic) != failed);
        }
        let mut dice = self.dice(4);
        while all.len() > self.skill.options.max(1) {
            all.remove((dice.unit() * all.len() as f32) as usize);
        }

        let to = goal.map_or(target.player.pos, |goal| goal.place);
        let distances = rest.sim.nav.distances(to.into());
        let forecast = Forecast {
            bot: self.bot,
            target: target.index,
            cases: self.cases(rest, target),
            distance: Box::new(distances),
            impatience: impatience(self.lessons.quiet()),
            caution: self.caution(),
        };
        let last = self.lessons.last();
        // What no case shows.
        let mut prior = |(tactic, plan): &(Tactic, Plan)| {
            let serves = goal.is_some_and(|goal| match goal.kind {
                Kind::Hunt => matches!(tactic, Tactic::Push | Tactic::Peek),
                Kind::Flank => *tactic == Tactic::Flank,
                Kind::Hold | Kind::Deny => *tactic == Tactic::Hold,
                Kind::Recover => matches!(tactic, Tactic::FallBack | Tactic::Gather),
            });
            let repeats = if last == Some(*tactic) {
                f32::from(self.mind.repeats)
            } else {
                0.0
            };
            forecast.banks(plan)
                + if serves { PURPOSE } else { 0.0 }
                + EXPERIENCE * self.lessons.learned(*tactic, target, self.bot.index)
                - REPETITION * repeats
                + self.skill.whim * dice.unit()
        };
        for option in &mut all {
            option.1 = self.within_its_limits(rest, std::mem::take(&mut option.1));
        }
        let whole = |(tactic, plan): &(Tactic, Plan)| (*tactic, prefixed(first, plan.clone()));
        let played: Vec<(Tactic, Plan)> = all.iter().map(whole).collect();
        let priors: Vec<f32> = played.iter().map(&mut prior).collect();
        // What comes off badly in the first case is not worth a second thought.
        let mut left: Vec<usize> = (0..all.len()).collect();
        let mut sums = vec![0.0; all.len()];
        let mut chance = 0.0;
        for case in &forecast.cases {
            chance += case.chance;
            for index in &left {
                sums[*index] += forecast.worth_in(case, &played[*index].1);
            }
            let value = |index: usize| sums[index] / chance + priors[index];
            left.sort_by(|a, b| value(*b).total_cmp(&value(*a)));
            left.truncate(left.len().div_ceil(2).max(2));
        }
        let best = left[0];
        drop(forecast);
        let (tactic, plan) = all.swap_remove(best);
        self.mind.repeats = if last == Some(tactic) {
            self.mind.repeats.saturating_add(1).min(5)
        } else {
            0
        };
        self.lessons.pick(tactic, target);
        plan
    }

    fn route_from(&self, rest: &Bot, goal: &Goal) -> Vec<Vector> {
        let is_moved = Vector::from(rest.own.pos).distance(self.bot.own.pos.into()) > 1.0;
        if is_moved {
            rest.way_to(goal.place)
        } else {
            self.route(goal)
        }
    }

    /// What it could do now.
    fn options(
        &self,
        rest: &Bot,
        target: &Target,
        goal: Option<&Goal>,
        route: &[Vector],
    ) -> Vec<(Tactic, Plan)> {
        let mut all = vec![(Tactic::Hold, self.march(rest, route, 0..0, false))];
        if let Some(goal) = goal {
            let tactic = match goal.kind {
                Kind::Hunt => Tactic::Push,
                Kind::Flank => Tactic::Flank,
                Kind::Hold | Kind::Deny => Tactic::Climb,
                Kind::Recover => Tactic::FallBack,
            };
            let is_there = Vector::from(rest.own.pos).distance(goal.place.into()) < 1.0;
            if !is_there {
                let stop = self.stop(rest, route);
                all.push((tactic, self.march(rest, route, 0..stop, false)));
                all.push((tactic, self.march(rest, route, 0..stop, true)));
                // Across all that somebody may watch, without a stop.
                all.push((tactic, self.march(rest, route, 0..rest.ticks, false)));
                all.push((
                    Tactic::Peek,
                    self.march(rest, route, 0..rest.ticks / 2, false),
                ));
                if let Some(start) = self.gap(rest, target.index) {
                    let end = rest.ticks - rest.ticks / LOOKOUT_PART;
                    all.push((tactic, self.march(rest, route, start..end, false)));
                }
            }
        }
        // As if it knew, if it nearly does.
        let is_sure = || {
            let place = Vector::from(target.player.pos);
            self.soon(target.index).near(&rest.sim.nav, place, AROUND) > SURE
                && self.ways.distance(place) < 2.0 * rest.range(rest.ticks)
        };
        if !target.is_hidden || is_sure() {
            all.extend(options(rest, target));
        }
        all
    }

    /// The tick in which it best stops and raises its zone if it follows the `route`: some
    /// time before it expects somebody to come into sight, so that the zone has settled by
    /// then, and otherwise late.
    fn stop(&self, rest: &Bot, route: &[Vector]) -> usize {
        let mut walker = *rest;
        let mut ticks = 0;
        let (frames, _) = rest.travel(route, rest.ticks, None);
        for frames in frames.chunks(CONTACT_STEP) {
            walker = walker.after(frames);
            ticks += frames.len();
            if self.is_contact(rest, &walker.own) {
                let settle = usize::from(rest.sim.config.aim_settle_ticks);
                return ticks.saturating_sub(settle);
            }
        }
        rest.ticks - rest.ticks / LOOKOUT_PART
    }

    /// Whether `viewer` likely sees somebody, if it looks there.
    fn is_contact(&self, rest: &Bot, viewer: &Player) -> bool {
        let (mut all, mut in_sight) = (0.0, 0.0);
        for spot in &self.spots {
            all += spot.weight;
            if rest.mark(viewer, spot.feet).is_some() {
                in_sight += spot.weight;
            }
        }
        in_sight > 0.0 && in_sight >= CONTACT * all
    }

    /// The tick of the `rest` in which the player begins to have no zone up, if it has seen
    /// that one do so again and again.
    fn gap(&self, rest: &Bot, player: usize) -> Option<usize> {
        let gap = self.mind.opponents[player].gap()?;
        let ticks = usize::from(rest.sim.config.ticks_per_slice);
        (gap * ticks / BEATS).checked_sub(ticks - rest.ticks)
    }

    /// Waits, follows the `route` during the ticks of `walk`, stops, and then watches where
    /// somebody would show. With its eyes `fixed` it also looks at where somebody would show
    /// now while it walks.
    fn march(&self, rest: &Bot, route: &[Vector], walk: Range<usize>, fixed: bool) -> Plan {
        let mut frames = vec![Frame::default(); walk.start];
        if !walk.is_empty() && !route.is_empty() {
            let look_at = fixed.then(|| self.aim(rest, &rest.own, route).0);
            let waited = rest.after(&frames);
            frames.extend(waited.travel(route, walk.len(), look_at).0);
        }
        let there = rest.after(&frames);
        let (anchor, radius) = self.aim(rest, &there.own, route);
        prefixed(&frames, there.guard(anchor, radius))
    }

    /// Where somebody shows, seen from where `viewer` stands, and how much each of that
    /// matters: where they are if that is in sight, or else where they come into sight on
    /// the way to the bot.
    fn shows(&self, rest: &Bot, viewer: &Player) -> Vec<(Vector, f32)> {
        let cell = rest.sim.nav.cell();
        let steps = (rest.range(rest.ticks) / cell) as usize / 2;
        let own_eye = eye(viewer, &rest.sim.config);
        let mut marks: BTreeMap<usize, Option<Vector>> = BTreeMap::new();
        let mut shows = Vec::new();
        for player in &self.bot.state.players {
            let is_other = player.pos != self.bot.own.pos;
            if player.is_alive() && is_other {
                shows.extend(rest.mark(viewer, player.pos.into()).map(|mark| (mark, 1.0)));
            }
        }
        for spot in &self.spots {
            if let Some(mark) = rest.mark(viewer, spot.feet) {
                shows.push((mark, spot.weight));
                continue;
            }
            let mut way = self.ways.from(spot.feet).step_by(2).skip(1).take(steps);
            let mark = way.find_map(|(place, feet)| {
                *marks
                    .entry(place)
                    .or_insert_with(|| rest.mark(viewer, feet))
            });
            shows.extend(mark.map(|mark| (mark, SHOWS * spot.weight)));
        }
        shows.retain(|(mark, _)| mark.distance(own_eye) > NEAREST_WATCHED);
        shows
    }

    /// Where `viewer` best puts its zone, and how large: over as much as possible of what
    /// may show, but not larger or farther to turn to than that is worth. Without
    /// anything, on the way ahead.
    fn aim(&self, rest: &Bot, viewer: &Player, route: &[Vector]) -> (Vector, f32) {
        let config = &rest.sim.config;
        let shows = self.shows(rest, viewer);
        let all: f32 = shows.iter().map(|(_, weight)| weight).sum();
        let own_eye = eye(viewer, config);
        let mut best = None;
        let mut best_value = f32::NEG_INFINITY;
        for (anchor, _) in &shows {
            let offset = *anchor - own_eye;
            let axis = offset.normalize_or(Vector::X);
            let (yaw, pitch) = rest.towards(viewer, *anchor);
            let turn = crate::bot::wrap(yaw - viewer.yaw).abs() + (pitch - viewer.pitch).abs();
            let ticks = turn as f32 / config.turn_cap.max(1) as f32;
            let turning = TURNING * all * (ticks / f32::from(config.ticks_per_slice)).min(2.0);
            for radius in RADII {
                let radius = radius.clamp(config.zone_min_radius, config.zone_max_radius);
                let cone = Cone {
                    eye: own_eye,
                    axis,
                    length: offset.length(),
                    radius,
                    view: axis,
                };
                let covered: f32 = shows
                    .iter()
                    .filter(|(mark, _)| cone.contains(*mark))
                    .map(|(_, weight)| weight)
                    .sum();
                let aiming = f32::from(config.aim_ticks(radius, 0, 0.0, 0.0));
                let value = covered / (1.0 + LATE * aiming) - turning;
                if value > best_value {
                    (best, best_value) = (Some((*anchor, radius)), value);
                }
            }
        }
        best.unwrap_or_else(|| (rest.ahead(viewer, route), WALKING_RADIUS))
    }

    /// What may happen in the slice, in a few cases.
    fn cases(&self, rest: &Bot, target: &Target) -> Vec<Case> {
        let count = self.skill.cases.max(1);
        let habits = self.lessons.habits(target.index);
        let mut likely = leanings(self.bot, habits, target.index, target.player.pos);
        likely.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut dice = self.dice(5);
        let mut cases = Vec::with_capacity(count);
        for number in 0..count {
            // Whom it sees is where it is, but what that one does is open. Of the
            // others, both are.
            let (next, chance) = if target.is_hidden {
                let mut left = dice.unit();
                let is_it = |(_, chance): &&(Move, f32)| {
                    left -= chance;
                    left < 0.0
                };
                let next = likely.iter().find(is_it).unwrap_or(&likely[0]);
                (next.0, 1.0)
            } else if let Some((next, chance)) = likely.get(number) {
                (*next, *chance)
            } else {
                break;
            };
            let known = (!target.is_hidden).then_some(target);
            let state = self.imagine(rest, number, count, known);
            let mut plans = bystanders(self.bot, &state, target.index);
            if state.players[target.index].is_alive() {
                let to = self.headed_for(target.index, self.bot.own.pos);
                let rival = Rival::new(self.bot, &state, target.index, to);
                let plan = rival.plan(next).or_else(|| rival.plan(Move::Stand));
                let opponent = &self.mind.opponents[target.index];
                let ticks = rest.sim.config.ticks_per_slice;
                plans[target.index] = opponent.in_rhythm(plan.unwrap_or_default(), ticks);
            }
            cases.push(Case {
                chance,
                state,
                plans,
            });
        }
        let sum: f32 = cases.iter().map(|case| case.chance).sum();
        for case in &mut cases {
            case.chance /= sum;
        }
        cases
    }

    /// The plan with zones that are no smaller than it is good at placing one. It knows
    /// that much about itself, and somebody beside a small zone is not shot at at all. What
    /// it keeps stays as it is.
    fn within_its_limits(&self, rest: &Bot, plan: Plan) -> Plan {
        let config = &rest.sim.config;
        let windows = plan.windows.iter().map(|window| {
            let Window { zone, .. } = *window;
            if window.kept {
                return *window;
            }
            let there = eye(&rest.at(&plan, window.start.into()), config);
            let distance = there.distance(zone.anchor.into());
            let radius = zone.radius.max(MARGIN * self.skill.aim_error * distance);
            Window {
                zone: Zone {
                    radius: radius.min(config.zone_max_radius),
                    ..zone
                },
                ..*window
            }
        });
        Plan {
            windows: windows.collect(),
            frames: plan.frames,
        }
    }

    /// Puts the zones of a plan a little off, and makes them larger than they should be.
    fn blunder(&self, rest: &Bot, plan: Plan) -> Plan {
        let mut dice = self.dice(6);
        let windows = plan.windows.iter().map(|window| {
            if window.kept {
                return *window;
            }
            let ends = [window.start, window.end].map(|tick| rest.at(&plan, tick.into()));
            Window {
                zone: self.misplaced(rest, window.zone, ends, &mut dice),
                ..*window
            }
        });
        Plan {
            windows: windows.collect(),
            frames: plan.frames,
        }
    }

    /// Where it really puts a `zone` that it has up between these `ends`.
    fn misplaced(&self, rest: &Bot, zone: Zone, ends: [Player; 2], dice: &mut Rng) -> Zone {
        let Sim { config, level, .. } = rest.sim;
        // Two dice make small errors likelier than large ones.
        let mut off = || dice.unit() + dice.unit() - 1.0;
        let meant = Vector::from(zone.anchor);
        let is_clear = |eye: Vector, point: Vector| {
            let wall = level.cast_ray(eye, point - eye, 1.0);
            // Anchors may be on a surface.
            wall.is_none_or(|share| share > 0.99)
        };
        // It puts the zone there from where it sees the place: as it raises it, or in the
        // end.
        let eyes = ends.map(|viewer| eye(&viewer, config));
        let from = eyes.into_iter().find(|eye| is_clear(*eye, meant));
        let own_eye = from.unwrap_or(eyes[0]);
        let offset = meant - own_eye;
        let across = offset.cross(Vector::Y).normalize_or(Vector::X);
        // People are better at how high to aim than how far to the side.
        let error = 2.0 * self.skill.aim_error * offset.length();
        let aimed = offset + across * (error * off()) + Vector::Y * (0.5 * error * off());
        // Not into a wall that is closer than that.
        let wall = from.and_then(|eye| level.cast_ray(eye, aimed, 1.0));
        let anchor = own_eye + aimed * wall.unwrap_or(1.0);
        let radius = zone.radius * (1.0 + self.skill.zone_error * dice.unit());
        Zone {
            anchor: anchor.into(),
            radius: radius.min(config.zone_max_radius),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{CAMPUS, CONFIG, OFFICE};
    use crate::state::Bullet;

    const EAST: i32 = 27000;
    const WEST: i32 = 9000;
    /// In the corridor in the south, and behind the wall north of it.
    const IN_THE_WEST: [f32; 3] = [-9.0, 0.0, 13.5];
    const IN_THE_EAST: [f32; 3] = [3.0, 0.0, 13.5];
    const BEHIND_THE_WALL: [f32; 3] = [3.0, 0.0, 9.0];

    fn sim() -> Sim {
        Sim::new(CONFIG, OFFICE).unwrap()
    }

    /// The bot in the corridor, and an enemy.
    fn duel(sim: &Sim, yaw: i32, enemy: [f32; 3]) -> State {
        let state = sim.initial_state(2, 0).unwrap();
        let mut state = State::decode(&state).unwrap();
        for (player, pos, yaw) in [(0, IN_THE_WEST, yaw), (1, enemy, WEST)] {
            state.players[player].pos = pos;
            state.players[player].yaw = yaw;
        }
        state
    }

    /// Plans for player 0. Returns its new memory, too, and its mind.
    fn plan_with(sim: &Sim, state: &State, skill: &Skill, memory: &[u8]) -> (Plan, Vec<u8>, Mind) {
        let (plan, memory) = crate::bot::plan(sim, state, &[], 0, Style::Human, skill, memory);
        let count = state.players.len();
        let (_, more) = Memory::decode(&memory, 0, count).unwrap();
        let (mind, _) = Mind::decode(more, count, sim.nav.patches().len()).unwrap();
        (plan, memory, mind)
    }

    fn plan_for(sim: &Sim, state: &State, memory: &[u8]) -> (Plan, Vec<u8>, Mind) {
        plan_with(sim, state, &Skill::AVERAGE, memory)
    }

    /// The mind after slices of which it is told these trails. It sees nobody in any.
    fn told(sim: &Sim, slices: &[&[Trail]]) -> Mind {
        let mut state = duel(sim, WEST, BEHIND_THE_WALL);
        let (_, mut memory, mut mind) = plan_for(sim, &state, &[]);
        for trails in slices {
            state.slice_index += 1;
            (_, memory) = crate::bot::plan(
                sim,
                &state,
                trails,
                0,
                Style::Human,
                &Skill::AVERAGE,
                &memory,
            );
            let (_, more) = Memory::decode(&memory, 0, 2).unwrap();
            mind = Mind::decode(more, 2, sim.nav.patches().len()).unwrap().0;
        }
        mind
    }

    /// Player 1 has walked east for a slice, behind the back of the bot, up to `end`.
    fn eastward(end: Vector) -> Trail {
        let back = |tick: usize| Vector::X * (0.1 * (59 - tick) as f32);
        Trail {
            player: 1,
            first_tick: 0,
            path: (0..60).map(|tick| end - back(tick)).collect(),
            watching: vec![false; 60],
            died: false,
        }
    }

    #[test]
    fn a_trail_tells_where_somebody_is_and_without_one_it_may_have_gone_anywhere() {
        let sim = sim();
        let trail = eastward(IN_THE_EAST.into());
        let around = |mind: &Mind| believed(&sim, mind, near(IN_THE_EAST, 2.0));
        let start = told(&sim, &[]);
        assert!(around(&start) < 0.1);
        let shown = told(&sim, &[std::slice::from_ref(&trail)]);
        assert!(around(&shown) > 0.99);
        // Nothing shown is nothing known.
        let hidden = told(&sim, &[std::slice::from_ref(&trail), &[], &[]]);
        assert!(around(&hidden) < 0.5, "{}", around(&hidden));
        assert_eq!(hidden.opponents[1].streak, 0);
        // Out of sight half-way through the slice, it is somewhere from there on.
        let lost = Trail {
            path: trail.path[..30].to_vec(),
            watching: vec![false; 30],
            ..trail.clone()
        };
        let lost = told(&sim, &[&[lost]]);
        let place = [0.0, 0.0, 13.5];
        let run = 30.0 * sim.config.stride(true) + 2.0 * sim.nav.patch_size();
        assert!(believed(&sim, &lost, near(place, run)) > 0.9);
        assert!(believed(&sim, &lost, near(place, 2.0)) < 0.8);
        // It has seen the way and the pace: 6 m, where a burst makes 10.5 m.
        let opponent = &shown.opponents[1];
        let between = sim.nav.patch_at(Vector::new(0.0, 0.0, 13.5)).unwrap();
        assert!(opponent.haunts[between] > 0);
        assert!((0.5..0.65).contains(&share(opponent.pace)));

        // Whoever died at the end of its trail is back at some spawn point.
        let died = Trail {
            died: true,
            ..trail
        };
        let died = told(&sim, &[&[died]]);
        let is_at_spawn = |feet: Vector| {
            let mut spawns = sim.spawns.iter();
            spawns.any(|spawn| feet.distance(spawn.pos.into()) < 2.0)
        };
        assert!(believed(&sim, &died, is_at_spawn) > 0.99);
    }

    #[test]
    fn it_learns_when_somebody_has_no_zone_up_and_plans_for_that() {
        let sim = sim();
        // Runs for the first third of each slice, and watches from then on.
        let trail = Trail {
            watching: (0..60).map(|tick| tick >= 20).collect(),
            ..eastward(IN_THE_EAST.into())
        };
        let slices = |count: usize| vec![std::slice::from_ref(&trail); count];
        // It takes more than one slice to be sure.
        assert_eq!(told(&sim, &slices(1)).opponents[1].gap(), None);
        let mind = told(&sim, &slices(4));
        let opponent = &mind.opponents[1];
        assert_eq!(opponent.gap(), Some(0));
        // Nor is it one if somebody never has a zone up, or always.
        for is_watching in [false, true] {
            let trail = Trail {
                watching: vec![is_watching; 60],
                ..trail.clone()
            };
            let told = told(&sim, &[std::slice::from_ref(&trail); 4]);
            assert_eq!(told.opponents[1].gap(), None);
        }

        let window = |start, end| Window {
            start,
            end,
            kept: false,
            zone: Zone {
                anchor: [0.0; 3],
                radius: 1.0,
            },
        };
        let plan = |windows| Plan {
            windows,
            frames: vec![],
        };
        // Whatever that one would do else, it has no zone up in the first third.
        let expected = opponent.in_rhythm(plan(vec![window(0, 10), window(15, 60)]), 60);
        assert_eq!(expected, plan(vec![window(20, 60)]));
        let stranger = &told(&sim, &[]).opponents[1];
        let same = plan(vec![window(0, 60)]);
        assert_eq!(stranger.in_rhythm(same.clone(), 60), same);
    }

    #[test]
    fn it_raises_its_zone_before_it_expects_somebody_to_come_into_sight() {
        let sim = sim();
        let state = duel(&sim, WEST, BEHIND_THE_WALL);
        let seen = crate::bot::view(&sim, &state, 0);
        let bot = Bot::new(&sim, &seen, 0, 1);
        let mut mind = Mind::new(&sim, &seen);
        let patch = sim.nav.patch_at(BEHIND_THE_WALL.into()).unwrap();
        mind.opponents[1].belief = Belief::at(patch, sim.nav.patches().len());
        let (memory, mut lessons) = (Memory::new(&seen, 0), Lessons::decode(&[], 2));
        let thinker = Thinker::new(&bot, &memory, &mut mind, &mut lessons, &Skill::AVERAGE);
        let route = bot.way_to(BEHIND_THE_WALL);
        let stop = thinker.stop(&bot, &route);
        let (frames, _) = bot.travel(&route, bot.ticks, None);
        let is_in_sight = |ticks: usize| {
            let viewer = bot.after(&frames[..ticks.min(frames.len())]).own;
            thinker.is_contact(&bot, &viewer)
        };
        assert!(!is_in_sight(stop), "{stop}");
        // It stops only for that, not at once or because the slice is over.
        let settle = usize::from(sim.config.aim_settle_ticks);
        assert!(0 < stop && stop < 45, "{stop}");
        assert!(is_in_sight(stop + settle));
        let plan = thinker.march(&bot, &route, 0..stop, false);
        let [window] = plan.windows[..] else {
            panic!("{plan:?}");
        };
        assert_eq!((usize::from(window.start), window.end), (stop, 60));
    }

    #[test]
    fn it_expects_whoever_is_on_the_way_somewhere_to_go_on() {
        let sim = sim();
        let state = duel(&sim, WEST, BEHIND_THE_WALL);
        let seen = crate::bot::view(&sim, &state, 0);
        let trails = [eastward(IN_THE_EAST.into())];
        let from = sim.nav.patch_at(IN_THE_EAST.into()).unwrap();
        let from = sim.nav.patches()[from].feet;
        let mind = told(&sim, &[&trails]);
        let later = |trails: &[Trail]| {
            let bot = Bot {
                trails,
                ..Bot::new(&sim, &seen, 0, 1)
            };
            let habits = Habits::default();
            let belief = mind.opponents[1].later(&bot, 1, habits, &bot.patches_to_own(), 30.0);
            let side = |sign: f32| {
                let patches = sim.nav.patches().iter().zip(belief.shares());
                let there = patches.filter(|(patch, _)| (patch.feet.x - from.x) * sign > 1.0);
                there.map(|(_, share)| share).sum::<f32>()
            };
            (side(1.0), side(-1.0))
        };
        let (ahead, behind) = later(&trails);
        assert!(ahead > 2.0 * behind && ahead > 0.3, "{ahead} {behind}");
        // Of whoever has stopped nobody knows which way it goes next, if it does.
        let stopped = Trail {
            path: [IN_THE_EAST.into(); 60].to_vec(),
            ..eastward(IN_THE_EAST.into())
        };
        let (east, west) = later(&[stopped]);
        assert!(east < ahead && west > behind, "{east} {west}");
    }

    /// The minds after each of these states, one slice after the other.
    fn minds(sim: &Sim, states: &[State]) -> Vec<Mind> {
        let mut memory = vec![];
        let mut slices = 0..;
        let mind = |state: &State| {
            let mut state = state.clone();
            state.slice_index = slices.next().unwrap();
            let mind;
            (_, memory, mind) = plan_for(sim, &state, &memory);
            mind
        };
        states.iter().map(mind).collect()
    }

    /// The share of the belief about player 1 at the patches that `is_in` holds for.
    fn believed(sim: &Sim, mind: &Mind, is_in: impl Fn(Vector) -> bool) -> f32 {
        let patches = sim.nav.patches().iter();
        let shares = patches.zip(mind.opponents[1].belief.shares());
        shares
            .filter(|(patch, _)| is_in(patch.feet))
            .map(|(_, share)| share)
            .sum()
    }

    fn near(place: [f32; 3], metres: f32) -> impl Fn(Vector) -> bool {
        move |feet| feet.distance(place.into()) < metres
    }

    #[test]
    fn a_sighting_collapses_the_belief_and_then_it_spreads() {
        let sim = sim();
        let hidden = duel(&sim, EAST, BEHIND_THE_WALL);
        let minds = minds(
            &sim,
            &[
                hidden.clone(),
                duel(&sim, EAST, IN_THE_EAST),
                hidden.clone(),
                hidden,
            ],
        );
        let around = |mind, metres| believed(&sim, mind, near(IN_THE_EAST, metres));
        assert!(around(&minds[0], 3.0) < 0.1);
        assert!(around(&minds[1], 1.5) > 0.99);
        // It cannot be farther away than it can run in a slice, but for a little that is
        // forgotten.
        let run = 60.0 * sim.config.stride(true) + sim.nav.patch_size();
        assert!(around(&minds[2], run) > 0.9, "{}", around(&minds[2], run));
        let half = run / 2.0;
        assert!(around(&minds[3], half) < around(&minds[2], half));
    }

    #[test]
    fn a_floor_in_view_with_nobody_there_is_cleared() {
        let sim = sim();
        let state = duel(&sim, EAST, BEHIND_THE_WALL);
        let own = state.players[0];
        for mind in minds(&sim, &[state.clone(), state.clone(), state]) {
            let is_seen = |feet| is_body_in_view(&sim, &own, &someone_at(feet, &own));
            assert_eq!(believed(&sim, &mind, is_seen), 0.0);
            assert!((believed(&sim, &mind, |_| true) - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn a_bullet_in_view_tells_where_it_came_from() {
        let sim = sim();
        // It has flown over the head of the bot, which looks the other way.
        let quiet = duel(&sim, WEST, IN_THE_EAST);
        let mut shot = quiet.clone();
        shot.bullets = vec![Bullet {
            id: 0,
            pos: [-11.0, 1.7, 13.5],
            vel: [-60.0, 0.0, 0.0],
            owner: 1,
        }];
        let in_the_corridor = |feet: Vector| feet.x > -11.0 && (feet.z - 13.5).abs() < 2.5;
        let [before, after] = [quiet, shot].map(|state| {
            let minds = minds(&sim, &[duel(&sim, WEST, IN_THE_EAST), state]);
            believed(&sim, &minds[1], in_the_corridor)
        });
        assert!(after > 0.7 && after > 3.0 * before, "{before} {after}");
    }

    #[test]
    fn whoever_hurts_it_is_somewhere_with_a_view_of_it() {
        let sim = sim();
        let well = duel(&sim, WEST, IN_THE_EAST);
        let mut hurt = well.clone();
        hurt.players[0].health = 75;
        let sees_it = |feet: Vector| {
            let state = duel(&sim, WEST, IN_THE_EAST);
            let bot = Bot::new(&sim, &state, 0, 1);
            bot.is_seen_at(bot.own.pos.into(), &someone_at(feet, &bot.own))
        };
        let [before, after] = [&well, &hurt].map(|state| {
            let minds = minds(&sim, &[well.clone(), state.clone()]);
            believed(&sim, &minds[1], sees_it)
        });
        assert!(after > 1.5 * before && after > 0.4, "{before} {after}");
    }

    #[test]
    fn whoever_it_has_killed_is_back_at_a_spawn_point() {
        let sim = sim();
        let mut killed = duel(&sim, EAST, BEHIND_THE_WALL);
        killed.players[0].frags = 1;
        let minds = minds(&sim, &[duel(&sim, EAST, IN_THE_EAST), killed]);
        let is_at_spawn = |feet: Vector| {
            let mut spawns = sim.spawns.iter();
            spawns.any(|spawn| feet.distance(spawn.pos.into()) < 2.0)
        };
        let share = believed(&sim, &minds[1], is_at_spawn);
        assert!(share > 0.8, "{share}");
    }

    #[test]
    fn a_goal_lasts_for_slices_and_is_dropped_when_its_enemy_is_not_there() {
        let sim = sim();
        let mut state = duel(&sim, EAST, [16.0, 0.0, -16.5]);
        let mut memory = vec![];
        let mut goals: Vec<Goal> = vec![];
        // Until it has gone after something for a while. The other one stands.
        loop {
            let (plan, new_memory, mind) = plan_for(&sim, &state, &memory);
            memory = new_memory;
            goals.extend(mind.goal);
            assert!(goals.len() < 40);
            let goal = goals[goals.len() - 1];
            if goal.kind == Kind::Hunt && goal.age >= 2 {
                break;
            }
            let plans = [plan.encode(), Plan::default().encode()].concat();
            state = State::decode(&sim.resolve(&state.encode(), &plans).unwrap().state).unwrap();
        }
        let [.., before, last] = &goals[..] else {
            panic!("{goals:?}")
        };
        assert_eq!((last.place, last.age), (before.place, before.age + 1));

        // It comes into sight of the place, and the other one has left long ago.
        let place = Vector::from(last.place);
        let far = |spawn: &&crate::map::Spawn| place.distance(spawn.pos.into()) > 25.0;
        state.players[1].pos = sim.spawns.iter().find(far).unwrap().pos;
        let viewer = |feet: &Vector| {
            let mut viewer = someone_at(*feet, &state.players[0]);
            (viewer.yaw, viewer.pitch) = crate::zone::facing(place - *feet);
            viewer.pitch = 0;
            viewer
        };
        let is_good = |player: &Player| {
            let there = someone_at(place, player);
            place.distance(player.pos.into()) > REACHED + 2.0
                && is_body_in_view(&sim, player, &there)
                && !is_body_in_view(&sim, player, &state.players[1])
        };
        let near: Vec<Vector> = sim.nav.reachable(place, 9.0).collect();
        state.players[0] = near.iter().map(viewer).find(is_good).unwrap();
        state.slice_index += 1;
        let (_, _, mind) = plan_for(&sim, &state, &memory);
        let goal = mind.goal.unwrap();
        assert_eq!(goal.age, 0);
        assert!(place.distance(goal.shun.into()) > 1.0, "{last:?} {goal:?}");
    }

    #[test]
    fn it_learns_habits_that_can_be_used_against_a_player() {
        let sim = sim();
        let seen = duel(&sim, EAST, IN_THE_EAST);
        let hidden = duel(&sim, EAST, BEHIND_THE_WALL);
        let elsewhere = duel(&sim, EAST, [-1.0, 0.0, 13.5]);
        // It comes back to the same corner, or not.
        let peeks = |back: &State| {
            let states = [&seen, &hidden, back, &hidden, &seen, &hidden, back];
            let last = minds(&sim, &states.map(State::clone)).pop().unwrap();
            last.opponents[1].returns
        };
        assert!(peeks(&seen) > 100 && peeks(&elsewhere) == 0);

        // It holds a place for three slices, and then leaves it.
        let states = [&seen, &seen, &seen, &seen, &elsewhere];
        let minds_after = minds(&sim, &states.map(State::clone));
        assert_eq!(minds_after[3].opponents[1].streak, 3);
        let opponent = &minds_after[4].opponents[1];
        assert_eq!((opponent.streak, opponent.holds), (0, 24));
        // Its way is remembered, and leads through between.
        let between = sim.nav.patch_at(Vector::new(1.0, 0.0, 13.5)).unwrap();
        assert!(opponent.haunts[between] > 0);

        // It throws at somebody who stands.
        let mut thrown = seen.clone();
        thrown.grenades = vec![crate::state::Grenade {
            owner: 1,
            pos: [-3.0, 0.05, 13.5],
            vel: [0.0; 3],
            angvel: [0.0; 3],
            fuse: 50,
            at_rest: true,
            wait: sim.config.grenade_cooldown_slices,
        }];
        let throws =
            |last: &State| minds(&sim, &[seen.clone(), last.clone()])[1].opponents[1].throws;
        assert!(throws(&thrown) > 0 && throws(&seen) == 0);
    }

    #[test]
    fn a_death_makes_it_reckless_for_a_while() {
        let sim = sim();
        let mut died = duel(&sim, EAST, BEHIND_THE_WALL);
        died.players[0].pos = sim.spawns[3].pos;
        let alive = duel(&sim, EAST, BEHIND_THE_WALL);
        let states = [&alive, &alive, &died, &died, &died, &died];
        let minds = minds(&sim, &states.map(State::clone));
        let caution = |mind: &Mind| {
            let (mut mind, mut lessons) = (mind.clone(), Lessons::decode(&[], 2));
            let (memory, bot) = (Memory::new(&died, 0), Bot::new(&sim, &died, 0, 1));
            Thinker::new(&bot, &memory, &mut mind, &mut lessons, &Skill::AVERAGE).caution()
        };
        assert_eq!(caution(&minds[1]), 1.0);
        assert!(caution(&minds[2]) < 0.8);
        assert!(caution(&minds[2]) < caution(&minds[3]));
        assert_eq!(caution(&minds[5]), 1.0);
    }

    #[test]
    fn less_skill_puts_the_zone_farther_off_and_makes_it_larger() {
        let sim = sim();
        let [novice, average, expert] = Skill::PRESETS.map(|(_, skill)| {
            let (mut off, mut radius) = (0.0, 0.0);
            for slice in 0..40 {
                let mut state = duel(&sim, EAST, IN_THE_EAST);
                state.slice_index = slice;
                let bot = Bot::new(&sim, &state, 0, 1);
                let mut mind = Mind::new(&sim, &state);
                let (memory, mut lessons) = (Memory::new(&state, 0), Lessons::decode(&[], 2));
                let thinker = Thinker::new(&bot, &memory, &mut mind, &mut lessons, &skill);
                let plan = bot.fight(&bot.target_at(1), Style::Peeker);
                let meant = plan.windows[0].zone;
                let zone = thinker.blunder(&bot, plan).windows[0].zone;
                off += Vector::from(zone.anchor).distance(meant.anchor.into()) / 40.0;
                radius += zone.radius / 40.0;
            }
            (off, radius)
        });
        for (worse, better) in [(novice, average), (average, expert)] {
            assert!(worse.0 > 1.5 * better.0, "{worse:?} {better:?}");
            assert!(worse.1 > better.1, "{worse:?} {better:?}");
        }
        // An average player is off by half a metre at 12 m, and not by a body.
        assert!((0.1..1.0).contains(&average.0), "{average:?}");
    }

    #[test]
    fn a_mind_survives_encoding() {
        let sim = Sim::new(CONFIG, CAMPUS).unwrap();
        let state = State::decode(&sim.initial_state(3, 0).unwrap()).unwrap();
        let (_, _, mind) = plan_for(&sim, &state, &[]);
        let patches = sim.nav.patches().len();
        let bytes = mind.encode();
        let (again, rest) = Mind::decode(&bytes, 3, patches).unwrap();
        assert!(rest.is_empty() && again.goal == mind.goal && again.went == mind.went);
        for (a, b) in again.opponents.iter().zip(&mind.opponents) {
            assert_eq!((&a.haunts, a.returns), (&b.haunts, b.returns));
        }
        // No such goal, no such player, no such place, and too short.
        for (index, value) in [(0, 5), (1, 3), (7, 0x7f), (6, 0xff)] {
            let mut wrong = bytes.clone();
            wrong[index] = value;
            wrong[6] |= if index == 7 { 0x80 } else { 0 };
            let is_known = index == 6;
            assert_eq!(Mind::decode(&wrong, 3, patches).is_some(), is_known);
        }
        assert!(Mind::decode(&bytes[..bytes.len() - 1], 3, patches).is_none());
    }

    #[test]
    fn everything_that_it_weighs_is_a_valid_plan() {
        let sim = sim();
        for enemy in [IN_THE_EAST, BEHIND_THE_WALL] {
            let state = duel(&sim, EAST, enemy);
            let seen = crate::bot::view(&sim, &state, 0);
            let bot = Bot::new(&sim, &seen, 0, 1);
            let mut mind = Mind::new(&sim, &seen);
            let patch = sim.nav.patch_at(enemy.into()).unwrap();
            mind.opponents[1].belief = Belief::at(patch, sim.nav.patches().len());
            let mut lessons = Lessons::decode(&[], 2);
            let memory = Memory::new(&seen, 0);
            let thinker = Thinker::new(&bot, &memory, &mut mind, &mut lessons, &Skill::EXPERT);
            let ways = thinker.goals(&bot);
            let target = bot.target().or_else(|| thinker.prey(&bot)).unwrap();
            let is_valid = |plan: &Plan| {
                let plan = thinker.blunder(&bot, plan.clone());
                sim.validate_plan(&state.encode(), 0, &plan.encode()) == Ok(())
            };
            for way in ways.iter().flatten() {
                for (tactic, plan) in thinker.options(&bot, &target, Some(&way.goal), &way.route) {
                    assert!(is_valid(&plan), "{:?} {tactic:?}", way.goal);
                }
            }
            if enemy == BEHIND_THE_WALL {
                let kinds: Vec<Kind> = ways.iter().flatten().map(|way| way.goal.kind).collect();
                assert!(
                    kinds.contains(&Kind::Hunt) && kinds.contains(&Kind::Hold),
                    "{kinds:?}"
                );
            }
        }
    }
}
