//! End-to-end cost of growing a filled vector within one Orthotope class.
use std::alloc::{Allocator as StdAllocator, System};
use std::error::Error;
use std::hint::black_box;
use std::time::{Duration, Instant};

use orthotope::{Allocator, AllocatorConfig};

const START: usize = 2 << 20;
const ITERATIONS: u32 = 32;
const SAMPLES: usize = 9;

fn sample(allocator: &impl StdAllocator) -> (Duration, u32) {
    let mut moved = 0;
    let start = Instant::now();
    for _ in 0..ITERATIONS {
        let mut v = Vec::with_capacity_in(START, allocator);
        v.resize(START, 42_u8);
        let address = black_box(&v).as_ptr().addr();
        v.reserve_exact(START);
        moved += u32::from(v.as_ptr().addr() != address);
        v.resize(2 * START, 7);
        black_box(&v);
    }
    (start.elapsed() / ITERATIONS, moved)
}

fn main() -> Result<(), Box<dyn Error>> {
    let arena = Allocator::new(AllocatorConfig {
        arena_size: 64 << 20,
        ..AllocatorConfig::default()
    })?;
    let local = arena.local();
    let mut results = [[(Duration::ZERO, 0); SAMPLES]; 2];
    // Alternate order, discarding three warmup samples for both allocators.
    for i in 0..SAMPLES + 3 {
        for index in [i % 2, 1 - i % 2] {
            let result = if index == 0 {
                sample(&local)
            } else {
                sample(&System)
            };
            if i >= 3 {
                results[index][i - 3] = result;
            }
        }
    }
    for (name, mut samples) in ["Orthotope", "System"].into_iter().zip(results) {
        samples.sort_unstable();
        let moved: u32 = samples.iter().map(|s| s.1).sum();
        println!(
            "{name}: {:?}/vector, moved {moved}/{}",
            samples[SAMPLES / 2].0,
            SAMPLES * ITERATIONS as usize
        );
    }
    Ok(())
}
