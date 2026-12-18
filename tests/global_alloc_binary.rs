use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::process::Command;

use orthotope::{AllocatorConfig, OrthotopeGlobalAlloc, SizeClass, global_stats};

struct LateFree(*mut u8, Layout);

impl Drop for LateFree {
    fn drop(&mut self) {
        // SAFETY: this value owns the exact pointer/layout pair from the shim below.
        unsafe { OrthotopeGlobalAlloc.dealloc(self.0, self.1) };
    }
}

#[test]
fn shim_returns_small_and_large_blocks_after_cache_destruction() {
    thread_local! {
        static LATE: Cell<Option<[LateFree; 2]>> = const { Cell::new(None) };
    }

    // Use the shim directly: installing it globally can initialize its cache before
    // our destructor is registered, hiding the teardown ordering we need to test.
    std::thread::spawn(|| {
        LATE.with(|slot| {
            slot.set(Some([32, (16 << 20) + 1].map(|size| {
                let layout = Layout::from_size_align(size, 64)
                    .unwrap_or_else(|error| panic!("valid layout: {error}"));
                // SAFETY: both layouts are nonzero and valid.
                let ptr = unsafe { OrthotopeGlobalAlloc.alloc(layout) };
                assert!(!ptr.is_null());
                LateFree(ptr, layout)
            })));
        });
    })
    .join()
    .unwrap_or_else(|payload| std::panic::resume_unwind(payload));

    let stats = global_stats().unwrap_or_else(|error| panic!("global stats: {error}"));
    let class = SizeClass::from_request(32).unwrap_or_else(|| panic!("small class"));
    assert_eq!(
        stats.small_central[class.index()].blocks,
        AllocatorConfig::default().refill_count(class)
    );
    assert_eq!(stats.large_live_allocations, 0);
    assert_eq!(stats.large_free_blocks, 1);
}

#[test]
fn global_allocator_binary_smoke_runs_successfully() {
    let binary = env!("CARGO_BIN_EXE_global_alloc_smoke");
    let output = Command::new(binary)
        .output()
        .unwrap_or_else(|error| panic!("expected smoke binary to run: {error}"));

    assert!(
        output.status.success(),
        "expected smoke binary to exit successfully, status: {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}
