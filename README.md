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

## Use it

```sh
cargo add orthotope
```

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

- **Own the arena:** share an `Allocator`, use one `ThreadCache` per thread, and
  call `drain_thread_cache` before discarding it. Only an empty cache can switch
  allocators. [Threaded example](examples/thread_cache_per_thread.rs).
- **Inspect usage:** `global_stats()` reports shared state, not private caches.
  `arena_remaining` measures unreserved space, not physical memory. The OS can
  reclaim pages from idle slabs without changing that number. [Example](examples/stats.rs).
- **Use ordinary Rust collections:** install the adapter in your binary.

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

Run `just bench` for the [direct-allocator benchmarks](BENCHMARK.md). They time
allocation and reuse, not writing buffers, running inference, or using the
global adapter. See [size classes](src/size_class.rs) and [release notes](CHANGELOG.md).
