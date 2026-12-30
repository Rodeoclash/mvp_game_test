//! What `just selfplay` and `just demostats` measure, on matches small enough to check
//! by hand, and the demos that both exchange.

mod common;
#[path = "../examples/measure/mod.rs"]
mod measure;

use std::path::PathBuf;
use std::{env, fs, process};

use common::{ARENA, FORWARD, IDLE, OFFICE, Plan, forward, idle};
use fps_sim::bot::Style;
use fps_sim::skill::Skill;
use measure::demo::{Demo, DemoPlayer, Kind, recorded};
use measure::habits::{Habit, Habits, apart, gap};
use measure::play::{Match, play};
use measure::predict::{Intent, Score, compare};
use measure::{Constants, Measured, Observer, Rules, Who, new_sim};

const FIXTURE: &[u8] = include_bytes!("../../server/priv/sim_fixtures/config.json");

fn constants() -> Constants {
    serde_json::from_slice(FIXTURE).unwrap()
}

fn rules() -> Rules {
    Rules::of(&constants()).unwrap()
}

/// The demo of a match on the arena, of one plan per player for each slice. The first
/// player is a person, the others are campers.
fn demo_of(slices: &[Vec<Plan>]) -> Demo {
    let styles = vec![Style::Camper; slices[0].len()];
    let mut demo = Demo::of_bots("made-up-1".to_owned(), ARENA, &constants(), 3, &styles);
    demo.players[0] = DemoPlayer {
        slot: 0,
        kind: Kind::Human,
        style: None,
    };
    let sim = common::sim();
    let mut state = sim.initial_state(styles.len() as u32, 3).unwrap();
    for plans in slices {
        let encoded: Vec<Vec<u8>> = plans.iter().map(Plan::encode).collect();
        let resolved = sim.resolve(&state, &encoded.concat()).unwrap();
        demo.slices.push(recorded(&encoded, resolved.hash));
        state = resolved.state;
    }
    demo
}

fn measured(demo: &Demo) -> Measured {
    let sim = new_sim(&demo.config, &demo.map).unwrap();
    let seats = demo.seats().unwrap();
    let mut observer = Observer::new(&sim, rules(), &seats);
    demo.replay(&sim, &seats, |slice| {
        observer.slice(slice.before, slice.plans, slice.ticks, slice.away);
    })
    .unwrap();
    observer.finish()
}

/// The habits of the person in a match with an idle camper.
fn habits_of(plans: Vec<Plan>) -> Habits {
    let slices: Vec<_> = plans.into_iter().map(|plan| vec![plan, idle()]).collect();
    let mut measured = measured(&demo_of(&slices));
    assert_eq!(measured.habits[0].0, Who::Person);
    measured.habits.swap_remove(0).1
}

#[test]
fn walks_turns_and_zones_are_measured_by_slice() {
    // Player 0 stands in the south-west corner and looks north along the wall.
    let habits = habits_of(vec![
        forward(60),
        idle().turn(9000, 0),
        idle().hold(FORWARD, 1).watch([-16.0, 1.6, -1.0], 1.25),
    ]);
    assert_eq!(habits.slices(), 3);
    assert_eq!(habits.samples(Habit::Walked), [7.0, 0.0, 0.0]);
    assert_eq!(habits.samples(Habit::Standing), [0.0, 1.0, 1.0]);
    assert_eq!(habits.samples(Habit::Turned), [0.0, 90.0, 0.0]);
    assert_eq!(habits.samples(Habit::Zone), [0.0, 0.0, 1.0]);
    assert_eq!(habits.samples(Habit::ZoneRadius).len(), 1);
    // From z = 9 to z = -1.
    assert_eq!(habits.samples(Habit::ZoneDistance), [10.0]);
    // The turn takes 15 ticks, which leaves 45 banked for the only frame after it.
    let burst = habits.samples(Habit::Burst);
    assert_eq!(burst[..2], [0.0, 0.0]);
    assert!((0.01..0.03).contains(&burst[2]), "{burst:?}");
}

#[test]
fn a_place_is_held_again_only_after_leaving_it() {
    let back = || {
        let back = common::BACK;
        idle().hold(back, 60)
    };
    let stand = || idle().turn(600, 0).turn(-600, 0);
    let habits = habits_of(vec![
        stand(),
        stand(),
        forward(60),
        // Somewhere new.
        stand(),
        back(),
        // Where it began.
        stand(),
        stand(),
    ]);
    assert_eq!(habits.samples(Habit::HeldAgain), [0.0, 1.0]);
}

#[test]
fn a_throw_is_measured_where_it_goes_off() {
    let lob = || idle().turn(0, 1500).throw();
    // The second comes too early, so there is no grenade to throw.
    let habits = habits_of(vec![lob(), lob(), idle().hold(FORWARD, 1)]);
    assert_eq!(habits.samples(Habit::Throw), [1.0, 0.0, 0.0]);
    let range = habits.samples(Habit::ThrowRange);
    assert_eq!(range.len(), 1);
    assert!((5.0..35.0).contains(&range[0]), "{range:?}");
}

