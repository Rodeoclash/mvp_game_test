//! Plays recorded matches again and prints how the people and the bots in them play,
//! and how far each style of bot is from people. Run it with `just demostats`, for
//! instance `just demostats demos predict=all`. Paths are those of the repository.
//!
//! - `<path>`: a demo, or a directory of which it takes every `.json` file.
//! - `map=<name>`: only the matches on this map.
//! - `predict=<style>,<style>` or `predict=all`: also has bots of these styles plan every
//!   slice of every person, and scores how alike the plans are.
//! - `skill=<name>`: how well the bots of the style `human` predict.
//! - `people=<style>`: takes the bots of this style for people, to try the comparison
//!   before there are demos of people.
//!
//! A demo that does not give the hashes it was recorded with is named and left out, with
//! the build that recorded it, as far as that is known.

#[path = "../tests/common/mod.rs"]
mod common;
mod measure;

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

use common::{MAPS, Plan};
use fps_sim::Sim;
use fps_sim::bot::Style;
use fps_sim::map::Map as Level;
use fps_sim::skill::Skill;
use measure::demo::{Demo, Replayed};
use measure::habits::{self, Floor, Habits};
use measure::predict::{self, Intent, Score};
use measure::{Measured, Observer, Rules, Who, fights, name, new_sim, style_named};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Options {
    paths: Vec<PathBuf>,
    map: Option<String>,
    predict: Vec<Style>,
    skill: Skill,
    people: Option<Style>,
}

fn options() -> Result<Options> {
    let mut options = Options {
        paths: Vec::new(),
        map: None,
        predict: Vec::new(),
        skill: measure::skill_named("average")?.1,
        people: None,
    };
    for argument in env::args().skip(1) {
        match argument.split_once('=') {
            Some(("map", value)) if MAPS.contains(&value) => options.map = Some(value.to_owned()),
            Some(("map", value)) => {
                return Err(format!("{value}: no such map, but {MAPS:?}").into());
            }
            Some(("predict", "all")) => options.predict = Style::ALL.to_vec(),
            Some(("predict", value)) => {
                let styles: std::result::Result<_, _> = value.split(',').map(style_named).collect();
                options.predict = styles?;
            }
            Some(("skill", value)) => options.skill = measure::skill_named(value)?.1,
            Some(("people", value)) => options.people = Some(style_named(value)?),
            _ => options.paths.extend(files(Path::new(&argument))?),
        }
    }
    if options.paths.is_empty() {
        return Err("no demos: name a file or a directory with some".into());
    }
    Ok(options)
}

/// The demos at `path`.
fn files(path: &Path) -> Result<Vec<PathBuf>> {
    let failed = |error| format!("{}: {error}", path.display());
    if !fs::metadata(path).map_err(failed)?.is_dir() {
        return Ok(vec![path.to_owned()]);
    }
    let entries: std::io::Result<Vec<_>> = fs::read_dir(path)
        .map_err(failed)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect();
    let mut files = entries?;
    files.retain(|file| {
        file.extension()
            .is_some_and(|extension| extension == "json")
    });
    files.sort();
    Ok(files)
}

/// What there is to tell of one demo.
struct Told {
    build: String,
    map: String,
    scale: f32,
    slices: usize,
    /// Slices that people were not there for.
    away: usize,
    measured: Measured,
    /// Of the empty plan, then of each style that predicts.
    scores: Vec<Score>,
}

/// Plays a demo again. `None` if it is of another map than wanted.
fn tell(path: &Path, options: &Options) -> std::result::Result<Option<Told>, String> {
    let demo = Demo::read(path)?;
    if options.map.as_ref().is_some_and(|map| *map != demo.map) {
        return Ok(None);
    }
    let told = play_again(&demo, options);
    told.map(Some).map_err(|problem| demo.left_out(&problem))
}

