//! Plays bots against each other and prints how the fights go. Run it with
//! `just selfplay`, for instance `just selfplay map=office01 matches=4 move_speed=7`.
//!
//! - `map=<name>`: one map instead of all in turn.
//! - `matches=<n>`: matches for each pair of styles and for each number of players.
//! - `slices=<n>`: slices of each match.
//! - `<constant>=<value>`: overrides a constant of the game.
//!
//! The constants are those of the game: they are read from the `constants` of
//! `FpsGame.Sim` in `server/config/config.exs`, not from the fixture of the tests.
//! The same arguments always print the same numbers, but for the times.

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::error::Error;
use std::ops::AddAssign;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use common::{MAPS, Tick, decode_trace, distance};
use fps_sim::bot::{self, Style};
use fps_sim::rng::Rng;
use fps_sim::state::{Player, State};
use fps_sim::trace::EventKind;
use fps_sim::{BotPlan, Sim};
use serde_json::{Map, Value};

const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../server/config/config.exs");
const STYLES: usize = Style::ALL.len();
/// Upper ends of the distance bands in metres. The last band has none.
const BANDS: [f32; 5] = [5.0, 10.0, 15.0, 20.0, 30.0];
const MOST_PLAYERS: usize = 6;
/// Of every map.
const SPAWNS: usize = 8;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The constants of the game, from the source of its config. Each is a line of its
/// own there, `key: number,`.
fn game_constants() -> Result<Map<String, Value>> {
    let source = fs::read_to_string(CONFIG)?;
    let constants = source
        .split_once("config :fps_game, FpsGame.Sim,")
        .and_then(|(_, rest)| rest.split_once("constants: ["))
        .and_then(|(_, rest)| rest.split_once("\n  ]"))
        .ok_or("no constants of FpsGame.Sim in config.exs")?
        .0;
    constants
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (key, value) = line.split_once(": ").ok_or(line)?;
            let value = value.trim_end_matches(',').replace('_', "");
            Ok((key.to_owned(), serde_json::from_str(&value)?))
        })
        .collect()
}

struct Options {
    maps: Vec<String>,
    matches: usize,
    slices: usize,
    constants: Map<String, Value>,
}

fn options() -> Result<Options> {
    let mut options = Options {
        maps: MAPS.map(str::to_owned).to_vec(),
        matches: 10,
        slices: 80,
        constants: game_constants()?,
    };
    for argument in env::args().skip(1) {
        let (key, value) = argument
            .split_once('=')
            .ok_or_else(|| format!("{argument}: expected key=value"))?;
        match key {
            "map" if MAPS.contains(&value) => options.maps = vec![value.to_owned()],
            "map" => return Err(format!("{value}: no such map, but {MAPS:?}").into()),
            "matches" => options.matches = value.parse()?,
            "slices" => options.slices = value.parse()?,
            _ => {
                let constant = options.constants.get_mut(key);
                let constant = constant.ok_or_else(|| format!("{key}: no such constant"))?;
                // Whole numbers have to stay whole.
                *constant = if constant.is_u64() {
                    value.parse::<u64>()?.into()
                } else {
                    value.parse::<f64>()?.into()
                };
                println!("{key} = {value}");
            }
        }
    }
    Ok(options)
}

/// A match to play, by the style of each player.
struct Match {
    styles: Vec<Style>,
    seed: u64,
}

/// How often something was the case.
#[derive(Clone, Copy, Debug, Default)]
struct Share {
    of: u64,
    count: u64,
}