#[test]
fn a_kill_counts_for_the_killer_and_the_victim() {
    // Player 2 stands 14 m in front of player 0 and looks the other way.
    let watch = || idle().watch([-16.0, 0.9, 2.0], 1.0);
    let slices = vec![vec![watch(), idle(), idle()]; 2];
    let measured = measured(&demo_of(&slices));
    assert_eq!(measured.fights.kills, 1);
    let [(_, killer), _, (_, victim)] = &measured.habits[..] else {
        panic!("three players");
    };
    assert_eq!(killer.samples(Habit::KillDistance), [14.0]);
    assert_eq!(killer.samples(Habit::UnseenKill), [1.0]);
    assert!(killer.samples(Habit::UnseenDeath).is_empty());
    assert_eq!(victim.samples(Habit::UnseenDeath), [1.0]);
    assert!(victim.samples(Habit::KillDistance).is_empty());
    assert_eq!(victim.samples(Habit::FightLength).len(), 1);
}

#[test]
fn slices_between_sightings_are_counted() {
    // Player 2 is in view of player 0 but for the time that it looks at the wall. It
    // turns back in the third slice, so only the second is without anybody.
    let plans = [idle().turn(9000, 0), idle(), idle().turn(-9000, 0), idle()];
    let slices: Vec<_> = plans.map(|plan| vec![plan, idle(), idle()]).into();
    let measured = measured(&demo_of(&slices));
    let habits = &measured.habits[0].1;
    let saw_nobody = habits.samples(Habit::SawNobody);
    assert_eq!(saw_nobody, [0.0, 1.0, 1.0, 0.0]);
    assert_eq!(habits.samples(Habit::Blind), [1.0]);
}

#[test]
fn people_who_have_gone_are_left_out() {
    let walk = || forward(10);
    let mut plans = vec![walk(), idle(), idle(), walk()];
    assert_eq!(habits_of(plans.clone()).slices(), 4);
    plans.extend(vec![idle(); 3]);
    let habits = habits_of(plans);
    assert_eq!(habits.slices(), 4);
    assert_eq!(habits.samples(Habit::Walked).len(), 4);
}

#[test]
fn the_gap_is_the_largest_difference_of_shares() {
    assert_eq!(gap(&[1.0, 2.0, 2.0], &[1.0, 2.0, 2.0]), 0.0);
    assert_eq!(gap(&[1.0, 2.0], &[3.0, 4.0, 5.0]), 1.0);
    // Of yes and no: a quarter against three quarters.
    let (few, many) = ([0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 1.0, 1.0]);
    assert_eq!(gap(&few, &many), 0.5);
    assert_eq!(gap(&many, &few), 0.5);
    // How often a value comes up does not matter, only its share.
    assert_eq!(gap(&[1.0, 2.0], &[1.0, 1.0, 2.0, 2.0]), 0.0);
}

#[test]
fn distances_need_samples_on_both_sides() {
    let habits = |radius: f32, count: usize| {
        let mut habits = Habits::default();
        for _ in 0..count {
            habits.push(Habit::ZoneRadius, radius);
        }
        habits
    };
    let radius = |a: &Habits, b: &Habits| apart(a, b, 3)[Habit::ZoneRadius as usize];
    assert_eq!(radius(&habits(1.0, 3), &habits(2.0, 4)), Some(1.0));
    // Less than the grain apart.
    assert_eq!(radius(&habits(1.0, 3), &habits(1.01, 4)), Some(0.0));
    assert_eq!(radius(&habits(1.0, 2), &habits(2.0, 4)), None);
}

#[test]
fn plans_are_compared_part_by_part() {
    let person = Intent {
        end: [0.0, 0.0, 0.0],
        stands: false,
        anchor: Some([0.0, 1.6, -10.0]),
        throws: false,
    };
    let same = compare(&person, &person, rules());
    // No throw in either plan says nothing.
    assert_eq!(same, [Some(1.0), Some(1.0), Some(1.0), None]);

    let other = Intent {
        // Half of the 7 m of a slice, and a quarter turn to the side.
        end: [3.5, 0.0, 0.0],
        stands: true,
        anchor: Some([10.0, 1.6, 0.0]),
        throws: true,
    };
    let parts = compare(&person, &other, rules());
    assert_eq!(parts, [Some(0.5), Some(0.0), Some(0.0), Some(0.0)]);
    let without_zone = Intent {
        anchor: None,
        ..person
    };
    assert_eq!(compare(&person, &without_zone, rules())[2], Some(0.0));
    // The direction counts, not how far away on it the anchor is.
    let farther = Intent {
        anchor: Some([0.0, 1.6, -20.0]),
        ..person
    };
    assert_eq!(compare(&person, &farther, rules())[2], Some(1.0));

    let mut score = Score::default();
    score.note(same);
    score.note(parts);
    assert_eq!(score.mean(), Some((1.0 + 0.125) / 2.0));
}

