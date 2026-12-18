//! Allocation-header layout and pointer conversions used for deallocation routing.

use core::mem::{align_of, offset_of, size_of};
use core::ptr;
use core::ptr::NonNull;

use crate::error::FreeError;
use crate::size_class::SizeClass;

/// Alignment required for allocation headers and block starts.
pub const HEADER_ALIGNMENT: usize = 64;
/// Bytes reserved for allocator metadata at the start of every block.
pub const HEADER_SIZE: usize = 64;

const HEADER_MAGIC: u32 = 0x4f52_5448;
const LARGE_CLASS_SENTINEL: u8 = u8::MAX;
#[cfg(debug_assertions)]
const SMALL_FREE_MARKER_SEED: usize = usize::MAX ^ (HEADER_MAGIC as usize);
const HEADER_SCRATCH_RESERVED_SIZE: usize = size_of::<u32>();
const HEADER_TAIL_PADDING_SIZE: usize = HEADER_SIZE
    - size_of::<AllocationHeaderPrefix>()
    - HEADER_SCRATCH_RESERVED_SIZE
    - size_of::<usize>()
    - size_of::<usize>();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct AllocationHeaderPrefix {
    magic: u32,
    kind: u8,
    class_index: u8,
    reserved: [u8; 2],
    requested_size: u32,
    usable_size: u32,
    owner_cache_id: u32,
}

const SMALL: u8 = 1;
const LARGE: u8 = 2;

/// Only a validated small block has a class and owner. Only a large block needs
/// its recorded capacity to cross-check the live registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodedHeader {
    Small {
        class: SizeClass,
        requested_size: u32,
        owner_cache_id: u32,
    },
    Large {
        requested_size: u32,
        usable_size: u32,
    },
}

/// The prefix contains only integers: even a corrupt kind byte is safe to read.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
pub(crate) struct AllocationHeader {
    prefix: AllocationHeaderPrefix,
    free_metadata_alignment_padding: u32,
    free_list_link: usize,
    small_free_marker: usize,
    tail_padding: [u8; HEADER_TAIL_PADDING_SIZE],
}

// Every small request fits its class, and every class fits the header field.
#[allow(clippy::cast_possible_truncation)]
fn small_size(size: usize) -> u32 {
    debug_assert!(size <= SizeClass::max_small_request());
    size as u32
}

impl AllocationHeader {
    /// Zero request and owner mark an unused block being published to the central pool.
    pub(crate) fn new_small(class: SizeClass, requested_size: usize, owner_cache_id: u32) -> Self {
        debug_assert!(requested_size <= class.payload_size());
        Self::new(
            SMALL,
            class as u8,
            small_size(requested_size),
            small_size(class.payload_size()),
            owner_cache_id,
        )
    }

    pub(crate) fn new_large(requested_size: usize, usable_size: usize) -> Option<Self> {
        if requested_size == 0 || usable_size < requested_size {
            return None;
        }
        Some(Self::new(
            LARGE,
            LARGE_CLASS_SENTINEL,
            u32::try_from(requested_size).ok()?,
            u32::try_from(usable_size).ok()?,
            0,
        ))
    }

    const fn new(
        kind: u8,
        class_index: u8,
        requested_size: u32,
        usable_size: u32,
        owner_cache_id: u32,
    ) -> Self {
        Self {
            prefix: AllocationHeaderPrefix {
                magic: HEADER_MAGIC,
                kind,
                class_index,
                reserved: [0; 2],
                requested_size,
                usable_size,
                owner_cache_id,
            },
            free_metadata_alignment_padding: 0,
            free_list_link: 0,
            small_free_marker: 0,
            tail_padding: [0; HEADER_TAIL_PADDING_SIZE],
        }
    }

    /// # Safety
    /// `block_start` must name an exclusively owned, aligned, writable header.
    pub(crate) unsafe fn write_to_block(self, block_start: NonNull<u8>) {
        debug_assert!(block_start.as_ptr().addr().is_multiple_of(HEADER_ALIGNMENT));
        // SAFETY: the caller provides storage for one complete header.
        unsafe { block_start.cast::<Self>().write(self) };
    }

