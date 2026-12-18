use std::error::Error;
use std::io::{Write, stdout};

use orthotope::{
    Allocator, AllocatorConfig, SizeClass, ThreadCache, allocate, deallocate, global_stats,
};

fn main() -> Result<(), Box<dyn Error>> {
    let before = global_stats()?;
    let ptr = allocate(SizeClass::max_small_request() + 1)?;
    let live = global_stats()?;
    // SAFETY: this is the live pointer from the global allocator above.
    unsafe { deallocate(ptr)? };
    let freed = global_stats()?;

    let allocator = Allocator::new(AllocatorConfig::default())?;
    let mut cache = ThreadCache::new(*allocator.config());
    let empty = cache.stats();
    let ptr = allocator.allocate_with_cache(&mut cache, 512)?;
    let allocated = cache.stats();
    // SAFETY: this instance owns the live block, and we free it exactly once.
    unsafe { allocator.deallocate_with_cache(&mut cache, ptr)? };
    let cached = cache.stats();
    allocator.drain_thread_cache(&mut cache);

    let mut out = stdout().lock();
    writeln!(out, "Global allocator: before -> allocated -> freed")?;
    for (name, snapshot) in [("before", before), ("allocated", live), ("freed", freed)] {
        writeln!(
            out,
            "{name:>9}: {} live large blocks ({} bytes), {} arena bytes remaining",
            snapshot.large_live_allocations, snapshot.large_live_bytes, snapshot.arena_remaining
        )?;
    }
    writeln!(out, "Instance cache: allocated -> freed -> drained")?;
    writeln!(
        out,
        "bound on first use: {} -> {}",
        empty.is_bound, allocated.is_bound
    )?;
    writeln!(
        out,
        "local blocks: {} -> {} -> {}",
        allocated.total_local_blocks(),
        cached.total_local_blocks(),
        cache.stats().total_local_blocks()
    )?;
    writeln!(
        out,
        "shared blocks after drain: {}",
        allocator.stats().total_small_central_blocks()
    )?;
    Ok(())
}