impl Share {
    fn note(&mut self, is_so: bool) {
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
struct Stats {
    kills: u64,
    hits_by_distance: [Share; BANDS.len() + 1],
    hits_by_moving: [Share; 2],
    /// Shots at the chest and at the head, of all.
    shots_at: [Share; 2],
    target_died_first: Share,
    mutual_kills: Share,
    kills_of_unhurt: Share,
    throws: u64,
    blast_hits: u64,
    blast_kills: u64,
    blast_self_hits: u64,
    blast_suicides: u64,
    burst_ticks: [Share; STYLES],
    /// Plans of each style for a slice at whose beginning it saw no other player.
    saw_nobody: [Share; STYLES],
    /// Plans of each style, and the time they took.
    planning: [(u32, Duration); STYLES],
}

impl Stats {
    fn add(&mut self, other: &Stats) {
        self.kills += other.kills;
        self.throws += other.throws;
        self.blast_hits += other.blast_hits;
        self.blast_kills += other.blast_kills;
        self.blast_self_hits += other.blast_self_hits;
        self.blast_suicides += other.blast_suicides;
        for (share, other) in self.shots_at.iter_mut().zip(other.shots_at) {
            *share += other;
        }
        self.target_died_first += other.target_died_first;
        self.mutual_kills += other.mutual_kills;
        self.kills_of_unhurt += other.kills_of_unhurt;
        for (share, other) in self.hits_by_distance.iter_mut().zip(other.hits_by_distance) {
            *share += other;
        }
        for (share, other) in self.hits_by_moving.iter_mut().zip(other.hits_by_moving) {
            *share += other;
        }
        for (share, other) in self.burst_ticks.iter_mut().zip(other.burst_ticks) {
            *share += other;
        }
        for (share, other) in self.saw_nobody.iter_mut().zip(other.saw_nobody) {
            *share += other;
        }
        for ((count, time), other) in self.planning.iter_mut().zip(other.planning) {
            *count += other.0;
            *time += other.1;
        }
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
fn target_of(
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
struct Scorer {
    full_health: u32,
    stats: Stats,
    in_flight: BTreeMap<u32, Shot>,
}

impl Scorer {
    fn finish(&mut self, shot: &Shot, is_hit: bool) {
        self.stats.hits_by_distance[shot.band].note(is_hit);
        self.stats.hits_by_moving[usize::from(shot.is_moving)].note(is_hit);
        self.stats.target_died_first.note(shot.target_died);
    }

    fn slice(&mut self, before: &[Player], styles: &[Style], ticks: &[Tick]) {
        let mut positions: Vec<_> = before.iter().map(|player| player.pos).collect();
        let mut alive = vec![true; before.len()];
        let mut kills = Vec::new();
        for tick in ticks {
            for (index, style) in styles.iter().enumerate() {
                if alive[index] {
                    self.stats.burst_ticks[*style as usize].note(tick.players[index].burst);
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
                        for (index, share) in self.stats.shots_at.iter_mut().enumerate() {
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
                        self.stats.blast_hits += u64::from(!is_self);
                        self.stats.blast_self_hits += u64::from(is_self);
                        self.stats.blast_kills += u64::from(killed && !is_self);
                        self.stats.blast_suicides += u64::from(killed && is_self);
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
        self.stats.kills += kills.len() as u64;
        for (killer, victim) in &kills {
            let is_mutual = kills.contains(&(*victim, *killer));
            self.stats.mutual_kills.note(is_mutual);
            let was_unhurt = before[*victim].health == self.full_health;
            self.stats.kills_of_unhurt.note(was_unhurt);
        }
    }
}

/// The beginning of a match, with the players at spawn points that follow from the
/// seed. Bots do not know the seed, so from the same places they would play much the
/// same match every time.
fn start(sim: &Sim, count: usize, seed: u64) -> State {
    let state = sim
        .initial_state(SPAWNS as u32, seed)
        .expect("every map has as many");
    let mut state = State::decode(&state).expect("made by the core");
    let mut random = Rng(seed);
    for index in 0..count {
        let left = (SPAWNS - index) as f32;
        let other = index + (random.unit() * left) as usize;
        state.players.swap(index, other);
    }
    state.players.truncate(count);
    state
}

/// Plays a match. Returns the frags of each player.
fn play(sim: &Sim, game: &Match, slices: usize, full_health: u32) -> (Vec<i32>, Stats) {
    let count = game.styles.len();
    let mut scorer = Scorer {
        full_health,
        stats: Stats::default(),
        in_flight: BTreeMap::new(),
    };
    let mut memories = vec![Vec::new(); count];
    let mut before = start(sim, count, game.seed);
    let mut state = before.encode();
    for _ in 0..slices {
        let mut plans = Vec::new();
        for (index, style) in game.styles.iter().enumerate() {
            let seen = bot::view(sim, &before, index).players;
            let mut others = seen.iter().enumerate().filter(|(other, _)| *other != index);
            let sees_anyone = others.any(|(_, player)| player.is_alive());
            scorer.stats.saw_nobody[*style as usize].note(!sees_anyone);
            let start = Instant::now();
            let BotPlan { plan, memory } = sim
                .bot_plan(&state, index as u32, *style, &memories[index])
                .expect("bots always have a plan");
            let (planned, time) = &mut scorer.stats.planning[*style as usize];
            *planned += 1;
            *time += start.elapsed();
            let frames = common::decode_plan(&plan).frames;
            let throws = frames.iter().filter(|frame| frame.throw).count();
            scorer.stats.throws += throws as u64;
            memories[index] = memory;
            plans.extend(plan);
        }
        let resolved = sim
            .resolve(&state, &plans)
            .expect("the plans of bots are valid");
        scorer.slice(
            &before.players,
            &game.styles,
            &decode_trace(&resolved.trace),
        );
        state = resolved.state;
        before = State::decode(&state).expect("made by the core");
    }
    let frags = before.players.iter().map(|player| player.frags).collect();
    (frags, scorer.stats)
}

/// Plays all matches, several at a time. The results are in their order.
fn play_all(
    config: &Map<String, Value>,
    map: &str,
    games: &[Match],
    slices: usize,
) -> Result<Vec<(Vec<i32>, Stats)>> {
    let json = serde_json::to_vec(config)?;
    let new_sim = || Sim::new(&json, common::map(map)).map_err(|error| format!("{map}: {error:?}"));
    new_sim()?;
    let full_health = config["player_health"].as_u64().ok_or("no health")? as u32;
    let next = AtomicUsize::new(0);
    let worker = || {
        let sim = new_sim().expect("it worked before");
        let mut results = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(game) = games.get(index) else {
                return results;
            };
            results.push((index, play(&sim, game, slices, full_health)));
        }
    };
    let mut results: Vec<_> = thread::scope(|scope| {
        let threads = thread::available_parallelism().map_or(1, usize::from);
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(worker)).collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("no match panics"))
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);
    Ok(results.into_iter().map(|(_, result)| result).collect())
}

fn name(style: Style) -> String {
    format!("{style:?}").to_lowercase()
}

/// Every pair of styles, each match with the sides of the one before swapped.
fn duels(matches: usize) -> Vec<Match> {
    let mut games = Vec::new();
    for (index, a) in Style::ALL.into_iter().enumerate() {
        for b in &Style::ALL[index + 1..] {
            for number in 0..matches {
                let mut styles = vec![a, *b];
                if number % 2 == 1 {
                    styles.reverse();
                }
                games.push(Match {
                    styles,
                    seed: number as u64 / 2,
                });
            }
        }
    }
    games
}

/// Matches of two to six players, each with other styles.
fn mixed(matches: usize) -> Vec<Match> {
    let game = |count: usize, number: usize| Match {
        styles: (0..count)
            .map(|index| Style::ALL[(index + number) % STYLES])
            .collect(),
        seed: 1000 + number as u64,
    };
    (2..=MOST_PLAYERS)
        .flat_map(|count| (0..matches).map(move |number| game(count, number)))
        .collect()
}

fn print_duels(games: &[Match], results: &[(Vec<i32>, Stats)], matches: usize) {
    let mut frags = [[0; STYLES]; STYLES];
    for (game, (scores, _)) in games.iter().zip(results) {
        let [a, b] = [game.styles[0], game.styles[1]].map(|style| style as usize);
        frags[a][b] += scores[0];
        frags[b][a] += scores[1];
    }
    println!("\nDuels, {matches} matches each: frags of the row against those of the column");
    print!("{:>10}", "");
    for style in Style::ALL {
        print!("{:>12}", name(style));
    }
    println!("{:>14}", "all");
    for (row, style) in Style::ALL.into_iter().enumerate() {
        print!("{:>10}", name(style));
        for column in 0..STYLES {
            if row == column {
                print!("{:>12}", "-");
            } else {
                let score = format!("{}:{}", frags[row][column], frags[column][row]);
                print!("{score:>12}");
            }
        }
        let own: i32 = frags[row].iter().sum();
        let others: i32 = frags.iter().map(|frags| frags[row]).sum();
        println!("{:>14}", format!("{own}:{others}"));
    }
}

fn print_mixed(games: &[Match], results: &[(Vec<i32>, Stats)], matches: usize) {
    let mut frags = [(0, 0); STYLES];
    for (game, (scores, _)) in games.iter().zip(results) {
        for (style, score) in game.styles.iter().zip(scores) {
            let (sum, count) = &mut frags[*style as usize];
            *sum += score;
            *count += 1;
        }
    }
    println!("\nMixed matches, {matches} each of 2 to 6 players: frags per match");
    for (style, (sum, count)) in Style::ALL.into_iter().zip(frags) {
        let mean = f64::from(sum) / f64::from(count.max(1));
        println!("{:>10} {mean:6.1}", name(style));
    }
}

fn print_totals<'a>(played: impl Iterator<Item = (&'a Match, &'a Stats)>) {
    let mut total = Stats::default();
    let mut kills = [(0, 0); MOST_PLAYERS + 1];
    for (game, stats) in played {
        total.add(stats);
        let (sum, matches) = &mut kills[game.styles.len()];
        *sum += stats.kills;
        *matches += 1;
    }
    println!("\nTotals of the duels and the mixed matches");
    for (count, (sum, matches)) in kills.iter().enumerate().filter(|(_, kills)| kills.1 > 0) {
        let mean = *sum as f64 / f64::from(*matches);
        println!("  kills per match of {count} players: {mean:.1}  ({matches} matches)");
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
        for (style, share) in Style::ALL.into_iter().zip(shares) {
            line(&format!("  {}", name(style)), share);
        }
    }
    println!("  time per plan, with a match on every core:");
    for (style, (count, time)) in Style::ALL.into_iter().zip(total.planning) {
        let mean = time.as_secs_f64() * 1e3 / f64::from(count.max(1));
        println!("    {:>10} {mean:.2} ms", name(style));
    }
}

fn main() -> Result<()> {
    let Options {
        maps,
        matches,
        slices,
        constants,
    } = options()?;
    let start = Instant::now();
    for map in &maps {
        println!("\n=== {map}: matches of {slices} slices");
        let (duels, mixed) = (duels(matches), mixed(matches));
        let duel_results = play_all(&constants, map, &duels, slices)?;
        let mixed_results = play_all(&constants, map, &mixed, slices)?;
        print_duels(&duels, &duel_results, matches);
        print_mixed(&mixed, &mixed_results, matches);
        let games = duels.iter().chain(&mixed);
        let stats = duel_results.iter().chain(&mixed_results);
        print_totals(games.zip(stats.map(|(_, stats)| stats)));
    }
    println!("\nPlayed in {:.0} s", start.elapsed().as_secs_f64());
    Ok(())
}