    /// # Safety
    /// The block must be detached, with an initialized small header for this request's class.
    pub(crate) unsafe fn refresh_small_requested_size_unchecked(
        block_start: NonNull<u8>,
        requested_size: usize,
    ) {
        let prefix = block_start.cast::<AllocationHeaderPrefix>().as_ptr();
        let size = small_size(requested_size);
        // SAFETY: only this cache can access the detached block's initialized prefix.
        unsafe {
            debug_assert!(size > 0 && size <= (*prefix).usable_size);
            (*prefix).requested_size = size;
        }
    }

    /// # Safety
    /// Same detached small-block contract as `refresh_small_requested_size_unchecked`.
    pub(crate) unsafe fn refresh_small_requested_size_and_owner_unchecked(
        block_start: NonNull<u8>,
        requested_size: usize,
        owner_cache_id: u32,
    ) {
        // SAFETY: the caller owns this block and the class metadata is still valid.
        unsafe {
            Self::refresh_small_requested_size_unchecked(block_start, requested_size);
            (*block_start.cast::<AllocationHeaderPrefix>().as_ptr()).owner_cache_id =
                owner_cache_id;
        }
    }

    /// # Safety
    /// The pointer must have a readable routing prefix at the fixed header offset.
    pub(crate) unsafe fn read_from_user_ptr(
        user_ptr: NonNull<u8>,
    ) -> Result<DecodedHeader, FreeError> {
        let addr = user_ptr.as_ptr().addr();
        if addr <= HEADER_SIZE || !addr.is_multiple_of(HEADER_ALIGNMENT) {
            return Err(FreeError::CorruptHeader);
        }
        let block = block_start_from_user_ptr(user_ptr);
        // SAFETY: the caller guarantees readable storage. Read only the 20 routing
        // bytes, never the link or marker that may be stale after reuse.
        let prefix = unsafe { block.cast::<AllocationHeaderPrefix>().read() };
        prefix.decode()
    }
}

impl AllocationHeaderPrefix {
    fn decode(self) -> Result<DecodedHeader, FreeError> {
        let Self {
            magic,
            kind,
            class_index,
            requested_size,
            usable_size,
            owner_cache_id,
            ..
        } = self;
        if magic != HEADER_MAGIC || requested_size == 0 || usable_size < requested_size {
            return Err(FreeError::CorruptHeader);
        }
        match kind {
            SMALL => {
                // Match the byte directly: LLVM can fold this to a range check,
                // whereas indexing ALL can load the same byte a second time.
                let class = SizeClass::ALL
                    .into_iter()
                    .find(|&class| class as u8 == class_index)
                    .ok_or(FreeError::CorruptHeader)?;
                if usable_size as usize != class.payload_size() {
                    return Err(FreeError::CorruptHeader);
                }
                Ok(DecodedHeader::Small {
                    class,
                    requested_size,
                    owner_cache_id,
                })
            }
            LARGE if class_index == LARGE_CLASS_SENTINEL => Ok(DecodedHeader::Large {
                requested_size,
                usable_size,
            }),
            _ => Err(FreeError::CorruptHeader),
        }
    }
}

#[must_use]
pub(crate) const fn user_ptr_from_block_start(block_start: NonNull<u8>) -> NonNull<u8> {
    // SAFETY: the block contains the header and payload, so this stays in bounds.
    unsafe { NonNull::new_unchecked(block_start.as_ptr().wrapping_add(HEADER_SIZE)) }
}

#[must_use]
pub(crate) const fn block_start_from_user_ptr(user_ptr: NonNull<u8>) -> NonNull<u8> {
    // SAFETY: callers provide a payload pointer with a preceding header.
    unsafe { NonNull::new_unchecked(user_ptr.as_ptr().wrapping_sub(HEADER_SIZE)) }
}