fn play_again(demo: &Demo, options: &Options) -> std::result::Result<Told, String> {
    let mut seats = demo.seats()?;
    for who in &mut seats {
        if options.people.is_some_and(|style| *who == Who::Bot(style)) {
            *who = Who::Person;
        }
    }
    let sim = new_sim(&demo.config, &demo.map)?;
    let rules = Rules::of(&demo.config)?;
    let mut observer = Observer::new(&sim, rules, &seats);
    let mut predictor = Predictor::new(&sim, rules, options, &seats);
    let mut away = 0;
    demo.replay(&sim, &seats, |slice| {
        observer.slice(slice.before, slice.plans, slice.ticks, slice.away);
        predictor.slice(&slice);
        away += slice.away.iter().filter(|away| **away).count();
    })?;
    Ok(Told {
        build: demo.build().to_owned(),
        map: demo.map.clone(),
        scale: rules.arena_scale,
        slices: demo.slices.len(),
        away,
        measured: observer.finish(),
        scores: predictor.scores,
    })
}

/// Bots in the place of the people of one match.
struct Predictor<'a> {
    sim: &'a Sim,
    rules: Rules,
    options: &'a Options,
    /// The slot of each person, with the memory of each style there.
    people: Vec<(usize, Vec<Vec<u8>>)>,
    scores: Vec<Score>,
}

impl<'a> Predictor<'a> {
    fn new(sim: &'a Sim, rules: Rules, options: &'a Options, seats: &[Who]) -> Predictor<'a> {
        let styles = options.predict.len();
        let people = seats.iter().enumerate();
        let people = people.filter(|(_, who)| styles > 0 && **who == Who::Person);
        Predictor {
            sim,
            rules,
            options,
            people: people
                .map(|(slot, _)| (slot, vec![Vec::new(); styles]))
                .collect(),
            scores: vec![Score::default(); 1 + styles],
        }
    }

    fn slice(&mut self, slice: &Replayed) {
        let sim = self.sim;
        for (slot, memories) in &mut self.people {
            let slot = *slot;
            let intent = |encoded: &[u8], plan: &Plan| {
                Intent::of(sim, slice.state, slice.before, slot, encoded, plan)
            };
            let person = intent(&slice.encoded[slot], &slice.plans[slot]);
            let note = |score: &mut Score, bot: Intent| {
                if !slice.away[slot] {
                    score.note(predict::compare(&person, &bot, self.rules));
                }
            };
            let (nothing, scores) = self.scores.split_first_mut().expect("it has one");
            let empty = common::idle();
            note(nothing, intent(&empty.encode(), &empty));
            let styles = self.options.predict.iter().zip(memories).zip(scores);
            for ((style, memory), score) in styles {
                let skill = &self.options.skill;
                let bot = sim
                    .bot_plan_with(
                        slice.state,
                        slice.last_trace,
                        slot as u32,
                        *style,
                        skill,
                        memory,
                    )
                    .expect("bots always have a plan");
                note(score, intent(&bot.plan, &common::decode_plan(&bot.plan)));
                *memory = bot.memory;
            }
        }
    }
}

fn print_scores<'a>(told: impl Iterator<Item = &'a Told>, styles: &[Style]) {
    let mut sums = vec![Score::default(); 1 + styles.len()];
    for told in told {
        for (sum, score) in sums.iter_mut().zip(&told.scores) {
            sum.add(score);
        }
    }
    if sums[0].mean().is_none() {
        println!("\nNo slices of people to predict");
        return;
    }
    let names = ["(empty plan)".to_owned()].into_iter();
    let names = names.chain(styles.iter().copied().map(name));
    predict::print(&names.zip(sums).collect::<Vec<_>>());
}

