# Benchmark

**Method:** each `just bench` run uses 3 warmup + 9 measured samples and reports
a per-run median; the summary is the median of 3 such runs. All allocators use
`64`-byte alignment. Orthotope is measured through `Allocator` with one
`ThreadCache` per participating thread and the primary size-less
`deallocate_with_cache` route. `long_lived_handoff[_4x]` measures
steady-state end-to-end handoff with persistent worker threads (4 producer/
consumer pairs for `_4x`). `large_path` measures warm reuse of a `20 MiB`
request. `concurrent_large_4x` measures 4-thread concurrent `20 MiB`
allocate/free throughput.

The table measures allocator operations, not payload throughput. For example,
`embedding_batch` times a batch of eight allocations and frees, and `large_path`
reuses a 20 MiB block without filling it. Handoff includes channel synchronization
and worker completion. These results do not measure inference, physical memory
use, or the drop-in global allocator.

In the recorded runs Orthotope had the lowest median on 9 of 11 workloads.
mimalloc led the single-pair handoff. Orthotope and jemalloc tied at the
displayed precision on the four-pair handoff. These are local observations,
not portable rankings.

## Growing a real vector

```sh
cargo +stable run --release --manifest-path bench/Cargo.toml --features allocator-api --bin vec_growth
```

This separate Rust 1.100+ comparison fills a 2 MiB `Vec<u8>`, grows it to
4 MiB, fills the new bytes and drops it. Both sizes occupy Orthotope's
16 MiB class. It reports median elapsed time per vector and how often the
address changed, not just the cost of reserving memory. The table below
does not include this workload.

## Summary

| Workload | Orthotope | System | mimalloc | jemalloc |
| --- | ---: | ---: | ---: | ---: |
| `same_thread_small_churn/32` | **4.94 ns** | 64.15 ns | 10.25 ns | 9.14 ns |
| `same_thread_small_churn/64` | **4.96 ns** | 50.06 ns | 7.93 ns | 9.12 ns |
| `same_thread_small_churn/65` | **5.14 ns** | 48.98 ns | 11.00 ns | 9.13 ns |
| `same_thread_small_churn/4096` | **5.22 ns** | 15.66 ns | 13.44 ns | 10.34 ns |
| `same_thread_small_churn/70000` | **6.99 ns** | 17.66 ns | 527.17 ns | 113.38 ns |
| `embedding_batch` | **74.62 ns** | 258.70 ns | 102.54 ns | 128.53 ns |
| `mixed_size_churn` | **65.72 ns** | 390.74 ns | 209.11 ns | 203.09 ns |
| `large_path` | **0.05 us** | 0.14 us | 0.53 us | 0.36 us |
| `concurrent_large_4x` | **0.08 us** | 0.46 us | 0.25 us | 0.35 us |
| `long_lived_handoff` | 1.99 us | 2.32 us | **1.97 us** | 2.05 us |
| `long_lived_handoff_4x` | **1.86 us** | 1.87 us | 1.87 us | **1.86 us** |

## Raw Runs

Per-run data behind the medians above.