pub(crate) const SMALL_FREE_LIST_LINK_OFFSET: usize = offset_of!(AllocationHeader, free_list_link);
pub(crate) const SMALL_FREE_MARKER_OFFSET: usize = offset_of!(AllocationHeader, small_free_marker);

pub(crate) unsafe fn read_small_free_list_next(block_start: NonNull<u8>) -> Option<NonNull<u8>> {
    let header = block_start.cast::<AllocationHeader>().as_ptr();
    // SAFETY: `block_start` names readable header storage for an allocator block, and the
    // free-list link word is reserved exclusively for detached small-block linkage.
    let next_addr = unsafe { ptr::addr_of!((*header).free_list_link).read() };
    NonNull::new(next_addr as *mut u8)
}

pub(crate) unsafe fn write_small_free_list_next(
    block_start: NonNull<u8>,
    next: Option<NonNull<u8>>,
) {
    let header = block_start.cast::<AllocationHeader>().as_ptr();
    let next_addr = next.map_or(0, |ptr| ptr.as_ptr().addr());
    // SAFETY: `block_start` names writable header storage for an allocator block, and the
    // free-list link word is reserved exclusively for detached small-block linkage.
    unsafe {
        ptr::addr_of_mut!((*header).free_list_link).write(next_addr);
    }
}

#[cfg(debug_assertions)]
fn small_free_marker_for(block_start: NonNull<u8>) -> usize {
    SMALL_FREE_MARKER_SEED ^ block_start.as_ptr().addr().rotate_left(17) ^ HEADER_SIZE
}

#[cfg(debug_assertions)]
pub(crate) unsafe fn small_block_is_marked_freed(block_start: NonNull<u8>) -> bool {
    let header = block_start.cast::<AllocationHeader>().as_ptr();
    // SAFETY: `block_start` names readable header storage for an allocator block whose
    // freed marker lives in a reserved header word.
    unsafe {
        ptr::addr_of!((*header).small_free_marker).read() == small_free_marker_for(block_start)
    }
}

#[cfg(not(debug_assertions))]
pub(crate) const unsafe fn small_block_is_marked_freed(_block_start: NonNull<u8>) -> bool {
    false
}

#[cfg(debug_assertions)]
pub(crate) unsafe fn mark_small_block_freed(block_start: NonNull<u8>) {
    let header = block_start.cast::<AllocationHeader>().as_ptr();
    // SAFETY: `block_start` names writable header storage for an allocator block whose
    // freed marker lives in a reserved header word.
    unsafe {
        ptr::addr_of_mut!((*header).small_free_marker).write(small_free_marker_for(block_start));
    }
}

#[cfg(not(debug_assertions))]
pub(crate) const unsafe fn mark_small_block_freed(_block_start: NonNull<u8>) {}

#[cfg(debug_assertions)]
pub(crate) unsafe fn clear_small_block_freed(block_start: NonNull<u8>) {
    let header = block_start.cast::<AllocationHeader>().as_ptr();
    // SAFETY: `block_start` names writable header storage for an allocator block whose
    // freed marker lives in a reserved header word.
    unsafe {
        ptr::addr_of_mut!((*header).small_free_marker).write(0);
    }
}

#[cfg(not(debug_assertions))]
pub(crate) const unsafe fn clear_small_block_freed(_block_start: NonNull<u8>) {}