/// Prints what there is to tell of the matches on one map. Returns how far each style is
/// from people.
fn print_map(map: &str, told: &[&Told], options: &Options) -> Result<BTreeMap<String, f64>> {
    let slices: usize = told.iter().map(|told| told.slices).sum();
    println!("\n=== {map}: {} matches, {slices} slices", told.len());
    let away: usize = told.iter().map(|told| told.away).sum();
    if away > 0 {
        println!("  without {away} slices of people who were not there");
    }
    let matches = told.iter().map(|told| &told.measured);
    fights::print(matches.map(|measured| (measured.habits.len(), &measured.fights)));

    let seats = told.iter().flat_map(|told| &told.measured.habits);
    let columns = habits::by_who(seats.clone());
    habits::print(&columns);
    let is_person = |who: &Who| *who == Who::Person;
    let people: Vec<&Habits> = seats
        .filter(|(who, habits)| is_person(who) && habits.slices() > 0)
        .map(|(_, habits)| habits)
        .collect();
    let bots = &columns[usize::from(!people.is_empty())..];
    let overall = if people.is_empty() || bots.is_empty() {
        println!("\nNo distances: they need people and bots on the same map");
        BTreeMap::new()
    } else {
        habits::print_apart(&people, bots)
    };

    let level = Level::parse(common::map(map), told[0].scale);
    let floor = Floor::of(&level.map_err(|error| format!("{error:?}"))?);
    for (name, habits) in &columns {
        floor.print(name, habits);
    }
    if !options.predict.is_empty() {
        print_scores(told.iter().copied(), &options.predict);
    }
    Ok(overall)
}

fn main() -> Result<()> {
    let options = options()?;
    let results = measure::parallel(&options.paths, || (), |(), path| tell(path, &options));
    let mut told = Vec::new();
    let mut left_out = 0;
    for (path, result) in options.paths.iter().zip(results) {
        match result {
            Ok(one) => told.extend(one),
            Err(problem) => {
                println!("left out {}: {problem}", path.display());
                left_out += 1;
            }
        }
    }
    let slices: usize = told.iter().map(|told| told.slices).sum();
    println!(
        "{} demos replayed, {left_out} left out: all {slices} hashes match",
        told.len()
    );
    if told.is_empty() {
        return Err("no demo to tell about".into());
    }
    let mut builds: BTreeMap<&str, usize> = BTreeMap::new();
    for one in &told {
        *builds.entry(&one.build).or_default() += 1;
    }
    println!("Recorded by build:");
    for (build, demos) in builds {
        println!("  {build}: {demos} demos");
    }

    let mut overall = Vec::new();
    for map in MAPS {
        let on_map: Vec<&Told> = told.iter().filter(|told| told.map == map).collect();
        if !on_map.is_empty() {
            overall.push((map, print_map(map, &on_map, &options)?));
        }
    }
    if overall.len() > 1 {
        println!("\n=== All maps");
        print_overall(&overall);
        if !options.predict.is_empty() {
            print_scores(told.iter(), &options.predict);
        }
    }
    Ok(())
}

/// Prints the overall distances by map, and their mean for the styles that have one on
/// each map where any has.
fn print_overall(maps: &[(&str, BTreeMap<String, f64>)]) {
    let mut maps = maps.to_vec();
    maps.retain(|(_, distances)| !distances.is_empty());
    if maps.is_empty() {
        return;
    }
    println!("\nOverall distance from people");
    print!("  {:<16}", "");
    for (map, _) in &maps {
        print!("{map:>12}");
    }
    println!("{:>12}", "mean");
    for style in Style::ALL.map(name) {
        let distances: Vec<_> = maps.iter().map(|(_, all)| all.get(&style)).collect();
        if distances.iter().all(Option::is_none) {
            continue;
        }
        let mean: Option<f64> = distances.iter().copied().sum();
        let mean = mean.map(|sum| sum / maps.len() as f64);
        print!("  {style:<16}");
        for distance in distances.into_iter().chain([mean.as_ref()]) {
            print!(
                "{:>12}",
                distance.map_or("-".to_owned(), |it| format!("{it:.2}"))
            );
        }
        println!();
    }
}
