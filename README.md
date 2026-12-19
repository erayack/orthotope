# Orthotope

[![Crates.io](https://img.shields.io/crates/v/orthotope.svg)](https://crates.io/crates/orthotope)
[![Documentation](https://docs.rs/orthotope/badge.svg)](https://docs.rs/orthotope)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Orthotope is a Rust allocator for workloads that reuse buffers, such as batched
embeddings. Each thread keeps small blocks for reuse. Threads share a pool of
returned blocks and a separate registry for requests above 16 MiB.

**Check your buffer sizes first.** The default arena reserves 1 GiB of address
space. A 1 MiB request gets a 1 MiB slot, but one more byte gets a 16 MiB slot.
With 64 bytes of metadata per block, only 63 of those larger slots fit. Freeing
a block makes it reusable; it doesn't grow the unreserved part of the arena.

## Use Orthotope for one buffer

On Rust 1.100+, enable the optional `allocator-api` feature:

```sh
cargo add orthotope@0.4 --features allocator-api
```

```rust
use orthotope::{Allocator, AllocatorConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arena = Allocator::new(AllocatorConfig::default())?;
    let local = arena.local();
    let mut embeddings = Vec::<f32, _>::new_in(&local);
    embeddings.try_reserve_exact(4096)?;
    embeddings.resize(4096, 0.0);

    let label = String::from("batch 1"); // Still uses the application's allocator.
    println!("{label}: {} values", embeddings.len());
    Ok(())
}
```

Share the arena across threads, but create one `local` per thread. Borrow it
for multiple vectors or `Box::new_in(value, &local)`. Collections free their
blocks on drop; dropping `local` returns cached blocks to the shared pool.
Resizing within one small size class keeps the same address. Crossing classes
can require room for the old and new blocks at once.

Nonempty layouts requiring more than 64-byte alignment are rejected, even
with a larger arena alignment. There is no system fallback. Use `try_reserve`
or `try_reserve_exact` to handle allocation failure; `Box::new_in` and
infallible vector growth can abort.

### Reuse the arena for different buffer sizes (unreleased)

If the next batch needs different sizes, drop the collections and their
`local` handles, then call `arena.try_rewind()` on a mutable `Allocator`.
It returns `false` without changing anything if a block is live or still in a
thread cache. On success the full capacity is available again, without
remapping or clearing the memory. For repeated batches of the same sizes,
just reuse the cached blocks.

## Other ways to allocate

For the raw pointer API and global adapter, `cargo add orthotope` needs no feature flag.

```rust
use orthotope::{allocate, deallocate};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ptr = allocate(128)?;
    // SAFETY: this is the original live pointer. Free it exactly once.
    unsafe { deallocate(ptr)? };
    Ok(())
}
```

A 64-byte header before the payload records its size and owner. You don't need
to remember the size to free it. `deallocate_with_size` also checks the size you
supply. Neither API makes stale or forged pointers safe. Debug builds catch some
duplicate frees, but reuse or page reclamation can erase that evidence.

- **Manage the cache yourself:** share an `Allocator`, use one `ThreadCache` per thread, and
  call `drain_thread_cache` before discarding it. Only an empty cache can switch
  allocators. [Threaded example](examples/thread_cache_per_thread.rs).
- **Inspect usage:** `global_stats()` reports shared state, not private caches.
  `arena_remaining` measures unreserved space, not physical memory. The OS can
  reclaim pages from idle slabs without changing that number. [Example](examples/stats.rs).
- **Change the whole application's allocator:** install the global adapter in your binary.

```rust
use orthotope::OrthotopeGlobalAlloc;

#[global_allocator]
static GLOBAL: OrthotopeGlobalAlloc = OrthotopeGlobalAlloc::new();
```

The adapter uses `System` for zero-sized or over-aligned layouts (above 64 bytes)
and for allocations when the thread cache is inaccessible. It does **not** switch
to `System` on arena exhaustion. After cache destruction, a late free uses a
temporary cache that drains immediately. Detected invalid frees abort. A free
that reenters a busy cache also aborts; during panic unwind, an inaccessible cache
may instead leak the block.

## Measure it

See [growing a real vector](BENCHMARK.md#growing-a-real-vector) for the scoped API.
Run `just bench` for the [direct-allocator benchmarks](BENCHMARK.md). They time
allocation and reuse, not writing buffers, running inference, or using the
global adapter. See [size classes](src/size_class.rs) and [release notes](CHANGELOG.md).