const _: () = {
    assert!(size_of::<AllocationHeader>() == HEADER_SIZE);
    assert!(align_of::<AllocationHeader>() == HEADER_ALIGNMENT);
    assert!(size_of::<AllocationHeaderPrefix>() == 20);
    assert!(SMALL_FREE_LIST_LINK_OFFSET == 24);
    assert!(SMALL_FREE_MARKER_OFFSET == 24 + size_of::<usize>());
    assert!(SizeClass::ALL.len() <= LARGE_CLASS_SENTINEL as usize);
    assert!(SizeClass::max_small_request() <= u32::MAX as usize);
};

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(header: &mut AllocationHeader) -> Result<DecodedHeader, FreeError> {
        let user = user_ptr_from_block_start(NonNull::from(header).cast());
        // SAFETY: the test header is initialized, aligned and readable, including
        // when individual routing bytes no longer describe a valid allocation.
        unsafe { AllocationHeader::read_from_user_ptr(user) }
    }

    #[test]
    fn live_small_headers_round_trip_every_class_and_reject_wrong_indices() {
        for (index, class) in SizeClass::ALL.into_iter().enumerate() {
            let size = class.payload_size();
            let mut header = AllocationHeader::new_small(class, size, 37);
            assert_eq!(usize::from(header.prefix.class_index), index);
            assert_eq!(
                decode(&mut header),
                Ok(DecodedHeader::Small {
                    class,
                    requested_size: small_size(size),
                    owner_cache_id: 37,
                })
            );
            for byte in 0..=u8::MAX {
                if usize::from(byte) != index {
                    header.prefix.class_index = byte;
                    assert_eq!(decode(&mut header), Err(FreeError::CorruptHeader));
                }
            }
        }
    }

    #[test]
    fn block_round_trip_preserves_header_offset_and_refreshes_hot_fields() {
        let mut storage = core::mem::MaybeUninit::<AllocationHeader>::uninit();
        let block = NonNull::from(&mut storage).cast::<u8>();
        let user = user_ptr_from_block_start(block);
        assert_eq!(user.as_ptr().addr() - block.as_ptr().addr(), HEADER_SIZE);
        assert_eq!(block_start_from_user_ptr(user), block);

        // SAFETY: storage is exclusively owned, aligned and large enough for a header.
        unsafe { AllocationHeader::new_small(SizeClass::B64, 0, 0).write_to_block(block) };
        // SAFETY: the preceding write initialized every field.
        let mut header = unsafe { storage.assume_init() };
        assert_eq!(decode(&mut header), Err(FreeError::CorruptHeader));
        let ptr = NonNull::from(&mut header).cast();
        // SAFETY: the header belongs to a detached B64 block; both requests fit.
        unsafe {
            AllocationHeader::refresh_small_requested_size_and_owner_unchecked(ptr, 1, 27);
            AllocationHeader::refresh_small_requested_size_unchecked(ptr, 64);
        }
        header.free_list_link = usize::MAX;
        header.small_free_marker = 43;
        assert_eq!(
            decode(&mut header),
            Ok(DecodedHeader::Small {
                class: SizeClass::B64,
                requested_size: 64,
                owner_cache_id: 27,
            })
        );
    }

    #[test]
    fn large_header_records_both_sizes_and_requires_the_sentinel() {
        let mut header = AllocationHeader::new_large(16_777_217, 16_777_280)
            .unwrap_or_else(|| panic!("valid large header"));
        assert_eq!(
            decode(&mut header),
            Ok(DecodedHeader::Large {
                requested_size: 16_777_217,
                usable_size: 16_777_280,
            })
        );
        header.prefix.class_index = 0;
        assert_eq!(decode(&mut header), Err(FreeError::CorruptHeader));
    }

    #[test]
    fn decode_rejects_corrupt_routing_fields() {
        let header = AllocationHeader::new_small(SizeClass::B256, 32, 1);
        let mut bad = header;
        bad.prefix.magic ^= 1;
        assert_eq!(decode(&mut bad), Err(FreeError::CorruptHeader));
        bad = header;
        bad.prefix.kind = 0xff;
        assert_eq!(decode(&mut bad), Err(FreeError::CorruptHeader));
        bad = header;
        bad.prefix.usable_size = 64;
        assert_eq!(decode(&mut bad), Err(FreeError::CorruptHeader));
        bad = header;
        bad.prefix.requested_size = 257;
        assert_eq!(decode(&mut bad), Err(FreeError::CorruptHeader));
    }
}
