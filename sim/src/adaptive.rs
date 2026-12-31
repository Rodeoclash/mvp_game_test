//! The adaptive bot. In every slice it thinks of a few things to do, its tactics,
//! plays each of them through against what its enemy is likely to do, and picks the
//! one that comes out best. What the enemy is likely to do, and how far the tactics
//! can be trusted, it learns within the match.
//!
//! It plays through with the rules of the game, but it does not know what anyone has
//! planned. How long a zone takes to arm comes with the rules.
//!
//! Of everyone out of its view it knows only where they were in sight last. It plays
//! through as if the enemy it goes for were there, and nobody else around.
//!
//! What it has learned stands at the end of the memory that every bot has, see
//! [`crate::memory`], also in that of a human one, see [`crate::human`]. Little-endian:
//! `u8 tactic` that it picked in the slice before, or 255, `u8 target`, the index of the
//! enemy it dealt with, `u8 contact` (0 or 1), whether it saw that enemy, `u8 quiet`, the
//! slices since anything happened to it, then per player:
//!
//! - `still: u8`, `rushes: u8`, `retreats: u8`, `dodges: u8`: how much it tends to
//!   that, up to 255,
//! - `failed: u8`, the tactic that has just failed against that player, or 255,
//! - for enemies out of sight and then for those in sight, per tactic `value: i16`,
//!   what it has brought against that player on average, in percent of a life, and
//!   `tries: u8`. In the record of its own seat, what it has brought against anyone.
//!
//! If that is missing or makes no sense, it has learned nothing yet.

use rapier3d::prelude::Vector;

use crate::Sim;
use crate::bot::{Bot, Style, Target, flat, is_body_in_view, prefixed};
use crate::combat;
use crate::config::Config;
use crate::map::Spawn;
use crate::memory::Memory;
use crate::plan::{Frame, Plan, ZoneEvent};
use crate::resolve;
use crate::rng::Rng;
use crate::state::{Player, State, Watch, state_hash};
use crate::zone::Cone;

const HEADER_LEN: usize = 4;
const RECORD_LEN: usize = 5 + 3 * 2 * TACTICS.len();
const NO_TACTIC: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tactic {
    /// Stands and watches the enemy, or the way it has to come.
    Hold = 0,
    /// Goes to where it sees the enemy, stops, and shoots.
    Peek = 1,
    /// Runs at the enemy, in a burst if it has time banked.
    Push = 2,
    /// Sidesteps while it shoots.
    Dodge = 3,
    /// Goes where the enemy does not look for it: by another way than the shortest.
    Flank = 4,
    /// Gets out of the enemy's sight.
    FallBack = 5,
    /// Goes to where it sees the enemy better than the enemy sees it: over a parapet,
    /// from above, or from farther away.
    Climb = 6,
    /// Waits out of sight without a zone to bank time, before it crosses what the enemy
    /// watches.
    Gather = 7,
}

const TACTICS: [Tactic; 8] = [
    Tactic::Hold,
    Tactic::Peek,
    Tactic::Push,
    Tactic::Dodge,
    Tactic::Flank,
    Tactic::FallBack,
    Tactic::Climb,
    Tactic::Gather,
];

/// Tries that count at most, so that later ones never stop to matter.
const MOST_TRIES: u8 = 6;
/// Tries against anyone that count at most for a certain enemy.
const MOST_GENERAL_TRIES: f32 = 3.0;
/// How many tries of no effect every tactic starts with.
const DOUBT: f32 = 2.0;
/// Shares of what it can walk in a slice: a player who moves less stands still, and
/// one who comes closer or gets away by more than the other rushes or retreats.
/// Whoever moves otherwise dodges.
const STILL_SHARE: f32 = 0.2;
const CLOSING_SHARE: f32 = 0.35;
/// How far around the place where the enemy would see it first a flank stays.
const DETOUR_RADIUS: f32 = 4.0;
/// The most a flank is longer than the shortest way.
const LONGEST_DETOUR: usize = 3;
/// How many places it looks at in search of a good one.
const PLACES: usize = 160;
/// Radius of the zone around an enemy while it goes somewhere, in metres.
const AIMED_RADIUS: f32 = 1.0;
/// Quiet slices that make it no more impatient.
const MOST_QUIET: u8 = 6;

/// What things are worth, in percent of a life. A frag counts beside what the enemies
/// lose, and a death beside what it loses itself.
const FRAG: f32 = 100.0;
const HURT: f32 = 0.6;
const DEATH: f32 = 50.0;
/// To have the enemy in view as the slice ends, while that one does not have it.
const EDGE: f32 = 25.0;
/// Beside that, to have the enemy in an armed zone, which fires at once.
const FOCUS: f32 = 25.0;
/// A metre closer to the enemy, and how much more of that for every quiet slice.
const METRE: f32 = 0.5;
const IMPATIENCE: f32 = 0.5;
/// A whole slice banked.
const BANKED: f32 = 5.0;
/// Every frag that it is ahead makes it mind its own losses this much more, and every
/// one that it is behind less.
const CAUTION: f32 = 0.03;
const MOST_LEAD: i32 = 5;
/// A whole slice banked before it crosses what someone who stands watches.
const GATHERED: f32 = 20.0;
/// How much of what a tactic has brought before is added to the forecast.
pub const EXPERIENCE: f32 = 0.6;
/// Two tactics closer to each other than this are as good as the same.
const WHIM: f32 = 5.0;
/// What it expects of everyone, whatever their habits, and the least chance that is
/// worth the time to look at.
const UNKNOWN: f32 = 0.3;
const LEAST_CHANCE: f32 = 0.12;
/// Ticks for which a trail has to tell of somebody to show a habit.
const LEAST_SEEN: usize = 10;
/// How much likelier it is that somebody goes on with what it did in the slice before.
const MOMENTUM: f32 = 2.0;
/// Whoever goes the way to the bot more directly than this, as a cosine, comes, and in
/// the opposite direction it gets away.
const DIRECTLY: f32 = 0.5;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Score {
    value: i16,
    tries: u8,
}

