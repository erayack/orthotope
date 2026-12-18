use std::error::Error;
use std::io::{Write, stdout};
use std::thread;

use orthotope::{Allocator, AllocatorConfig, ThreadCache};

type WorkerResult = Result<(), Box<dyn Error + Send + Sync>>;

fn worker(id: usize, allocator: &Allocator) -> WorkerResult {
    let mut cache = ThreadCache::new(*allocator.config());
    let mut batch = Vec::with_capacity(32);
    let allocated = (0..32).try_for_each(|_| {
        allocator
            .allocate_with_cache(&mut cache, 512)
            .map(|ptr| batch.push(ptr))
    });
    let before = cache.stats().total_local_blocks();

    // Release even a partially allocated batch before reporting an allocation error.
    for ptr in batch {
        // SAFETY: each live pointer came from this allocator and is consumed once.
        unsafe { allocator.deallocate_with_cache(&mut cache, ptr)? };
    }
    let after = cache.stats().total_local_blocks();
    allocator.drain_thread_cache(&mut cache);
    allocated?;

    writeln!(
        stdout().lock(),
        "worker {id}: cached blocks {before} before free, {after} after free, {} after drain",
        cache.stats().total_local_blocks()
    )?;
    Ok(())
}

fn main() -> WorkerResult {
    let allocator = Allocator::new(AllocatorConfig::default())?;
    thread::scope(|scope| {
        let shared = &allocator;
        let workers = (0..4)
            .map(|id| scope.spawn(move || worker(id, shared)))
            .collect::<Vec<_>>();
        for handle in workers {
            handle.join().map_err(|_| "worker thread panicked")??;
        }
        Ok(())
    })
}
