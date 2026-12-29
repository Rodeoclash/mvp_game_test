//! Plays bots against each other and prints how the fights go and how each style
//! plays. Run it with `just selfplay`, for instance
//! `just selfplay map=office01 matches=4 move_speed=7`.
//!
//! - `map=<name>`: one map instead of all in turn.
//! - `matches=<n>`: matches for each pair of styles and for each number of players.
//! - `slices=<n>`: slices of each match.
//! - `skill=<name>`: how well the bots of the style `human` play.
//! - `demos=<directory>`: also writes each match there as a demo, for `just demostats`.
//!   A demo has no place for a start of its own, so these matches begin like those of
//!   rooms, with player `i` at spawn `i`, and go differently than without the argument.
//! - `<constant>=<value>`: overrides a constant of the game.
//!
//! The constants are those of the game: they are read from the `constants` of
//! `FpsGame.Sim` in `server/config/config.exs`, not from the fixture of the tests.
//! The same arguments always print the same numbers, but for the times.

#[path = "../tests/common/mod.rs"]
mod common;
mod measure;

use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, fs};

use common::MAPS;
use fps_sim::bot::Style;
use fps_sim::map::Map as Level;
use fps_sim::skill::Skill;
use fps_sim::state::state_hash;
use measure::demo::Demo;
use measure::habits::{self, Floor, Habits};
use measure::play::{Match, Played, play};
use measure::{Constants, Rules, STYLES, fights, name, new_sim};

const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../server/config/config.exs");
const MOST_PLAYERS: usize = 6;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The constants of the game, from the source of its config. Each is a line of its
/// own there, `key: number,`.
fn game_constants() -> Result<Constants> {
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
    skill: &'static (&'static str, Skill),
    demos: Option<PathBuf>,
    constants: Constants,
}

fn options() -> Result<Options> {
    let mut options = Options {
        maps: MAPS.map(str::to_owned).to_vec(),
        matches: 10,
        slices: 80,
        skill: measure::skill_named("average")?,
        demos: None,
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
            "skill" => options.skill = measure::skill_named(value)?,
            "demos" => options.demos = Some(value.into()),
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

/// The ids of the demos of a run on one map, up to the number of the match. Another run
/// with the same arguments writes the same files.
fn id_of_run(options: &Options, map: &str) -> String {
    let Options {
        matches,
        slices,
        skill: (skill, _),
        constants,
        ..
    } = options;
    let constants = serde_json::to_string(constants).expect("a map with keys of text");
    let run = format!("{map} {matches} {slices} {skill} {constants}");
    let hash = state_hash(run.as_bytes());
    // In the form of the uuid of a room.
    let (high, low) = (hash >> 48, hash & 0xffff_ffff_ffff);
    format!("00000000-{high:04x}-4000-8000-{low:012x}")
}

/// Plays all matches, several at a time. The results are in their order.
fn play_all(options: &Options, map: &str, games: &[Match]) -> Result<Vec<Played>> {
    let rules = Rules::of(&options.constants)?;
    new_sim(&options.constants, map)?;
    let id = id_of_run(options, map);
    let numbered: Vec<_> = (1..).zip(games).collect();
    let played = measure::parallel(
        &numbered,
        || new_sim(&options.constants, map).expect("it worked before"),
        |sim, (number, game)| {
            let demo = options.demos.is_some().then(|| {
                let id = format!("{id}-{number}");
                Demo::of_bots(id, map, &options.constants, game.seed, &game.styles)
            });
            play(sim, game, options.slices, rules, &options.skill.1, demo)
        },
    );
    if let Some(directory) = &options.demos {
        fs::create_dir_all(directory)?;
        for demo in played.iter().filter_map(|played| played.demo.as_ref()) {
            demo.write(directory)?;
        }
        println!("{} demos in {}", played.len(), directory.display());
    }
    Ok(played)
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

fn print_duels(games: &[Match], results: &[Played], matches: usize) {
    let mut frags = [[0; STYLES]; STYLES];
    for (game, Played { frags: scores, .. }) in games.iter().zip(results) {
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

fn print_mixed(games: &[Match], results: &[Played], matches: usize) {
    let mut frags = [(0, 0); STYLES];
    for (game, Played { frags: scores, .. }) in games.iter().zip(results) {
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

/// Prints how long the bots of each style plan.
fn print_planning(played: &[Played]) {
    println!("  time per plan, with a match on every core:");
    for style in Style::ALL {
        let (mut count, mut time) = (0, Duration::ZERO);
        for played in played {
            let planning = played.planning[style as usize];
            count += planning.0;
            time += planning.1;
        }
        let mean = time.as_secs_f64() * 1e3 / f64::from(count.max(1));
        println!("    {:>10} {mean:.2} ms", name(style));
    }
}

fn main() -> Result<()> {
    let options = options()?;
    let Options {
        matches, slices, ..
    } = options;
    let start = Instant::now();
    for map in &options.maps {
        println!("\n=== {map}: matches of {slices} slices");
        let mut games = duels(matches);
        let count = games.len();
        games.extend(mixed(matches));
        let played = play_all(&options, map, &games)?;
        print_duels(&games[..count], &played[..count], matches);
        print_mixed(&games[count..], &played[count..], matches);

        println!("\nTotals of the duels and the mixed matches");
        let fights = played.iter().map(|played| &played.measured.fights);
        fights::print(games.iter().map(|game| game.styles.len()).zip(fights));
        print_planning(&played);

        let seats = played.iter().flat_map(|played| &played.measured.habits);
        habits::print(&habits::by_who(seats.clone()));
        let scale = Rules::of(&options.constants)?.arena_scale;
        let level = Level::parse(common::map(map), scale).map_err(|error| format!("{error:?}"))?;
        let all = Habits::sum(seats.map(|(_, habits)| habits));
        Floor::of(&level).print("bots", &all);
    }
    println!("\nPlayed in {:.0} s", start.elapsed().as_secs_f64());
    Ok(())
}