impl Score {
    fn add(&mut self, reward: i32) {
        self.tries = (self.tries + 1).min(MOST_TRIES);
        let value = i32::from(self.value);
        self.value = (value + (reward - value) / i32::from(self.tries)) as i16;
    }
}

/// How much a player tends to do something in a slice, up to 255. New slices count
/// a quarter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Habits {
    pub still: u8,
    pub rushes: u8,
    pub retreats: u8,
    pub dodges: u8,
}

/// What it has learned about a player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Record {
    habits: Habits,
    failed: Option<Tactic>,
    /// By whether the enemy was in sight, then by tactic.
    scores: [[Score; TACTICS.len()]; 2],
}

/// What it did in the slice before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Last {
    tactic: Tactic,
    target: usize,
    /// Whether it saw the target.
    contact: bool,
}

/// Whether a player who was `before` a slice ago has died since and is back.
pub fn is_reborn(before: &Player, now: &Player, config: &Config, spawns: &[Spawn]) -> bool {
    // Nobody walks onto a spawn point that exactly.
    now.health == config.player_health
        && spawns.iter().any(|spawn| spawn.pos == now.pos)
        && Vector::from(now.pos).distance(before.pos.into()) > 0.01
}

/// What it has learned in the match.
#[derive(Clone, Debug, PartialEq)]
pub struct Lessons {
    last: Option<Last>,
    quiet: u8,
    /// By player index.
    records: Vec<Record>,
}

fn flat_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    Vector::new(a[0] - b[0], 0.0, a[2] - b[2]).length()
}

fn percent(health: u32, config: &Config) -> f32 {
    100.0 * health as f32 / config.player_health as f32
}

