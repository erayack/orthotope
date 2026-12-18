#![cfg(feature = "allocator-api")]

use std::alloc::{Allocator as _, Layout};
use std::error::Error;

use orthotope::{Allocator, AllocatorConfig};

const MIB: usize = 1 << 20;

#[test]
fn collections_share_a_local_cache_and_drain_on_drop() -> Result<(), Box<dyn Error>> {
    let arena = Allocator::new(AllocatorConfig::default())?;
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let local = arena.local();
                let answer = Box::new_in(42_u32, &local);
                let mut v = Vec::new_in(&local);
                for i in 0..4096_u32 {
                    v.push(i);
                }
                assert!(v.iter().copied().eq(0..4096));
                v.truncate(50);
                v.shrink_to_fit();
                assert_eq!(v[42], *answer);
            });
        }
    });
    let stats = arena.stats();
    assert!(stats.total_small_central_blocks() > 0);
    assert_eq!(
        stats.total_small_central_bytes(),
        stats.arena_capacity - stats.arena_remaining
    );
    Ok(())
}

#[test]
fn zero_and_overaligned_layouts_do_not_reserve_blocks() -> Result<(), Box<dyn Error>> {
    let arena = Allocator::new(AllocatorConfig {
        alignment: 128,
        ..AllocatorConfig::default()
    })?;
    let local = arena.local();
    let zero = Layout::from_size_align(0, 256)?;
    let empty = local.allocate(zero)?;
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.cast::<u8>().addr().get() % 256, 0);
    // The configured alignment applies to the block, not the payload 64 bytes later.
    let over = Layout::from_size_align(1, 128)?;
    assert!(local.allocate(over).is_err());
    assert_eq!(arena.stats().arena_remaining, arena.config().arena_size);

    let one = Layout::from_size_align(1, 1)?;
    // SAFETY: each successful resize transfers the live allocation to its result.
    // A failed resize leaves the old pointer and layout valid.
    unsafe {
        let ptr = local.grow(empty.cast(), zero, one)?.cast::<u8>();
        ptr.write(37);
        assert!(local.grow(ptr, one, over).is_err());
        assert_eq!(ptr.read(), 37);
        let empty = local.shrink(ptr, one, zero)?;
        local.deallocate(empty.cast(), zero);
    }
    Ok(())
}

#[test]
fn growing_past_the_last_class_tracks_and_releases_a_large_block() -> Result<(), Box<dyn Error>> {
    let arena = Allocator::new(AllocatorConfig::default())?;
    let local = arena.local();
    let mut v = Vec::new_in(&local);
    v.push(123_u8);
    v.try_reserve_exact(16 * MIB)?;
    assert_eq!(v[0], 123);
    assert_eq!(arena.stats().large_live_allocations, 1);
    drop(v);
    assert_eq!(arena.stats().large_live_allocations, 0);
    assert_eq!(arena.stats().large_free_blocks, 1);
    Ok(())
}
