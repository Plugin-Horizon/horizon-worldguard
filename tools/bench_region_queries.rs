//! Compare the checked-out queries with a saved baseline in the same process.
//! Run these commands from the repository root (add .exe to the output on Windows).
//!
//!     mkdir -p .horizon/bench
//!     git show c88066697ea2879c1bb1d94185457a4074c77c02:src/worldguard_core/query.rs > .horizon/bench/baseline-query.rs
//!     rustc --edition 2024 -O tools/bench_region_queries.rs -o .horizon/bench/compare
//!     .horizon/bench/compare

#[path = "../.horizon/bench/baseline-query.rs"]
mod baseline;
#[path = "../src/worldguard_core/query.rs"]
mod candidate;
#[path = "../src/worldguard_core/flags.rs"]
mod flags;
#[path = "../src/worldguard_core/geom.rs"]
mod geom;
#[path = "../src/worldguard_core/region.rs"]
mod region;
#[path = "../src/worldguard_core/store.rs"]
mod store;
#[path = "../src/worldguard_core/text.rs"]
mod text;
#[path = "../src/worldguard_core/yaml.rs"]
mod yaml;

use flags::FlagValue;
use geom::{BlockPos, Shape};
use region::{Region, Subject};
use std::hint::black_box;
use std::time::Instant;
use store::World;

#[derive(Clone, Copy)]
enum Operation {
    Break,
    Tnt,
    State,
}

fn fixture(plots: i32) -> World {
    let mut world = World::new("fixture");
    if plots > 1 {
        let district = Shape::cuboid([0, 0, 0].into(), [plots * 32 - 1, 20, 15].into());
        world.put(Region::new("district", district));
    }
    for plot in 0..plots {
        let x = plot * 32;
        let shape = Shape::cuboid([x, 0, 0].into(), [x + 15, 10, 15].into());
        let mut claim = Region::new(&format!("plot-{plot}"), shape);
        if plots > 1 {
            claim.parent = Some("district".into());
        }
        claim.priority = 1;
        claim.set_flag("block-break", Some(FlagValue::State(plot % 2 == 1)));
        claim.set_flag("tnt", Some(FlagValue::State(plot % 4 == 1)));
        world.put(claim);
    }
    world
}

fn measure(
    label: &str,
    calls: usize,
    repeats: usize,
    mut baseline: impl FnMut() -> u64,
    mut candidate: impl FnMut() -> u64,
) {
    let digest = baseline();
    let batch = |run: &mut dyn FnMut() -> u64| {
        let start = Instant::now();
        for _ in 0..repeats {
            assert_eq!(run(), digest);
        }
        start.elapsed().as_secs_f64() * 1e9 / (calls * repeats) as f64
    };

    for _ in 0..2 {
        batch(&mut baseline);
        batch(&mut candidate);
    }
    let mut before = [0.0; 11];
    let mut after = [0.0; 11];
    let mut changes = [0.0; 11];
    for i in 0..before.len() {
        (before[i], after[i]) = if i % 2 == 0 {
            (batch(&mut baseline), batch(&mut candidate))
        } else {
            let after = batch(&mut candidate);
            (batch(&mut baseline), after)
        };
        changes[i] = 100.0 * (before[i] - after[i]) / before[i];
    }
    for samples in [&mut before, &mut after, &mut changes] {
        samples.sort_unstable_by(f64::total_cmp);
    }
    println!(
        "{label} ({} calls/sample, digest {digest:016x})",
        calls * repeats
    );
    println!(
        "  before {:.1} ns [{}..{}], after {:.1} ns [{}..{}], paired reduction {:.1}% [{:.1}..{:.1}]",
        before[5],
        before[0].round(),
        before[10].round(),
        after[5],
        after[0].round(),
        after[10].round(),
        changes[5],
        changes[0],
        changes[10],
    );
}

// Run the same workload against both versions' Query and Actor types.
macro_rules! workload {
    ($module:ident, $world:expr, $subject:expr, $points:expr, $op:expr) => {{
        let query = $module::Query::new($world);
        let player = $module::Actor::Player($subject);
        move || {
            let mut digest = 0xcbf29ce484222325_u64;
            for &(target, source) in $points {
                let target = black_box(target);
                let verdict = match $op {
                    Operation::Break => query
                        .can_build(target, black_box(&player), &["block-break"])
                        .allowed() as u64,
                    Operation::Tnt => {
                        let source = $module::Actor::Source(black_box(source));
                        query
                            .can_build(target, &source, &["block-break", "tnt"])
                            .allowed() as u64
                    }
                    Operation::State => {
                        match query.state(target, "block-break", black_box(&player)) {
                            Some(true) => 2,
                            Some(false) => 1,
                            None => 0,
                        }
                    }
                };
                digest = (digest ^ verdict).wrapping_mul(0x100000001b3);
            }
            black_box(digest)
        }
    }};
}

fn main() {
    let subject = Subject {
        uuid: 1,
        name: "fixture".into(),
        groups: vec![],
    };
    for (label, plots, operation, repeats) in [
        ("empty-break", 0, Operation::Break, 128),
        ("one-claim-break", 1, Operation::Break, 3),
        ("128-claims-break", 128, Operation::Break, 3),
        ("128-claims-tnt", 128, Operation::Tnt, 4),
        ("128-claims-state", 128, Operation::State, 4),
    ] {
        let world = fixture(plots);
        // Each plot contributes positions on both sides of its eastern edge.
        let points: Vec<_> = (0..4096)
            .map(|i| {
                let x = 32 * ((i / 32) % plots.max(1)) + 15;
                let y = if i % 16 == 0 { 11 } else { 9 };
                (
                    BlockPos::new(x + i % 8 - 3, y, 6 + i % 4),
                    BlockPos::new(x, 9, 8),
                )
            })
            .collect();
        let points = points.as_slice();
        measure(
            label,
            points.len(),
            repeats,
            workload!(baseline, &world, &subject, points, operation),
            workload!(candidate, &world, &subject, points, operation),
        );
    }
}