impl Lessons {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN + RECORD_LEN * self.records.len());
        bytes.extend(self.last.map_or([NO_TACTIC, 0, 0], |last| {
            [last.tactic as u8, last.target as u8, last.contact.into()]
        }));
        bytes.push(self.quiet);
        for record in &self.records {
            let Habits {
                still,
                rushes,
                retreats,
                dodges,
            } = record.habits;
            bytes.extend([still, rushes, retreats, dodges]);
            bytes.push(record.failed.map_or(NO_TACTIC, |tactic| tactic as u8));
            for score in record.scores.as_flattened() {
                bytes.extend(score.value.to_le_bytes());
                bytes.push(score.tries);
            }
        }
        bytes
    }

    /// None of them, if `bytes` does not hold those about `player_count` players.
    pub fn decode(bytes: &[u8], player_count: usize) -> Lessons {
        Lessons::try_decode(bytes, player_count).unwrap_or_else(|| Lessons {
            last: None,
            quiet: 0,
            records: vec![Record::default(); player_count],
        })
    }

    fn try_decode(bytes: &[u8], player_count: usize) -> Option<Lessons> {
        let (header, records) = bytes.split_first_chunk::<HEADER_LEN>()?;
        let [tactic, target, contact, quiet] = *header;
        let (records, rest) = records.as_chunks::<RECORD_LEN>();
        let is_whole = rest.is_empty() && records.len() == player_count;
        if !is_whole || usize::from(target) >= player_count {
            return None;
        }
        let last = decode_tactic(tactic)?.map(|tactic| Last {
            tactic,
            target: target.into(),
            contact: contact != 0,
        });
        Some(Lessons {
            last,
            quiet,
            records: records.iter().map(Record::decode).collect::<Option<_>>()?,
        })
    }

    /// Compares what `bot` knows now with what it saw a slice ago, when it made its last
    /// plan.
    pub fn learn(&mut self, before: &Memory, bot: &Bot) {
        let (seen, config, spawns) = (bot.state, &bot.sim.config, &bot.sim.spawns);
        let is_next = seen.slice_index == before.slice_index.wrapping_add(1);
        let last = self.last.take().filter(|_| is_next);
        if is_next {
            let died = |before: &Player, now: &Player| is_reborn(before, now, config, spawns);
            self.watch_habits(before, bot, died);
            self.reward(last, before, seen, config, died);
        }
    }

    /// What everyone did in the slice before: by their trails, or without one those whom it
    /// saw then and sees now. Of all others it has learned nothing.
    fn watch_habits(
        &mut self,
        before: &Memory,
        bot: &Bot,
        died: impl Fn(&Player, &Player) -> bool,
    ) {
        let config = &bot.sim.config;
        let own_pos = before.own().pos;
        let walk = config.move_speed * config.action_seconds;
        for (index, record) in self.records.iter_mut().enumerate() {
            if index == before.seat {
                continue;
            }
            let mut trails = bot.trails_of(index);
            let (from, to, walk) = if let Some(first) = trails.next() {
                let last = trails.next_back().unwrap_or(first);
                let ticks = last.first_tick + last.path.len() - first.first_tick;
                // Nobody knows what somebody was up to who died, or was hardly seen.
                if last.died || ticks < LEAST_SEEN {
                    continue;
                }
                let share = ticks as f32 / f32::from(config.ticks_per_slice);
                (first.start().into(), last.end().into(), share * walk)
            } else {
                let now = &bot.state.players[index];
                match before.in_view(index) {
                    Some(was) if now.is_alive() && !died(&was, now) => (was.pos, now.pos, walk),
                    _ => continue,
                }
            };
            let closed = flat_distance(from, own_pos) - flat_distance(to, own_pos);
            let is_still = flat_distance(from, to) < STILL_SHARE * walk;
            let rushes = closed > CLOSING_SHARE * walk;
            let retreats = closed < -CLOSING_SHARE * walk;
            let habits = &mut record.habits;
            for (habit, is_so) in [
                (&mut habits.still, is_still),
                (&mut habits.rushes, rushes),
                (&mut habits.retreats, retreats),
                (&mut habits.dodges, !is_still && !rushes && !retreats),
            ] {
                let goal = if is_so { u16::from(u8::MAX) } else { 0 };
                *habit = ((3 * u16::from(*habit) + goal) / 4) as u8;
            }
        }
    }

    /// Credits what happened to the tactic that it picked.
    fn reward(
        &mut self,
        last: Option<Last>,
        before: &Memory,
        seen: &State,
        config: &Config,
        died: impl Fn(&Player, &Player) -> bool,
    ) {
        let own = &seen.players[before.seat];
        let frags = own.frags.saturating_sub(before.frags).clamp(-1, 1);
        // In percent of a life, and nothing if it cannot know.
        let lost = |was: &Player, now: &Player| {
            let is_gone = !now.is_alive() && frags > 0;
            let left = if is_gone || died(was, now) {
                0.0
            } else if now.is_alive() {
                percent(now.health, config)
            } else {
                return 0;
            };
            (percent(was.health, config) - left).max(0.0) as i32
        };
        let own_before = before.own();
        let taken = lost(&own_before, own) + if died(&own_before, own) { 50 } else { 0 };
        // Others may have had a part in what the target lost, so that counts half.
        let gain = |target: usize| {
            let was = before.in_view(target);
            100 * frags + was.map_or(0, |was| lost(&was, &seen.players[target]) / 2)
        };

        let (gained, contact) = last.map_or((0, false), |last| (gain(last.target), last.contact));
        let is_quiet = !contact && gained == 0 && taken == 0;
        self.quiet = if is_quiet {
            (self.quiet + 1).min(MOST_QUIET)
        } else {
            0
        };
        let Some(last) = last else { return };
        let reward = gained - taken;
        if !is_quiet {
            self.credit(last, before.seat, reward);
        }
        self.records[last.target].failed = (reward < 0).then_some(last.tactic);
    }

    fn credit(&mut self, last: Last, seat: usize, reward: i32) {
        for record in [last.target, seat] {
            let scores = &mut self.records[record].scores[usize::from(last.contact)];
            scores[last.tactic as usize].add(reward);
        }
    }

    pub fn habits(&self, player: usize) -> Habits {
        self.records[player].habits
    }

    /// The slices since anything happened to it.
    pub fn quiet(&self) -> u8 {
        self.quiet
    }

    /// The tactic that has just failed against that player.
    pub fn failed(&self, player: usize) -> Option<Tactic> {
        self.records[player].failed
    }

    /// The tactic that it picked last.
    pub fn last(&self) -> Option<Tactic> {
        self.last.map(|last| last.tactic)
    }

    /// Remembers that it picks `tactic` against `target`.
    pub fn pick(&mut self, tactic: Tactic, target: &Target) {
        self.last = Some(Last {
            tactic,
            target: target.index,
            contact: !target.is_hidden,
        });
    }

    /// What a tactic has brought so far, against the target and against anyone.
    pub fn learned(&self, tactic: Tactic, target: &Target, seat: usize) -> f32 {
        let [score, general] = [target.index, seat].map(|index| {
            let scores = &self.records[index].scores[usize::from(!target.is_hidden)];
            scores[tactic as usize]
        });
        let tries = f32::from(score.tries);
        let general_tries = f32::from(general.tries).min(MOST_GENERAL_TRIES);
        (f32::from(score.value) * tries + f32::from(general.value) * general_tries)
            / (tries + general_tries + DOUBT)
    }

    /// The plan of the best tactic that can be played now, for the `rest` of the slice
    /// once `bot` has played the frames `first`. Remembers the tactic.
    pub fn choose(&mut self, bot: &Bot, rest: &Bot, first: &[Frame], target: &Target) -> Plan {
        let (tactic, plan) = self.best(bot, rest, first, target);
        self.pick(tactic, target);
        plan
    }

    fn best(&self, bot: &Bot, rest: &Bot, first: &[Frame], target: &Target) -> (Tactic, Plan) {
        let record = &self.records[target.index];
        let mut options = options(rest, target);
        // Never the same mistake twice in a row, if there is anything else to do.
        if options.len() > 1 {
            options.retain(|(tactic, _)| Some(*tactic) != record.failed);
        }
        let forecast = foresee(bot, target, self);
        let still = f32::from(record.habits.still) / 255.0;
        let banked = f32::from(bot.own.banked) / bot.ticks as f32;
        let worth = |(tactic, plan): &(Tactic, Plan)| {
            // What no slice shows by itself.
            let later = match tactic {
                Tactic::Gather => GATHERED * still * (1.0 - banked),
                _ => 0.0,
            };
            let [a, b, c, d] = bot.state.slice_index.to_le_bytes();
            let seed = state_hash(&[a, b, c, d, bot.index as u8, *tactic as u8]);
            forecast.worth(&prefixed(first, plan.clone()))
                + later
                + EXPERIENCE * self.learned(*tactic, target, bot.index)
                + WHIM * Rng(seed).unit()
        };
        options
            .into_iter()
            .map(|option| (worth(&option), option))
            // The first of equals.
            .rev()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, option)| option)
            .expect("it can always hold")
    }
}

