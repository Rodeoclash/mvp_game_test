//! The adaptive bot. In every slice it thinks of a few things to do, its tactics,
//! plays each of them through against what its enemy is likely to do, and picks the
//! one that comes out best. What the enemy is likely to do, and how far the tactics
//! can be trusted, it learns within the match.
//!
//! It plays through with the rules of the game, but with random numbers of its own:
//! it neither knows how the shots of the coming slice are going to scatter, nor what
//! anyone has planned.
//!
//! What it knows about the past is its memory, which the caller keeps from slice to
//! slice. Little-endian: `u8 version`, `u8 player_count`, `u8 seat`, the index of the
//! player it plays, `u32 slice_index` of the state it planned for, `u8 tactic` that
//! it picked then, or 255, `u8 target`, the index of the enemy it dealt with, `u8
//! contact` (0 or 1), whether it saw that enemy, `u8 quiet`, the slices since
//! anything happened to it, then per player:
//!
//! - `pos: 3 x f32`, `health: u32`, `frags: i32` in that state,
//! - `still: u8`, `rushes: u8`, `retreats: u8`, `dodges: u8`, `throws: u8`: how much
//!   it tends to that, up to 255,
//! - `failed: u8`, the tactic that has just failed against that player, or 255,
//! - for enemies out of sight and then for those in sight, per tactic `value: i16`,
//!   what it has brought against that player on average, in percent of a life, and
//!   `tries: u8`. In the record of its own seat, what it has brought against anyone.
//!
//! At the end is a `u64` checksum of everything before it. A memory that is damaged
//! or belongs to something else counts as empty.

use rapier3d::prelude::Vector;

use crate::bot::{Bot, Style, Target, facing, wrap};
use crate::combat::center;
use crate::config::Config;
use crate::map::Spawn;
use crate::plan::Plan;
use crate::resolve;
use crate::rng::Rng;
use crate::state::{Player, State, put_vector, state_hash};
use crate::zone::eye;

const VERSION: u8 = 1;
const HEADER_LEN: usize = 11;
const RECORD_LEN: usize = 26 + 3 * 2 * TACTICS.len();
const CHECKSUM_LEN: usize = 8;
const NO_TACTIC: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Tactic {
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
    /// Throws a grenade.
    Throw = 7,
    /// Waits out of sight to bank time, before it crosses what the enemy watches.
    Gather = 8,
}

const TACTICS: [Tactic; 9] = [
    Tactic::Hold,
    Tactic::Peek,
    Tactic::Push,
    Tactic::Dodge,
    Tactic::Flank,
    Tactic::FallBack,
    Tactic::Climb,
    Tactic::Throw,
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
/// To have the enemy in the centre of the view as the slice ends, while that one looks
/// away.
const EDGE: f32 = 25.0;
/// A metre closer to the enemy, and how much more of that for every quiet slice.
const METRE: f32 = 0.5;
const IMPATIENCE: f32 = 0.5;
/// A whole slice banked.
const BANKED: f32 = 5.0;
/// Every frag that it is ahead makes it mind its own losses this much more, and every
/// one that it is behind less.
const CAUTION: f32 = 0.03;
const MOST_LEAD: i32 = 5;
/// A grenade, which goes off too late for the forecast, against someone who moves and
/// how much more against one who stands.
const GRENADE: f32 = 12.0;
const GRENADE_AT_STILL: f32 = 20.0;
/// A whole slice banked before it crosses what someone who stands watches.
const GATHERED: f32 = 20.0;
/// How much of what a tactic has brought before is added to the forecast.
const EXPERIENCE: f32 = 0.6;
/// Two tactics closer to each other than this are as good as the same.
const WHIM: f32 = 5.0;
/// What it expects of everyone, whatever their habits, and the least chance that is
/// worth the time to look at.
const UNKNOWN: f32 = 0.3;
const LEAST_CHANCE: f32 = 0.12;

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
struct Habits {
    still: u8,
    rushes: u8,
    retreats: u8,
    dodges: u8,
    /// Set by a throw, from where it fades, as nobody can throw in every slice.
    throws: u8,
}

/// What it remembers of a player.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    pos: [f32; 3],
    health: u32,
    frags: i32,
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

#[derive(Clone, Debug, PartialEq)]
struct Memory {
    seat: usize,
    slice_index: u32,
    last: Option<Last>,
    quiet: u8,
    /// By player index.
    records: Vec<Record>,
}

/// Plans a slice and remembers it.
pub fn plan(bot: &Bot, memory: &[u8]) -> (Plan, Vec<u8>) {
    let state = bot.state;
    let mut memory = Memory::decode(memory)
        .filter(|memory| memory.seat == bot.index && memory.records.len() == state.players.len())
        .unwrap_or_else(|| Memory::new(state, bot.index));
    memory.learn(state, &bot.sim.config, &bot.sim.spawns);

    let (mut plan, mut last) = (Plan::default(), None);
    if let Some(target) = bot.target() {
        if let Some(escape) = bot.flee(target.player) {
            plan = escape;
        } else {
            let (tactic, chosen) = memory.choose(bot, &target);
            plan = bot.avoid_blasts(chosen, &target, Style::Adaptive);
            last = Some(Last {
                tactic,
                target: target.index,
                contact: !target.is_hidden,
            });
        }
    }
    memory.last = last;
    (plan, memory.encode())
}

fn flat_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    Vector::new(a[0] - b[0], 0.0, a[2] - b[2]).length()
}

