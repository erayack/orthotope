use std::error::Error;

use orthotope::{AllocError, Allocator, AllocatorConfig, SizeClass, ThreadCache};

#[test]
fn one_live_block_or_staged_return_prevents_rewind() -> Result<(), Box<dyn Error>> {
    // Only one 16 KiB slot fits. Even the first 4 KiB refill rules it out.
    let mut arena = Allocator::new(AllocatorConfig {
        alignment: 128,
        arena_size: SizeClass::B16K.block_size_for_alignment(128),
        ..AllocatorConfig::default()
    })?;
    let fresh = arena.stats();
    let mut owner = ThreadCache::new(*arena.config());
    let mut other = ThreadCache::new(*arena.config());
    let ptr = arena.allocate_with_cache(&mut owner, 4096)?;
    // SAFETY: this new allocation has 4096 writable bytes.
    unsafe { ptr.as_ptr().write_bytes(73, 4096) };
    arena.drain_thread_cache(&mut owner);
    let before = arena.stats();
    assert!(!arena.try_rewind());
    assert_eq!(arena.stats(), before);
    assert!(matches!(
        arena.allocate_with_cache(&mut owner, 16 << 10),
        Err(AllocError::OutOfMemory { .. })
    ));
    // SAFETY: the refused rewind left the initialized block live. End the read
    // before returning the block exactly once via a different cache.
    unsafe {
        assert!(
            std::slice::from_raw_parts(ptr.as_ptr(), 4096)
                .iter()
                .all(|&b| b == 73)
        );
        arena.deallocate_with_cache(&mut other, ptr)?;
    }
    assert!(!arena.try_rewind());
    arena.drain_thread_cache(&mut other);
    assert!(arena.try_rewind());
    assert_eq!(arena.stats(), fresh);

    let next = arena.allocate_with_cache(&mut owner, 16 << 10)?;
    assert_eq!(next, ptr);
    // SAFETY: only the new allocation is live at this address.
    unsafe { arena.deallocate_with_cache(&mut owner, next)? };
    assert!(!arena.try_rewind());
    arena.drain_thread_cache(&mut owner);
    assert!(arena.try_rewind());
    assert_eq!(arena.stats(), fresh);
    Ok(())
}

#[test]
fn rewind_checks_both_large_live_slots_and_discards_free_spans() -> Result<(), Box<dyn Error>> {
    let mut arena = Allocator::new(AllocatorConfig {
        arena_size: 40 << 20,
        ..AllocatorConfig::default()
    })?;
    let fresh = arena.stats();
    let mut cache = ThreadCache::new(*arena.config());
    for reverse in [false, true] {
        let mut blocks = [
            arena.allocate_with_cache(&mut cache, 17 << 20)?,
            arena.allocate_with_cache(&mut cache, 18 << 20)?,
        ];
        if reverse {
            blocks.reverse();
        }
        // SAFETY: both pointers are live, distinct allocations from this arena.
        unsafe { arena.deallocate_with_cache(&mut cache, blocks[0])? };
        let before = arena.stats();
        assert!(!arena.try_rewind());
        assert_eq!(arena.stats(), before);
        // SAFETY: the other allocation is still live and is freed once.
        unsafe { arena.deallocate_with_cache(&mut cache, blocks[1])? };
        assert!(arena.try_rewind());
        assert_eq!(arena.stats(), fresh);
    }
    Ok(())
}

#[cfg(feature = "allocator-api")]
#[test]
fn rewind_between_scoped_workers_with_different_buffer_sizes() -> Result<(), Box<dyn Error>> {
    let mut arena = Allocator::new(AllocatorConfig {
        arena_size: 4 * SizeClass::B1M.block_size(),
        ..AllocatorConfig::default()
    })?;
    let fresh = arena.stats();
    for size in [4096, 1 << 20, 4096] {
        std::thread::scope(|scope| {
            for id in 0_u8..4 {
                let shared = &arena;
                scope.spawn(move || {
                    let local = shared.local();
                    let mut v = Vec::new_in(&local);
                    v.resize(size, id);
                    assert!(v.iter().all(|&b| b == id));
                });
            }
        });
        assert!(arena.try_rewind());
        assert_eq!(arena.stats(), fresh);
    }
    Ok(())
}