fn decode_tactic(number: u8) -> Option<Option<Tactic>> {
    if number == NO_TACTIC {
        return Some(None);
    }
    TACTICS.get(usize::from(number)).copied().map(Some)
}

impl Record {
    fn decode(bytes: &[u8; RECORD_LEN]) -> Option<Record> {
        let ([still, rushes, retreats, dodges, failed], scores) = bytes.split_first_chunk()?;
        let (scores, _) = scores.as_chunks::<3>();
        let score = |index: usize| {
            let [value0, value1, tries] = scores[index];
            Score {
                value: i16::from_le_bytes([value0, value1]),
                tries: tries.min(MOST_TRIES),
            }
        };
        Some(Record {
            habits: Habits {
                still: *still,
                rushes: *rushes,
                retreats: *retreats,
                dodges: *dodges,
            },
            failed: decode_tactic(*failed)?,
            scores: std::array::from_fn(|sight| {
                std::array::from_fn(|tactic| score(sight * TACTICS.len() + tactic))
            }),
        })
    }
}

/// Everything that it could do now.
pub fn options(bot: &Bot, target: &Target) -> Vec<(Tactic, Plan)> {
    let enemy = &target.player;
    let path = bot.way_to(enemy.pos);
    let least = bot.sim.config.zone_min_radius;
    let mut options = Vec::with_capacity(TACTICS.len());
    let mut add = |tactic, plan: Option<Plan>| options.extend(plan.map(|plan| (tactic, plan)));
    if target.is_hidden {
        // To where it is going, and not to where it was.
        let ahead = (target.soon != enemy.pos).then(|| bot.way_to(target.soon));
        let ahead = ahead.as_ref().unwrap_or(&path);
        add(Tactic::Hold, Some(bot.approach(ahead, Style::Camper)));
        add(Tactic::Peek, Some(peek(bot, enemy, &path)));
        add(Tactic::Push, Some(bot.approach(ahead, Style::Rusher)));
        let detour = detour(bot, enemy, &path);
        add(
            Tactic::Flank,
            detour.map(|detour| bot.approach(&detour, Style::Peeker)),
        );
        // A zone that is up would keep it from banking anything.
        let watch = bot.own.watch.filter(|_| bot.ticks > 0);
        let gather = Plan {
            event: watch.map(|_| ZoneEvent {
                tick: 0,
                zone: None,
            }),
            ..bot.hold(ahead, least)
        };
        add(Tactic::Gather, Some(gather));
    } else {
        add(Tactic::Hold, Some(bot.fight(target, Style::Camper)));
        // On the spot, for one who is not going to leave it: that arms soonest.
        let exact = bot.fight_within(target, Style::Camper, least);
        add(Tactic::Hold, Some(exact));
        add(Tactic::Peek, Some(bot.fight(target, Style::Peeker)));
        add(Tactic::Push, Some(bot.fight(target, Style::Rusher)));
        add(Tactic::Dodge, Some(bot.fight(target, Style::Strafer)));
    }
    let [cover, vantage] = places(bot, enemy);
    add(Tactic::FallBack, cover.map(|feet| go(bot, enemy, feet)));
    add(Tactic::Climb, vantage.map(|feet| go(bot, enemy, feet)));
    options
}

/// Goes to `feet` and shoots at the enemy from there.
fn go(bot: &Bot, enemy: &Player, feet: Vector) -> Plan {
    let path = bot.way_to(feet.into());
    walk_facing(bot, enemy, &path)
}

fn walk_facing(bot: &Bot, enemy: &Player, path: &[Vector]) -> Plan {
    let feet = Vector::from(enemy.pos);
    let target = bot.mark_or_middle(&bot.own, feet);
    let (frames, end) = bot.walk(path, bot.walk_ticks(), Some(target));
    let mark = bot.mark_or_middle(&end, feet);
    prefixed(&frames, bot.after(&frames).guard(mark, AIMED_RADIUS))
}

/// Goes on until it sees the enemy, and no farther. If that is too far away for this
/// slice, it just gets closer.
fn peek(bot: &Bot, enemy: &Player, path: &[Vector]) -> Plan {
    let sees = |feet: &Vector| {
        let viewer = Player {
            pos: (*feet).into(),
            ..bot.own
        };
        bot.is_seen_at(enemy.pos.into(), &viewer)
    };
    match path.iter().position(sees) {
        Some(index) if index as f32 * bot.sim.nav.cell() < bot.range(bot.walk_ticks()) => {
            walk_facing(bot, enemy, &path[..=index])
        }
        _ => bot.approach(path, Style::Peeker),
    }
}

/// A way to the enemy that stays away from where the shortest one, `path`, first
/// comes into its view.
fn detour(bot: &Bot, enemy: &Player, path: &[Vector]) -> Option<Vec<Vector>> {
    let seen = path.iter().find(|feet| bot.is_seen_at(**feet, enemy))?;
    let is_free = |feet: Vector| feet.distance(*seen) > DETOUR_RADIUS;
    // Too late to go another way.
    if !is_free(bot.own.pos.into()) || !is_free(enemy.pos.into()) {
        return None;
    }
    let nav = &bot.sim.nav;
    nav.path_through(bot.own.pos.into(), enemy.pos.into(), is_free)
        .filter(|detour| detour.len() <= LONGEST_DETOUR * path.len())
}