fn percent(health: u32, config: &Config) -> f32 {
    100.0 * health as f32 / config.player_health as f32
}

impl Memory {
    fn new(state: &State, seat: usize) -> Memory {
        let record = |player: &Player| Record {
            pos: player.pos,
            health: player.health,
            frags: player.frags,
            habits: Habits::default(),
            failed: None,
            scores: [[Score::default(); TACTICS.len()]; 2],
        };
        Memory {
            seat,
            slice_index: state.slice_index,
            last: None,
            quiet: 0,
            records: state.players.iter().map(record).collect(),
        }
    }

    fn encode(&self) -> Vec<u8> {
        let len = HEADER_LEN + RECORD_LEN * self.records.len() + CHECKSUM_LEN;
        let mut bytes = Vec::with_capacity(len);
        bytes.extend([VERSION, self.records.len() as u8, self.seat as u8]);
        bytes.extend(self.slice_index.to_le_bytes());
        bytes.extend(self.last.map_or([NO_TACTIC, 0, 0], |last| {
            [last.tactic as u8, last.target as u8, last.contact.into()]
        }));
        bytes.push(self.quiet);
        for record in &self.records {
            put_vector(&mut bytes, record.pos);
            bytes.extend(record.health.to_le_bytes());
            bytes.extend(record.frags.to_le_bytes());
            let Habits {
                still,
                rushes,
                retreats,
                dodges,
                throws,
            } = record.habits;
            bytes.extend([still, rushes, retreats, dodges, throws]);
            bytes.push(record.failed.map_or(NO_TACTIC, |tactic| tactic as u8));
            for score in record.scores.as_flattened() {
                bytes.extend(score.value.to_le_bytes());
                bytes.push(score.tries);
            }
        }
        bytes.extend(state_hash(&bytes).to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Memory> {
        let (bytes, checksum) = bytes.split_last_chunk::<CHECKSUM_LEN>()?;
        if state_hash(bytes) != u64::from_le_bytes(*checksum) {
            return None;
        }
        let (header, records) = bytes.split_first_chunk::<HEADER_LEN>()?;
        let [
            version,
            count,
            seat,
            slice_index @ ..,
            tactic,
            target,
            contact,
            quiet,
        ] = *header;
        let (records, rest) = records.as_chunks::<RECORD_LEN>();
        let is_whole = rest.is_empty() && records.len() == usize::from(count);
        if version != VERSION || !is_whole || seat >= count || target >= count {
            return None;
        }
        let last = decode_tactic(tactic)?.map(|tactic| Last {
            tactic,
            target: target.into(),
            contact: contact != 0,
        });
        Some(Memory {
            seat: seat.into(),
            slice_index: u32::from_le_bytes(slice_index),
            last,
            quiet,
            records: records.iter().map(Record::decode).collect::<Option<_>>()?,
        })
    }

    /// Compares `state` with the one before, which its last plan was for.
    fn learn(&mut self, state: &State, config: &Config, spawns: &[Spawn]) {
        let is_next = state.slice_index == self.slice_index.wrapping_add(1);
        let last = self.last.take().filter(|_| is_next);
        if is_next {
            let died = |(record, player): (&Record, &Player)| {
                // Nobody walks onto a spawn point that exactly.
                player.health == config.player_health
                    && spawns.iter().any(|spawn| spawn.pos == player.pos)
                    && Vector::from(player.pos).distance(record.pos.into()) > 0.01
            };
            let died: Vec<bool> = self.records.iter().zip(&state.players).map(died).collect();
            self.watch_habits(state, config, &died);
            self.reward(last, state, config, &died);
        }
        self.slice_index = state.slice_index;
        for (record, player) in self.records.iter_mut().zip(&state.players) {
            record.pos = player.pos;
            record.health = player.health;
            record.frags = player.frags;
        }
    }

    /// What everyone did in the slice before.
    fn watch_habits(&mut self, state: &State, config: &Config, died: &[bool]) {
        let own_pos = self.records[self.seat].pos;
        let walk = config.move_speed * config.action_seconds;
        for (index, record) in self.records.iter_mut().enumerate() {
            let habits = &mut record.habits;
            let threw = state.grenades.iter().any(|grenade| {
                let age = i32::from(config.grenade_fuse_ticks) - grenade.fuse;
                usize::from(grenade.owner) == index && age <= config.ticks_per_slice.into()
            });
            habits.throws = if threw {
                u8::MAX
            } else {
                habits.throws - habits.throws / 8
            };
            if died[index] {
                continue;
            }
            let pos = state.players[index].pos;
            let closed = flat_distance(record.pos, own_pos) - flat_distance(pos, own_pos);
            let is_still = flat_distance(record.pos, pos) < STILL_SHARE * walk;
            let rushes = closed > CLOSING_SHARE * walk;
            let retreats = closed < -CLOSING_SHARE * walk;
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
    fn reward(&mut self, last: Option<Last>, state: &State, config: &Config, died: &[bool]) {
        let lost = |index: usize| {
            let before = percent(self.records[index].health, config);
            let after = if died[index] {
                0.0
            } else {
                percent(state.players[index].health, config)
            };
            (before - after).max(0.0) as i32
        };
        let own = &state.players[self.seat];
        let frags = own.frags.saturating_sub(self.records[self.seat].frags);
        // Others may have had a part in what the target lost, so that counts half.
        let gain = |target: usize| 100 * frags.clamp(-1, 1) + lost(target) / 2;
        let taken = lost(self.seat) + if died[self.seat] { 50 } else { 0 };

        let (gained, contact) = last.map_or((0, false), |last| (gain(last.target), last.contact));
        let is_quiet = !contact && gained == 0 && taken == 0;
        self.quiet = if is_quiet {
            (self.quiet + 1).min(MOST_QUIET)
        } else {
            0
        };
        let Some(last) = last else { return };
        let went_off = state.grenades.iter().any(|grenade| {
            let ticks = i32::from(config.ticks_per_slice);
            usize::from(grenade.owner) == self.seat && (-ticks..=0).contains(&grenade.fuse)
        });
        let reward = gained - taken;
        if went_off {
            // Whatever it did meanwhile did not bring that about.
            let throw = Last {
                tactic: Tactic::Throw,
                contact: false,
                ..last
            };
            self.credit(throw, gained);
        }
        if !is_quiet {
            self.credit(last, if went_off { -taken } else { reward });
        }
        self.records[last.target].failed = (reward < 0).then_some(last.tactic);
    }

    fn credit(&mut self, last: Last, reward: i32) {
        for record in [last.target, self.seat] {
            let scores = &mut self.records[record].scores[usize::from(last.contact)];
            scores[last.tactic as usize].add(reward);
        }
    }

    /// What a tactic has brought so far, against the target and against anyone.
    fn learned(&self, tactic: Tactic, target: &Target) -> f32 {
        let [score, general] = [target.index, self.seat].map(|index| {
            let scores = &self.records[index].scores[usize::from(!target.is_hidden)];
            scores[tactic as usize]
        });
        let tries = f32::from(score.tries);
        let general_tries = f32::from(general.tries).min(MOST_GENERAL_TRIES);
        (f32::from(score.value) * tries + f32::from(general.value) * general_tries)
            / (tries + general_tries + DOUBT)
    }

    /// The best tactic that can be played now, and its plan.
    fn choose(&self, bot: &Bot, target: &Target) -> (Tactic, Plan) {
        let record = &self.records[target.index];
        let mut options = options(bot, target);
        // Never the same mistake twice in a row, if there is anything else to do.
        if options.len() > 1 {
            options.retain(|(tactic, _)| Some(*tactic) != record.failed);
        }
        let forecast = Forecast::new(bot, target, self);
        let still = f32::from(record.habits.still) / 255.0;
        let banked = f32::from(bot.own.banked) / bot.ticks as f32;
        let worth = |(tactic, plan): &(Tactic, Plan)| {
            // What no slice shows by itself.
            let later = match tactic {
                Tactic::Throw => GRENADE + GRENADE_AT_STILL * still,
                Tactic::Gather => GATHERED * still * (1.0 - banked),
                _ => 0.0,
            };
            let [a, b, c, d] = self.slice_index.to_le_bytes();
            let seed = state_hash(&[a, b, c, d, self.seat as u8, *tactic as u8]);
            forecast.worth(plan)
                + later
                + EXPERIENCE * self.learned(*tactic, target)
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
        let (words, _) = bytes.as_chunks::<4>();
        let [still, rushes, retreats, dodges, throws, failed] = bytes[20..26].try_into().ok()?;
        let (scores, _) = bytes[26..].as_chunks::<3>();
        let score = |index: usize| {
            let [value0, value1, tries] = scores[index];
            Score {
                value: i16::from_le_bytes([value0, value1]),
                tries: tries.min(MOST_TRIES),
            }
        };
        Some(Record {
            pos: [0, 1, 2].map(|axis| f32::from_le_bytes(words[axis])),
            health: u32::from_le_bytes(words[3]),
            frags: i32::from_le_bytes(words[4]),
            habits: Habits {
                still,
                rushes,
                retreats,
                dodges,
                throws,
            },
            failed: decode_tactic(failed)?,
            scores: std::array::from_fn(|sight| {
                std::array::from_fn(|tactic| score(sight * TACTICS.len() + tactic))
            }),
        })
    }
}

/// Everything that it could do now.
fn options(bot: &Bot, target: &Target) -> Vec<(Tactic, Plan)> {
    let enemy = target.player;
    let path = bot.way_to(enemy);
    let mut options = Vec::with_capacity(TACTICS.len());
    let mut add = |tactic, plan: Option<Plan>| options.extend(plan.map(|plan| (tactic, plan)));
    if target.is_hidden {
        add(
            Tactic::Hold,
            Some(bot.approach(enemy, &path, Style::Camper)),
        );
        add(Tactic::Peek, Some(peek(bot, enemy, &path)));
        add(
            Tactic::Push,
            Some(bot.approach(enemy, &path, Style::Rusher)),
        );
        let detour = detour(bot, enemy, &path);
        add(
            Tactic::Flank,
            detour.map(|detour| bot.approach(enemy, &detour, Style::Peeker)),
        );
        add(Tactic::Throw, bot.throw(target));
        let zone = bot.sim.config.zone_min_radius;
        add(Tactic::Gather, Some(bot.hold(enemy, &path, zone)));
    } else {
        add(Tactic::Hold, Some(bot.fight(target, Style::Camper)));
        add(Tactic::Peek, Some(bot.fight(target, Style::Peeker)));
        add(Tactic::Push, Some(bot.fight(target, Style::Rusher)));
        add(Tactic::Dodge, Some(bot.fight(target, Style::Strafer)));
    }
    let [cover, vantage] = places(bot, enemy);
    add(Tactic::FallBack, cover.map(|feet| go(bot, enemy, feet)));
    add(Tactic::Climb, vantage.map(|feet| go(bot, enemy, feet)));
    options
}

/// Goes to `feet` and shoots at the enemy from there, and on the way.
fn go(bot: &Bot, enemy: &Player, feet: Vector) -> Plan {
    let path = bot.sim.nav.path(bot.own.pos.into(), feet);
    walk_facing(bot, enemy, &path)
}

fn walk_facing(bot: &Bot, enemy: &Player, path: &[Vector]) -> Plan {
    let target = center(enemy, &bot.sim.config);
    let (action, ticks) = bot.watch(target, AIMED_RADIUS);
    let (frames, _) = bot.walk(path, ticks, Some(target));
    Plan { action, frames }
}

/// Goes on until it sees the enemy, and no farther. If that is too far away for this
/// slice, it just gets closer.
fn peek(bot: &Bot, enemy: &Player, path: &[Vector]) -> Plan {
    let target = center(enemy, &bot.sim.config);
    let sees = |feet: &Vector| {
        let viewer = Player {
            pos: (*feet).into(),
            ..bot.own
        };
        bot.sees(&viewer, target)
    };
    match path.iter().position(sees) {
        Some(index) if index as f32 * bot.sim.nav.cell() < bot.range(bot.ticks) => {
            walk_facing(bot, enemy, &path[..=index])
        }
        _ => bot.approach(enemy, path, Style::Peeker),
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
fn places(bot: &Bot, enemy: &Player) -> [Option<Vector>; 2] {
    let config = &bot.sim.config;
    let own_pos = Vector::from(bot.own.pos);
    let near: Vec<Vector> = bot
        .sim
        .nav
        .reachable(own_pos, bot.range(bot.ticks * 3 / 4))
        .collect();
    let is_exposed = bot.is_seen_at(own_pos, enemy);
    let target = center(enemy, config);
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
        if value > best && bot.sees(&viewer, target) {
            (vantage, best) = (Some(*feet), value);
        }
    }
    [cover, vantage]
}

/// What may happen in the slice, whatever the bot does.
struct Forecast<'a> {
    bot: &'a Bot<'a>,
    target: usize,
    /// What everyone may do, by player, and how likely that is. The own plan is empty.
    cases: Vec<(f32, Vec<Plan>)>,
    state: State,
    /// Metres to walk to the target from a point.
    distance: Box<dyn Fn(Vector) -> f32 + 'a>,
    /// How much it wants something to happen.
    impatience: f32,
    /// How much more it minds losing than it likes winning.
    caution: f32,
}

impl<'a> Forecast<'a> {
    fn new(bot: &'a Bot<'a>, target: &Target, memory: &Memory) -> Forecast<'a> {
        let state = bot.state;
        let mut state = state.clone();
        // Not the match's own, which would tell where the shots are going to go.
        state.rng = Rng(state_hash(&state.slice_index.to_le_bytes()) ^ bot.index as u64);

        // Whoever else sees the bot is taken to stand and shoot at it.
        let bystander = |index: usize| {
            let other = Bot::new(bot.sim, bot.state, index, 1);
            let itself = other.target_at(bot.index);
            let is_enemy = index != bot.index && index != target.index && other.own.is_alive();
            if is_enemy && !itself.is_hidden {
                other.fight(&itself, Style::Camper)
            } else {
                Plan::default()
            }
        };
        let plans: Vec<Plan> = (0..state.players.len()).map(bystander).collect();
        let cases = guesses(bot, target, memory.records[target.index].habits)
            .into_iter()
            .map(|(chance, plan)| {
                let mut plans = plans.clone();
                plans[target.index] = plan;
                (chance, plans)
            })
            .collect();

        let others = state.players.iter().enumerate();
        let best = others
            .filter(|(index, _)| *index != bot.index)
            .map(|(_, player)| player.frags)
            .max();
        let lead = bot.own.frags.saturating_sub(best.unwrap_or(0));
        Forecast {
            bot,
            target: target.index,
            cases,
            state,
            distance: Box::new(bot.sim.nav.distances(target.player.pos.into())),
            impatience: METRE + IMPATIENCE * f32::from(memory.quiet),
            caution: 1.0 + CAUTION * lead.clamp(-MOST_LEAD, MOST_LEAD) as f32,
        }
    }

    /// What `plan` promises, in percent of a life.
    fn worth(&self, plan: &Plan) -> f32 {
        let case = |(chance, plans): &(f32, Vec<Plan>)| {
            let mut plans = plans.clone();
            plans[self.bot.index] = plan.clone();
            let mut state = self.state.clone();
            resolve::play(self.bot.sim, &mut state, &plans, |_| {});
            chance * self.outcome(&state)
        };
        let idle = plan.frames.iter().filter(|frame| frame.is_idle()).count();
        self.cases.iter().map(case).sum::<f32>() + BANKED * idle as f32 / self.bot.ticks as f32
    }

    fn outcome(&self, end: &State) -> f32 {
        let config = &self.bot.sim.config;
        let before = &self.state.players;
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
        let edge = |viewer: &Player, other: &Player| {
            if self.bot.sees(viewer, center(other, config)) {
                1.0 - off_centre(viewer, center(other, config), config)
            } else {
                0.0
            }
        };
        let position = EDGE * (edge(own, enemy) - edge(enemy, own));
        let closed = (self.distance)(self.bot.own.pos.into()) - (self.distance)(own.pos.into());
        fight + position + self.impatience * closed
    }
}

/// How far `point` is from the centre of a player's view, 1 being right behind it.
fn off_centre(viewer: &Player, point: Vector, config: &Config) -> f32 {
    let offset = point - eye(viewer, config);
    let angle = wrap(facing(offset).0 - viewer.yaw);
    angle.abs() as f32 / 18000.0
}

/// What the target may do and how likely that is, by its habits: what the bot would do
/// in its place, if it stood, came closer, dodged, or got away.
fn guesses(bot: &Bot, target: &Target, habits: Habits) -> Vec<(f32, Plan)> {
    // Which way it is going to dodge is anyone's guess.
    let side = if state_hash(&bot.state.slice_index.to_be_bytes()) & 1 == 0 {
        1
    } else {
        -1
    };
    let enemy = Bot::new(bot.sim, bot.state, target.index, side);
    let itself = enemy.target_at(bot.index);
    let own = itself.player;
    if let Some(plan) = enemy.flee(own) {
        return vec![(1.0, plan)];
    }
    let habit = |habit: u8| UNKNOWN + f32::from(habit) / 255.0;
    let [still, comes, dodges] = [habits.still, habits.rushes, habits.dodges].map(habit);
    let retreats = f32::from(habits.retreats) / 255.0;
    let sum = still + comes + dodges + retreats;
    let path = enemy.way_to(own);
    let move_by = |style: Style| {
        if itself.is_hidden {
            enemy.approach(own, &path, style)
        } else {
            enemy.fight(&itself, style)
        }
    };
    let mut guesses = vec![
        (still / sum, move_by(Style::Camper)),
        (comes / sum, move_by(Style::Rusher)),
        (
            dodges / sum,
            move_by(if itself.is_hidden {
                Style::Peeker
            } else {
                Style::Strafer
            }),
        ),
    ];
    if retreats > 0.0
        && let [Some(cover), _] = places(&enemy, own)
    {
        guesses.push((retreats / sum, go(&enemy, own, cover)));
    }
    // Not worth the time.
    guesses.retain(|(chance, _)| *chance > LEAST_CHANCE);
    guesses
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{CONFIG, OFFICE};
    use crate::{Sim, SimError};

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

    /// Plans for player 0, and returns its new memory.
    fn plan_for(sim: &Sim, state: &State, memory: &[u8]) -> (Plan, Memory) {
        let (plan, memory) = plan(&Bot::new(sim, state, 0, 1), memory);
        (plan, Memory::decode(&memory).unwrap())
    }

    #[test]
    fn a_tactic_that_failed_is_not_repeated_at_once() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let mut memory = plan_for(&sim, &state, &[]).1;
        let mut tactics = vec![memory.last.unwrap().tactic];
        for slice in 1..12 {
            // Every slice costs it a third of its health, whatever it does.
            state.slice_index = slice;
            state.players[0].health = [100, 67, 34][slice as usize % 3];
            memory.records[0].health = 100;
            let failed = tactics[tactics.len() - 1];
            memory = plan_for(&sim, &state, &memory.encode()).1;
            let tactic = memory.last.unwrap().tactic;
            if state.players[0].health < 100 {
                assert_eq!(memory.records[1].failed, Some(failed));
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
        let mut memory = plan_for(&sim, &state, &[]).1;
        let mut habits_after = |moves: [f32; 6]| {
            for x in moves {
                state.slice_index += 1;
                state.players[1].pos[0] += x;
                memory = plan_for(&sim, &state, &memory.encode()).1;
            }
            memory.records[1].habits
        };
        let habits = habits_after([0.0; 6]);
        assert!(habits.still > 200 && habits.rushes == 0, "{habits:?}");
        let habits = habits_after([-3.0, -3.0, -3.0, 0.0, 0.0, 0.0]);
        assert!(habits.rushes > 40 && habits.rushes < 200, "{habits:?}");
        let habits = habits_after([5.0; 6]);
        assert!(habits.retreats > 200 && habits.still < 80, "{habits:?}");
    }

    #[test]
    fn whoever_dies_is_told_from_one_who_walks_away() {
        let sim = sim();
        let mut state = duel(&sim, false);
        let memory = plan_for(&sim, &state, &[]).1;
        let tactic = memory.last.unwrap().tactic;
        state.slice_index = 1;
        // Both died at once and scored.
        let spawns = State::decode(&sim.initial_state(4, 0).unwrap()).unwrap();
        for (player, spawn) in state.players.iter_mut().zip(&spawns.players[2..]) {
            *player = *spawn;
            player.frags = 1;
        }
        let memory = plan_for(&sim, &state, &memory.encode()).1;
        let score = memory.records[1].scores[1][tactic as usize];
        // 100 for the frag and half of the enemy's life, for its own and 50 more.
        assert_eq!((score.value, score.tries), (0, 1));
        assert_eq!(memory.records[1].habits, Habits::default());

        // A walk that ends elsewhere is a retreat, and brought nothing.
        let mut state = duel(&sim, false);
        let memory = plan_for(&sim, &state, &[]).1;
        state.slice_index = 1;
        state.players[1].pos[0] += 5.0;
        let memory = plan_for(&sim, &state, &memory.encode()).1;
        assert!(memory.records[1].habits.retreats > 0);
        assert_eq!(memory.records[1].scores[1][tactic as usize].value, 0);
    }

    #[test]
    fn the_situation_decides_what_it_can_do() {
        let sim = sim();
        let tactics = |state: &State| {
            let bot = Bot::new(&sim, state, 0, 1);
            let options = options(&bot, &bot.target().unwrap());
            options
                .iter()
                .map(|(tactic, _)| *tactic)
                .collect::<Vec<_>>()
        };
        let in_sight = tactics(&duel(&sim, false));
        assert!(in_sight.contains(&Tactic::Dodge) && in_sight.contains(&Tactic::FallBack));
        assert!(!in_sight.contains(&Tactic::Throw) && !in_sight.contains(&Tactic::Gather));
        let hidden = tactics(&duel(&sim, true));
        for tactic in [Tactic::Peek, Tactic::Throw, Tactic::Gather] {
            assert!(hidden.contains(&tactic), "{tactic:?} not in {hidden:?}");
        }
        assert!(!hidden.contains(&Tactic::Dodge) && !hidden.contains(&Tactic::FallBack));
        // Every tactic is a valid plan, not only the one it picks.
        for state in [duel(&sim, false), duel(&sim, true)] {
            let bot = Bot::new(&sim, &state, 0, 1);
            for (tactic, plan) in options(&bot, &bot.target().unwrap()) {
                let valid = sim.validate_plan(&state.encode(), 0, &plan.encode());
                assert_eq!(valid, Ok::<(), SimError>(()), "{tactic:?}");
            }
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
        let enemy = bot.target().unwrap().player;
        let [cover, _] = places(&bot, enemy);
        assert!(bot.is_seen_at(bot.own.pos.into(), enemy));
        assert!(!bot.is_seen_at(cover.unwrap(), enemy));
    }
}