| Workload | Allocator | Run 1 | Run 2 | Run 3 | Median |
| --- | --- | ---: | ---: | ---: | ---: |
| `same_thread_small_churn/32` | Orthotope | **4.86 ns** | **4.94 ns** | **4.99 ns** | **4.94 ns** |
| `same_thread_small_churn/32` | System | 64.23 ns | 64.15 ns | 63.60 ns | 64.15 ns |
| `same_thread_small_churn/32` | mimalloc | 9.90 ns | 10.25 ns | 10.86 ns | 10.25 ns |
| `same_thread_small_churn/32` | jemalloc | 8.91 ns | 9.14 ns | 9.31 ns | 9.14 ns |
| `same_thread_small_churn/64` | Orthotope | **4.88 ns** | **4.96 ns** | **4.98 ns** | **4.96 ns** |
| `same_thread_small_churn/64` | System | 47.98 ns | 50.11 ns | 50.06 ns | 50.06 ns |
| `same_thread_small_churn/64` | mimalloc | 7.60 ns | 7.93 ns | 8.08 ns | 7.93 ns |
| `same_thread_small_churn/64` | jemalloc | 8.94 ns | 9.12 ns | 9.45 ns | 9.12 ns |
| `same_thread_small_churn/65` | Orthotope | **5.11 ns** | **5.14 ns** | **5.24 ns** | **5.14 ns** |
| `same_thread_small_churn/65` | System | 47.34 ns | 49.25 ns | 48.98 ns | 48.98 ns |
| `same_thread_small_churn/65` | mimalloc | 10.35 ns | 11.00 ns | 11.24 ns | 11.00 ns |
| `same_thread_small_churn/65` | jemalloc | 9.01 ns | 9.13 ns | 9.36 ns | 9.13 ns |
| `same_thread_small_churn/4096` | Orthotope | **5.13 ns** | **5.23 ns** | **5.22 ns** | **5.22 ns** |
| `same_thread_small_churn/4096` | System | 15.30 ns | 15.66 ns | 16.12 ns | 15.66 ns |
| `same_thread_small_churn/4096` | mimalloc | 13.27 ns | 13.44 ns | 14.03 ns | 13.44 ns |
| `same_thread_small_churn/4096` | jemalloc | 10.22 ns | 10.34 ns | 10.49 ns | 10.34 ns |
| `same_thread_small_churn/70000` | Orthotope | **6.10 ns** | **7.05 ns** | **6.99 ns** | **6.99 ns** |
| `same_thread_small_churn/70000` | System | 17.16 ns | 17.66 ns | 17.92 ns | 17.66 ns |
| `same_thread_small_churn/70000` | mimalloc | 519.19 ns | 527.17 ns | 534.28 ns | 527.17 ns |
| `same_thread_small_churn/70000` | jemalloc | 114.03 ns | 113.37 ns | 113.38 ns | 113.38 ns |
| `embedding_batch` | Orthotope | **73.08 ns** | **78.48 ns** | **74.62 ns** | **74.62 ns** |
| `embedding_batch` | System | 252.13 ns | 258.70 ns | 260.69 ns | 258.70 ns |
| `embedding_batch` | mimalloc | 99.71 ns | 105.79 ns | 102.54 ns | 102.54 ns |
| `embedding_batch` | jemalloc | 125.04 ns | 128.53 ns | 128.82 ns | 128.53 ns |
| `mixed_size_churn` | Orthotope | **64.69 ns** | **66.44 ns** | **65.72 ns** | **65.72 ns** |
| `mixed_size_churn` | System | 395.52 ns | 390.74 ns | 382.26 ns | 390.74 ns |
| `mixed_size_churn` | mimalloc | 209.21 ns | 206.80 ns | 209.11 ns | 209.11 ns |
| `mixed_size_churn` | jemalloc | 211.80 ns | 200.12 ns | 203.09 ns | 203.09 ns |
| `large_path` | Orthotope | **0.05 us** | 0.06 us | **0.05 us** | **0.05 us** |
| `large_path` | System | 0.13 us | 0.14 us | 0.14 us | 0.14 us |
| `large_path` | mimalloc | 0.51 us | 0.53 us | 0.55 us | 0.53 us |
| `large_path` | jemalloc | 0.36 us | 0.36 us | 0.39 us | 0.36 us |
| `concurrent_large_4x` | Orthotope | **0.11 us** | **0.08 us** | **0.07 us** | **0.08 us** |
| `concurrent_large_4x` | System | 0.46 us | 0.47 us | 0.45 us | 0.46 us |
| `concurrent_large_4x` | mimalloc | 0.24 us | 0.38 us | 0.25 us | 0.25 us |
| `concurrent_large_4x` | jemalloc | 0.79 us | 0.35 us | 0.32 us | 0.35 us |
| `long_lived_handoff` | Orthotope | 1.99 us | **1.87 us** | 2.01 us | 1.99 us |
| `long_lived_handoff` | System | 2.32 us | 2.29 us | 2.32 us | 2.32 us |
| `long_lived_handoff` | mimalloc | **1.99 us** | 1.97 us | **1.97 us** | **1.97 us** |
| `long_lived_handoff` | jemalloc | 2.06 us | 2.03 us | 2.05 us | 2.05 us |
| `long_lived_handoff_4x` | Orthotope | **1.86 us** | **1.86 us** | 1.88 us | **1.86 us** |
| `long_lived_handoff_4x` | System | 1.87 us | 1.87 us | 1.87 us | 1.87 us |
| `long_lived_handoff_4x` | mimalloc | 1.86 us | 1.87 us | 1.87 us | 1.87 us |
| `long_lived_handoff_4x` | jemalloc | 1.87 us | **1.86 us** | **1.86 us** | **1.86 us** |