/// The nearest place out of the enemy's sight, if it is in sight now, and the best
/// place to shoot at the enemy from. Both within reach of this slice.
pub fn places(bot: &Bot, enemy: &Player) -> [Option<Vector>; 2] {
    let config = &bot.sim.config;
    let own_pos = Vector::from(bot.own.pos);
    let near: Vec<Vector> = bot
        .sim
        .nav
        .reachable(own_pos, bot.range(bot.ticks * 3 / 4))
        .collect();
    let is_exposed = bot.is_seen_at(own_pos, enemy);
    let (mut cover, mut nearest) = (None, f32::INFINITY);
    let (mut vantage, mut best) = (None, 0.0);
    for feet in near.iter().step_by(near.len().div_ceil(PLACES).max(1)) {
        let away = feet.distance(own_pos);
        let is_seen = bot.is_seen_at(*feet, enemy);
        if is_exposed && !is_seen && away < nearest {
            (cover, nearest) = (Some(*feet), away);
        }
        let viewer = Player {
            pos: (*feet).into(),
            ..bot.own
        };
        // Unseen is best, then above, then near.
        let above = (feet.y - enemy.pos[1]).clamp(0.0, config.player_height);
        let value = if is_seen { 0.0 } else { 20.0 } + 5.0 * above - away;
        if value > best && bot.is_seen_at(enemy.pos.into(), &viewer) {
            (vantage, best) = (Some(*feet), value);
        }
    }
    [cover, vantage]
}

/// One thing that may happen in a slice, whatever the bot does.
pub struct Case {
    pub chance: f32,
    /// As the slice begins.
    pub state: State,
    /// What everyone does, by player. The own plan is empty.
    pub plans: Vec<Plan>,
}

/// What may happen in the slice, whatever the bot does.
pub struct Forecast<'a> {
    pub bot: &'a Bot<'a>,
    pub target: usize,
    pub cases: Vec<Case>,
    /// Metres to walk from a point to where it wants to be.
    pub distance: Box<dyn Fn(Vector) -> f32 + 'a>,
    /// How much it wants something to happen.
    pub impatience: f32,
    /// How much more it minds losing than it likes winning.
    pub caution: f32,
}

/// How much a bot wants to get closer after some `quiet` slices.
pub fn impatience(quiet: u8) -> f32 {
    METRE + IMPATIENCE * f32::from(quiet)
}

/// How much more a bot minds losing than it likes winning, by the frags in `state`.
pub fn caution(state: &State, seat: usize) -> f32 {
    let others = state.players.iter().enumerate();
    let best = others
        .filter(|(index, _)| *index != seat)
        .map(|(_, player)| player.frags)
        .max();
    let lead = state.players[seat].frags.saturating_sub(best.unwrap_or(0));
    1.0 + CAUTION * lead.clamp(-MOST_LEAD, MOST_LEAD) as f32
}

/// The plans of everyone but `target` in `state`: whoever else sees the bot is taken to
/// stand and shoot at it.
pub fn bystanders(bot: &Bot, state: &State, target: usize) -> Vec<Plan> {
    let bystander = |index: usize| {
        let other = Bot::new(bot.sim, state, index, 1);
        let itself = other.target_at(bot.index);
        let is_enemy = index != bot.index && index != target && other.own.is_alive();
        if is_enemy && !itself.is_hidden {
            other.fight(&itself, Style::Camper)
        } else {
            Plan::default()
        }
    };
    (0..state.players.len()).map(bystander).collect()
}

fn foresee<'a>(bot: &'a Bot<'a>, target: &Target, lessons: &Lessons) -> Forecast<'a> {
    let mut state = bot.state.clone();
    // It may be out of view.
    state.players[target.index] = target.player;
    let plans = bystanders(bot, &state, target.index);
    let habits = lessons.records[target.index].habits;
    let cases = guesses(bot, &state, target, habits)
        .into_iter()
        .map(|(chance, plan)| {
            let mut plans = plans.clone();
            plans[target.index] = plan;
            Case {
                chance,
                state: state.clone(),
                plans,
            }
        })
        .collect();
    Forecast {
        bot,
        target: target.index,
        cases,
        distance: Box::new(bot.sim.nav.distances(target.player.pos.into())),
        impatience: impatience(lessons.quiet),
        caution: caution(bot.state, bot.index),
    }
}