/// A directory of its own that is gone afterwards.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Directory {
        let path = env::temp_dir().join(format!("fps-{name}-{}", process::id()));
        fs::create_dir_all(&path).unwrap();
        Directory(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_demo_of_selfplay_replays_to_its_hashes() {
    let sim = common::sim_on(OFFICE);
    let styles = vec![Style::Rusher, Style::Sieger, Style::Adaptive];
    // Above 2^53, where a JSON number would lose bits.
    let seed = 0xfedc_ba98_7654_3211;
    let demo = Demo::of_bots("selfplay-1".to_owned(), OFFICE, &constants(), seed, &styles);
    let game = Match { styles, seed };
    let played = play(&sim, &game, 12, rules(), &Skill::AVERAGE, Some(demo));
    let written = played.demo.unwrap();
    let directory = Directory::new("demo");
    written.write(&directory.0).unwrap();

    let read = Demo::read(&directory.0.join("selfplay-1.json")).unwrap();
    assert_eq!(read, written);
    assert_eq!(read.slices.len(), 12);
    let again = measured(&read);
    for ((who, own), (other, recorded)) in played.measured.habits.iter().zip(&again.habits) {
        assert_eq!(who, other);
        for habit in Habit::ALL {
            assert_eq!(own.samples(habit), recorded.samples(habit), "{habit:?}");
        }
    }
}

#[test]
fn demos_of_both_versions_are_read() {
    let demo = demo_of(&[vec![idle(), idle()]]);
    let directory = Directory::new("versions");
    let read = |json: &serde_json::Value| {
        let path = directory.0.join("demo.json");
        fs::write(&path, json.to_string()).unwrap();
        Demo::read(&path)
    };
    let mut json = serde_json::to_value(&demo).unwrap();
    assert_eq!(
        (&json["version"], &json["build"]),
        (&2.into(), &"selfplay".into())
    );
    assert_eq!(read(&json).unwrap(), demo);
    // As rooms wrote them at first.
    json["version"] = 1.into();
    for key in ["build", "state_version"] {
        json.as_object_mut().unwrap().remove(key).unwrap();
    }
    let first = read(&json).unwrap();
    assert_eq!((first.build(), first.state_version), ("unknown", None));
    assert_eq!(first.slices, demo.slices);
    json["version"] = 3.into();
    assert!(read(&json).is_err());
}

#[test]
fn a_demo_that_is_left_out_names_the_build_that_replays_it() {
    let mut demo = demo_of(&[vec![idle(), idle()]]);
    let text = demo.left_out("slice 3: another hash than recorded");
    assert!(text.starts_with("slice 3: another hash than recorded;"));
    assert!(
        text.contains("selfplay") && !text.contains("checkout"),
        "{text}"
    );
    // The versions are only worth a word if they have changed.
    assert!(!text.contains("ABI") && !text.contains("state version"));

    let commit = "0123456789abcdef0123456789abcdef01234567";
    demo.build = Some(commit.to_owned());
    demo.abi_version = 15;
    demo.state_version = Some(9);
    let text = demo.left_out("BadConfig");
    for part in [
        "ABI 15",
        "state version 9",
        &format!("git checkout {commit}"),
    ] {
        assert!(text.contains(part), "{text}");
    }
    demo.build = None;
    assert!(demo.left_out("BadConfig").contains("unknown"));
}

#[test]
fn a_demo_that_goes_differently_is_refused() {
    let demo = demo_of(&vec![vec![forward(60), idle()]; 3]);
    let replay = |demo: &Demo| {
        let mut slices = 0;
        let result = demo.replay(&common::sim(), &demo.seats().unwrap(), |_| slices += 1);
        (result, slices)
    };
    assert_eq!(replay(&demo), (Ok(()), 3));

    let mut other_hash = demo.clone();
    other_hash.slices[1].hash = "0123456789abcdef".to_owned();
    let mut other_plan = demo.clone();
    other_plan.slices[1].plans[1] = common::encode_plans(&[idle().hold(IDLE, 1).hold(FORWARD, 1)])
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut no_hex = demo.clone();
    no_hex.slices[1].plans[0] = "00000".to_owned();
    let mut too_few = demo;
    too_few.slices[1].plans.pop();
    for broken in [other_hash, other_plan, no_hex, too_few] {
        let (result, slices) = replay(&broken);
        assert!(result.unwrap_err().starts_with("slice 1: "));
        assert_eq!(slices, 1);
    }
}

#[test]
fn seats_follow_kind_and_style() {
    let mut demo = demo_of(&[vec![idle(), idle()]]);
    assert_eq!(demo.seats(), Ok(vec![Who::Person, Who::Bot(Style::Camper)]));
    // A bot that plays like a person is a bot.
    demo.players[1].style = Some("human".to_owned());
    assert_eq!(demo.seats(), Ok(vec![Who::Person, Who::Bot(Style::Human)]));
    demo.players[1].style = Some("nobody".to_owned());
    assert!(demo.seats().is_err());
}
