use std::alloc::{AllocError, Allocator as StdAllocator, Layout};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

use crate::header::{AllocationHeader, HEADER_ALIGNMENT, block_start_from_user_ptr};
use crate::{Allocator, SizeClass, ThreadCache};

/// A single thread's collection allocator, created by [`Allocator::local`].
///
/// Pass `&local` to multiple collections. The last borrow ends before the cache
/// drains on drop. Share the arena, not this handle, between threads.
/// Nonempty layouts with alignment above 64 bytes return [`AllocError`];
/// no allocation falls back to the system allocator. Growth and shrinking within
/// one small size class reuse the block. Other resizes need room for both blocks.
///
/// A collection cannot escape the cache it borrows:
///
/// ```compile_fail,E0597
/// let arena = orthotope::Allocator::new(Default::default()).unwrap();
/// let values = {
///     let local = arena.local();
///     Vec::<u8, _>::new_in(&local)
/// };
/// drop(values);
/// ```
pub struct LocalAllocator<'a> {
    arena: &'a Allocator,
    cache: RefCell<ThreadCache>,
}

impl Allocator {
    /// Create a private cache for `Vec` and `Box` without changing the global allocator.
    /// Use `try_reserve` to handle arena exhaustion instead of aborting.
    ///
    /// ```
    /// use orthotope::{Allocator, AllocatorConfig};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let mut arena = Allocator::new(AllocatorConfig::default())?;
    /// {
    ///     let local = arena.local();
    ///     let mut values = Vec::new_in(&local);
    ///     values.try_reserve_exact(1024)?;
    ///     values.push(42);
    ///     let answer = Box::new_in(values[0], &local);
    ///     assert_eq!(*answer, 42);
    /// }
    /// // Optional: make the space available to different buffer sizes.
    /// assert!(arena.try_rewind());
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn local(&self) -> LocalAllocator<'_> {
        LocalAllocator {
            arena: self,
            cache: RefCell::new(ThreadCache::new(*self.config())),
        }
    }
}

// The standard allocator contract forbids unwinding, including from Drop.
// Never resume using potentially inconsistent allocator state after a panic.
fn no_unwind<T>(f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| std::process::abort())
}

impl Drop for LocalAllocator<'_> {
    fn drop(&mut self) {
        no_unwind(|| self.arena.drain_thread_cache(self.cache.get_mut()));
    }
}

// SAFETY: the borrowed arena outlives the handle and keeps its mapping stable.
// Each handle exclusively manages one cache. Nonempty payloads are disjoint
// and 64-byte aligned. Reporting exactly the request makes the fitting size
// unambiguous, including after a resize. Empty layouts have no backing block.
unsafe impl StdAllocator for LocalAllocator<'_> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        if layout.size() == 0 {
            return Ok(NonNull::slice_from_raw_parts(layout.dangling_ptr(), 0));
        }
        if layout.align() > HEADER_ALIGNMENT {
            return Err(AllocError);
        }
        no_unwind(|| {
            let mut cache = self.cache.try_borrow_mut().map_err(|_| AllocError)?;
            let ptr = self
                .arena
                .allocate_with_cache(&mut cache, layout.size())
                .map_err(|_| AllocError)?;
            Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
        })
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        if layout.size() == 0 {
            return;
        }
        no_unwind(|| {
            let Ok(mut cache) = self.cache.try_borrow_mut() else {
                std::process::abort();
            };
            // SAFETY: the caller supplies a live nonempty block from this arena.
            if unsafe { self.arena.deallocate_with_cache(&mut cache, ptr) }.is_err() {
                std::process::abort();
            }
        });
    }

    unsafe fn grow(
        &self,
        ptr: NonNull<u8>,
        old: Layout,
        new: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller guarantees a live block fitting `old`.
        unsafe { self.resize(ptr, old, new) }
    }

    unsafe fn grow_zeroed(
        &self,
        ptr: NonNull<u8>,
        old: Layout,
        new: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the grow contract guarantees new >= old. On success the new
        // block is writable through its exact length, including any reused tail.
        unsafe {
            let block = self.grow(ptr, old, new)?;
            block
                .cast::<u8>()
                .as_ptr()
                .add(old.size())
                .write_bytes(0, new.size() - old.size());
            Ok(block)
        }
    }

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old: Layout,
        new: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // SAFETY: the caller guarantees a live block fitting `old`.
        unsafe { self.resize(ptr, old, new) }
    }
}

impl LocalAllocator<'_> {
    /// # Safety
    /// `ptr` must be a live allocation from this handle fitting `old`.
    unsafe fn resize(
        &self,
        ptr: NonNull<u8>,
        old: Layout,
        new: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        if new.align() <= HEADER_ALIGNMENT
            && let Some(class) = SizeClass::from_request(old.size())
            && SizeClass::from_request(new.size()) == Some(class)
        {
            let block = block_start_from_user_ptr(ptr);
            // SAFETY: this live, exclusively held block is detached from all free
            // lists. Both layouts fit its class; the owner and capacity stay valid.
            no_unwind(|| unsafe {
                AllocationHeader::refresh_small_requested_size_unchecked(block, new.size());
            });
            return Ok(NonNull::slice_from_raw_parts(ptr, new.size()));
        }

        // Reserve first: failure must leave the original allocation untouched.
        let replacement = self.allocate(new)?;
        // SAFETY: the live blocks cannot overlap. The shorter length is valid
        // for both, including a zero-byte copy for an empty layout.
        unsafe {
            ptr.copy_to_nonoverlapping(replacement.cast(), old.size().min(new.size()));
            self.deallocate(ptr, old);
        }
        Ok(replacement)
    }
}