impl Forecast<'_> {
    /// What `plan` promises, in percent of a life.
    fn worth(&self, plan: &Plan) -> f32 {
        let cases = self.cases.iter();
        cases.map(|case| self.worth_in(case, plan)).sum::<f32>() + self.banks(plan)
    }

    /// What `plan` brings in one case, by how likely that is.
    pub fn worth_in(&self, case: &Case, plan: &Plan) -> f32 {
        let mut plans = case.plans.clone();
        plans[self.bot.index] = plan.clone();
        let mut state = case.state.clone();
        resolve::play(self.bot.sim, &mut state, &plans, |_| {});
        case.chance * self.outcome(&case.state, &state)
    }

    /// What the time that `plan` banks is worth.
    pub fn banks(&self, plan: &Plan) -> f32 {
        let is_watching = self.bot.own.watch.is_some();
        let banks = plan.banks(is_watching, &self.bot.sim.config);
        BANKED * f32::from(banks) / self.bot.ticks as f32
    }

    /// What a slice that began with `start` and ended with `end` has brought.
    pub fn outcome(&self, start: &State, end: &State) -> f32 {
        let Sim { config, level, .. } = self.bot.sim;
        let before = &start.players;
        let (own, enemy) = (&end.players[self.bot.index], &end.players[self.target]);
        let lost = |index: usize| {
            percent(before[index].health, config) - percent(end.players[index].health, config)
        };
        let frags = own.frags - before[self.bot.index].frags;
        let hurt: f32 = (0..before.len())
            .filter(|index| *index != self.bot.index)
            .map(lost)
            .sum();
        let gained = FRAG * frags as f32 + HURT * hurt;
        if !own.is_alive() {
            return gained - self.caution * (lost(self.bot.index) + DEATH);
        }
        let fight = gained - self.caution * lost(self.bot.index);
        if !enemy.is_alive() {
            return fight;
        }
        // Who is better off as the next slice begins.
        let edge = |viewer_index: usize, other_index: usize| {
            let (viewer, other) = (&end.players[viewer_index], &end.players[other_index]);
            if !is_body_in_view(self.bot.sim, viewer, other) {
                return 0.0;
            }
            // The farther the zone on somebody has got with arming, the sooner it fires.
            let is_on_other = |watch: &Watch| {
                let cone = Cone::live(viewer, &watch.zone, config, level);
                let target = cone.and_then(|cone| {
                    combat::find_target(viewer_index, &cone, &end.players, config, level)
                });
                target.is_some_and(|(target, _)| target == other_index)
            };
            let watch = viewer.watch.filter(is_on_other);
            let share = watch.map_or(0.0, |watch| f32::from(watch.age) / f32::from(watch.arm));
            EDGE + FOCUS * share
        };
        let position = edge(self.bot.index, self.target) - edge(self.target, self.bot.index);
        let from = before[self.bot.index].pos;
        let closed = (self.distance)(from.into()) - (self.distance)(own.pos.into());
        fight + position + self.impatience * closed
    }
}

/// What the target may do in a slice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Stand,
    Come,
    Dodge,
    Retreat,
}

/// How likely each move is, by the habits of the target.
pub fn chances(habits: Habits) -> [(Move, f32); 4] {
    let habit = |habit: u8| UNKNOWN + f32::from(habit) / 255.0;
    let [still, comes, dodges] = [habits.still, habits.rushes, habits.dodges].map(habit);
    let retreats = f32::from(habits.retreats) / 255.0;
    let sum = still + comes + dodges + retreats;
    [
        (Move::Stand, still / sum),
        (Move::Come, comes / sum),
        (Move::Dodge, dodges / sum),
        (Move::Retreat, retreats / sum),
    ]
}

/// The same for the player at `index`, who is at `pos`, once the bot also reckons with
/// what that one did in the slice before.
pub fn leanings(bot: &Bot, habits: Habits, index: usize, pos: [f32; 3]) -> [(Move, f32); 4] {
    let mut likely = chances(habits);
    let went = bot.trail_of(index).map(|trail| {
        let to_bot = flat(Vector::from(bot.own.pos) - Vector::from(pos));
        let velocity = flat(trail.velocity());
        let along = velocity.normalize_or_zero().dot(to_bot.normalize_or_zero());
        if velocity.length() < STILL_SHARE * bot.sim.config.stride(false) {
            Move::Stand
        } else if along > DIRECTLY {
            Move::Come
        } else if along < -DIRECTLY {
            Move::Retreat
        } else {
            Move::Dodge
        }
    });
    // Whoever is in view would have left a trail if it had moved.
    let is_in_view = bot.state.players[index].is_alive();
    let went = went.or_else(|| is_in_view.then_some(Move::Stand));
    for (next, chance) in &mut likely {
        if Some(*next) == went {
            *chance *= MOMENTUM;
        }
    }
    let sum: f32 = likely.iter().map(|(_, chance)| chance).sum();
    likely.map(|(next, chance)| (next, chance / sum))
}

/// The player `target` of `state` in front of its next slice, as the bot sees it.
pub struct Rival<'a> {
    /// Once it has run from grenades.
    itself: Bot<'a>,
    first: Vec<Frame>,
    /// The bot, as its target.
    bot: Target,
    path: Vec<Vector>,
}

impl<'a> Rival<'a> {
    /// With the bot out of sight, it walks towards `place`, or watches the way there. It
    /// may have to turn there first.
    pub fn new(bot: &Bot<'a>, state: &'a State, target: usize, place: [f32; 3]) -> Rival<'a> {
        // Which way it is going to dodge is anyone's guess.
        let side = if state_hash(&state.slice_index.to_be_bytes()) & 1 == 0 {
            1
        } else {
            -1
        };
        let enemy = Bot::new(bot.sim, state, target, side);
        let first = enemy.flee(&enemy.blasts()).unwrap_or_default();
        let itself = enemy.after(&first);
        let bot = itself.target_at(bot.index);
        let path = itself.way_to(place);
        Rival {
            itself,
            first,
            bot,
            path,
        }
    }

    /// What it does if it makes that move, which is what the bot would do in its place.
    /// `None` if there is nowhere to retreat to.
    pub fn plan(&self, next: Move) -> Option<Plan> {
        let is_hidden = self.bot.is_hidden;
        let style = match next {
            Move::Stand => Style::Camper,
            Move::Come => Style::Rusher,
            Move::Dodge if is_hidden => Style::Peeker,
            Move::Dodge => Style::Strafer,
            Move::Retreat => {
                let [cover, _] = places(&self.itself, &self.bot.player);
                let plan = go(&self.itself, &self.bot.player, cover?);
                return Some(prefixed(&self.first, plan));
            }
        };
        let plan = if is_hidden {
            self.itself.approach(&self.path, style)
        } else {
            self.itself.fight(&self.bot, style)
        };
        Some(prefixed(&self.first, plan))
    }
}

/// What the target may do in `state` and how likely that is, by its habits and by what it
/// has just done.
fn guesses(bot: &Bot, state: &State, target: &Target, habits: Habits) -> Vec<(f32, Plan)> {
    // It is taken to know where the bot is.
    let rival = Rival::new(bot, state, target.index, state.players[bot.index].pos);
    leanings(bot, habits, target.index, target.player.pos)
        .into_iter()
        // Not worth the time.
        .filter(|(_, chance)| *chance > LEAST_CHANCE)
        .filter_map(|(next, chance)| Some((chance, rival.plan(next)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{CONFIG, OFFICE};
    use crate::trail::Trail;
    use crate::{SimError, bot};

    fn sim() -> Sim {
        Sim::new(CONFIG, OFFICE).unwrap()
    }

    /// Two players who see each other across the corridor in the south, or do not
    /// because the second is behind the wall north of it.
    fn duel(sim: &Sim, is_hidden: bool) -> State {
        let state = sim.initial_state(2, 0).unwrap();
        let mut state = State::decode(&state).unwrap();
        state.players[0].pos = [-9.0, 0.0, 13.5];
        state.players[0].yaw = 27000;
        state.players[1].pos = [3.0, 0.0, if is_hidden { 9.0 } else { 13.5 }];
        state.players[1].yaw = 9000;
        state
    }

    /// Plans for player 0. Returns its new memory, too, and what that has learned.
    fn plan_for(sim: &Sim, state: &State, memory: &[u8]) -> (Plan, Vec<u8>, Lessons) {
        let (plan, memory) = bot::plan(
            sim,
            state,
            &[],
            0,
            Style::Adaptive,
            &crate::skill::Skill::AVERAGE,
            memory,
        );
        let players = state.players.len();
        let (_, more) = Memory::decode(&memory, 0, players).unwrap();
        let lessons = Lessons::decode(more, players);
        (plan, memory, lessons)
    }

    #[test]
    fn a_tactic_that_failed_is_not_repeated_at_once() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let (_, mut memory, lessons) = plan_for(&sim, &state, &[]);
        let mut tactics = vec![lessons.last.unwrap().tactic];
        for slice in 1..12 {
            // Two of three slices cost it a third of its health, whatever it does.
            state.slice_index = slice;
            state.players[0].health = [100, 67, 34][slice as usize % 3];
            let failed = tactics[tactics.len() - 1];
            let lessons;
            (_, memory, lessons) = plan_for(&sim, &state, &memory);
            let tactic = lessons.last.unwrap().tactic;
            if state.players[0].health < 100 {
                assert_eq!(lessons.records[1].failed, Some(failed));
                assert_ne!(tactic, failed, "{tactics:?}");
            }
            tactics.push(tactic);
        }
        tactics.sort_by_key(|tactic| *tactic as u8);
        tactics.dedup();
        assert!(tactics.len() >= 3, "{tactics:?}");
    }

    #[test]
    fn habits_follow_what_a_player_does() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let (_, mut memory, mut lessons) = plan_for(&sim, &state, &[]);
        let mut habits_after = |moves: [f32; 6]| {
            for x in moves {
                state.slice_index += 1;
                state.players[1].pos[0] += x;
                (_, memory, lessons) = plan_for(&sim, &state, &memory);
            }
            lessons.records[1].habits
        };
        let habits = habits_after([0.0; 6]);
        assert!(habits.still > 200 && habits.rushes == 0, "{habits:?}");
        let habits = habits_after([-3.0, -3.0, -3.0, 0.0, 0.0, 0.0]);
        assert!(habits.rushes > 40 && habits.rushes < 200, "{habits:?}");
        let habits = habits_after([2.5; 6]);
        assert!(habits.retreats > 200 && habits.still < 80, "{habits:?}");
    }

    #[test]
    fn trails_teach_it_the_habits_of_those_out_of_its_view() {
        let sim = sim();
        let start = duel(&sim, true);
        let next = State {
            slice_index: 1,
            ..start.clone()
        };
        let (_, memory, _) = plan_for(&sim, &start, &[]);
        let trail = |from: f32, to: f32| Trail {
            player: 1,
            first_tick: 0,
            path: (0..60)
                .map(|tick| Vector::new(from + (to - from) * tick as f32 / 59.0, 0.0, 9.0))
                .collect(),
            died: false,
        };
        let learned = |trails: &[Trail]| {
            let skill = &crate::skill::Skill::AVERAGE;
            let style = Style::Adaptive;
            let (_, memory) = bot::plan(&sim, &next, trails, 0, style, skill, &memory);
            let (_, more) = Memory::decode(&memory, 0, 2).unwrap();
            Lessons::decode(more, 2).records[1].habits
        };
        // The bot is at x = -9.
        assert!(learned(&[trail(9.0, 3.0)]).rushes > 0);
        assert!(learned(&[trail(3.0, 9.0)]).retreats > 0);
        // A glimpse of one who runs is no sign that it stands, and nothing no sign at all.
        let glimpse = Trail {
            first_tick: 20,
            path: trail(9.0, 3.0).path[20..32].to_vec(),
            ..trail(9.0, 3.0)
        };
        let habits = learned(&[glimpse]);
        assert!(habits.rushes > 0 && habits.still == 0);
        assert_eq!(learned(&[]), Habits::default());
    }

    #[test]
    fn it_expects_everyone_to_go_on_with_what_they_did() {
        let sim = sim();
        let state = duel(&sim, false);
        let pos = state.players[1].pos;
        let step = |x: f32, z: f32| Trail {
            player: 1,
            first_tick: 50,
            path: (-9..=0)
                .map(|tick| Vector::from(pos) + Vector::new(x, 0.0, z) * tick as f32)
                .collect(),
            died: false,
        };
        let likeliest = |trails: &[Trail]| {
            let bot = Bot {
                trails,
                ..Bot::new(&sim, &state, 0, 1)
            };
            let likely = leanings(&bot, Habits::default(), 1, pos);
            assert!((likely.iter().map(|(_, chance)| chance).sum::<f32>() - 1.0).abs() < 1e-5);
            let best = likely.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
            best.unwrap().0
        };
        // The bot is to the west.
        assert_eq!(likeliest(&[step(-0.1, 0.0)]), Move::Come);
        assert_eq!(likeliest(&[step(0.0, 0.1)]), Move::Dodge);
        assert_eq!(likeliest(&[]), Move::Stand);
    }

    #[test]
    fn what_happens_out_of_its_view_teaches_it_nothing_about_habits() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let (_, mut memory, _) = plan_for(&sim, &state, &[]);
        // In sight and out of sight in turn, never twice in a row.
        for slice in 1..6 {
            state.slice_index = slice;
            state.players[1].pos[2] = if slice % 2 == 1 { 9.0 } else { 13.5 };
            let lessons;
            (_, memory, lessons) = plan_for(&sim, &state, &memory);
            assert_eq!(lessons.records[1].habits, Habits::default());
        }
    }

    #[test]
    fn whoever_dies_is_told_from_one_who_walks_away() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let (_, memory, lessons) = plan_for(&sim, &state, &[]);
        let tactic = lessons.last.unwrap().tactic;
        state.slice_index = 1;
        // Both died at once and scored, and are out of each other's sight.
        let spawns = State::decode(&sim.initial_state(4, 0).unwrap()).unwrap();
        for (player, spawn) in state.players.iter_mut().zip(&spawns.players[2..]) {
            *player = *spawn;
            player.frags = 1;
        }
        let (_, _, lessons) = plan_for(&sim, &state, &memory);
        let score = lessons.records[1].scores[1][tactic as usize];
        // 100 for the frag and half of the enemy's life, for its own and 50 more.
        assert_eq!((score.value, score.tries), (0, 1));
        assert_eq!(lessons.records[1].habits, Habits::default());

        // A walk that ends elsewhere is a retreat, and brought nothing.
        let mut state = duel(&sim, false);
        state.slice_index = 1;
        state.players[1].pos[0] += 5.0;
        let (_, _, lessons) = plan_for(&sim, &state, &memory);
        assert!(lessons.records[1].habits.retreats > 0);
        assert_eq!(lessons.records[1].scores[1][tactic as usize].value, 0);
    }

    #[test]
    fn the_situation_decides_what_it_can_do() {
        let sim = sim();
        let tactics = |state: &State| {
            let bot = Bot::new(&sim, state, 0, 1);
            let options = options(&bot, &bot.target_at(1));
            options
                .iter()
                .map(|(tactic, _)| *tactic)
                .collect::<Vec<_>>()
        };
        let in_sight = tactics(&duel(&sim, false));
        assert!(in_sight.contains(&Tactic::Dodge) && in_sight.contains(&Tactic::FallBack));
        assert!(!in_sight.contains(&Tactic::Gather));
        let hidden = tactics(&duel(&sim, true));
        for tactic in [Tactic::Peek, Tactic::Gather] {
            assert!(hidden.contains(&tactic), "{tactic:?} not in {hidden:?}");
        }
        assert!(!hidden.contains(&Tactic::Dodge) && !hidden.contains(&Tactic::FallBack));
        // Every tactic is a valid plan, not only the one it picks.
        for state in [duel(&sim, false), duel(&sim, true)] {
            let bot = Bot::new(&sim, &state, 0, 1);
            for (tactic, plan) in options(&bot, &bot.target_at(1)) {
                let valid = sim.validate_plan(&state.encode(), 0, &plan.encode());
                assert_eq!(valid, Ok::<(), SimError>(()), "{tactic:?}");
            }
        }
    }

    #[test]
    fn it_throws_beside_whatever_else_it_does_at_who_does_not_see_it() {
        let sim = sim();
        let mut memory = vec![];
        // Not at an enemy who faces it, but then at where it saw that one last.
        for slice in 0..2 {
            let mut state = duel(&sim, slice == 1);
            state.slice_index = slice;
            let (plan, new_memory, _) = plan_for(&sim, &state, &memory);
            memory = new_memory;
            let throws = plan.frames.iter().filter(|frame| frame.throw).count();
            assert_eq!(throws, slice as usize);
            assert!(plan.placement().is_some());
        }
    }

    #[test]
    fn it_does_not_know_the_random_numbers_of_the_match() {
        let sim = sim();
        let state = duel(&sim, false);
        let other = State {
            rng: Rng(12345),
            ..state.clone()
        };
        assert_eq!(plan_for(&sim, &state, &[]), plan_for(&sim, &other, &[]));
    }

    #[test]
    fn falling_back_ends_out_of_sight() {
        let sim = sim();
        let state = duel(&sim, false);
        let bot = Bot::new(&sim, &state, 0, 1);
        let enemy = bot.target_at(1).player;
        let [cover, _] = places(&bot, &enemy);
        assert!(bot.is_seen_at(bot.own.pos.into(), &enemy));
        assert!(!bot.is_seen_at(cover.unwrap(), &enemy));
    }
}
