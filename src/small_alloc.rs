//! A cache in front of the system allocator for small blocks.
//!
//! Sorrel programs make and drop many small values: strings, struct values,
//! short lists. Each freed block of up to 128 bytes is kept on a list for
//! its size (in steps of 16 bytes) and handed out again for the next
//! request of that size, which is much cheaper than going back to the
//! system allocator. Each thread has its own lists, so no locking is
//! needed; a block freed on another thread simply joins that thread's list.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr::null_mut;

/// Sizes 1–16, 17–32, …, 113–128 bytes.
const CLASSES: usize = 8;
const STEP: usize = 16;
/// The most blocks kept per size; any more go back to the system.
const MAX_KEPT: u32 = 1 << 16;

struct Lists {
    /// The first free block of each size; each free block starts with a
    /// pointer to the next.
    heads: [Cell<*mut u8>; CLASSES],
    counts: [Cell<u32>; CLASSES],
}

thread_local! {
    // `const` with nothing to drop: using it never allocates, and it works
    // until the thread is gone.
    static FREE: Lists = const {
        Lists { heads: [const { Cell::new(null_mut()) }; CLASSES], counts: [const { Cell::new(0) }; CLASSES] }
    };
}

pub struct SmallCache;

/// The size list a layout belongs to, if it's small.
#[inline(always)]
fn class(l: Layout) -> Option<usize> {
    if l.size() == 0 || l.size() > CLASSES * STEP || l.align() > STEP {
        return None;
    }
    Some((l.size() - 1) / STEP)
}

/// The layout every block in size list `c` really has.
#[inline(always)]
fn class_layout(c: usize) -> Layout {
    // SAFETY: the size is a non-zero multiple of the alignment, a power of two.
    unsafe { Layout::from_size_align_unchecked((c + 1) * STEP, STEP) }
}

unsafe impl GlobalAlloc for SmallCache {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(c) = class(l) else {
            // SAFETY: passed through unchanged.
            return unsafe { System.alloc(l) };
        };
        let p = FREE
            .try_with(|f| {
                let head = f.heads[c].get();
                if !head.is_null() {
                    // SAFETY: a free block on the list starts with the next pointer.
                    f.heads[c].set(unsafe { *(head as *mut *mut u8) });
                    f.counts[c].set(f.counts[c].get() - 1);
                }
                head
            })
            .unwrap_or(null_mut());
        if !p.is_null() {
            return p;
        }
        // SAFETY: a valid, non-zero-sized layout.
        unsafe { System.alloc(class_layout(c)) }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(c) = class(l) else {
            // SAFETY: allocated by `System` with this layout.
            return unsafe { System.dealloc(p, l) };
        };
        let kept = FREE
            .try_with(|f| {
                let n = f.counts[c].get();
                if n >= MAX_KEPT {
                    return false;
                }
                // SAFETY: the block is at least 16 bytes, aligned to 16, and
                // no longer in use, so it can hold the next pointer.
                unsafe { *(p as *mut *mut u8) = f.heads[c].get() };
                f.heads[c].set(p);
                f.counts[c].set(n + 1);
                true
            })
            .unwrap_or(false);
        if !kept {
            // SAFETY: small blocks are always allocated with `class_layout(c)`.
            unsafe { System.dealloc(p, class_layout(c)) }
        }
    }

    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller guarantees `new_size` with `l.align()` is a valid layout.
        let new = unsafe { Layout::from_size_align_unchecked(new_size, l.align()) };
        match (class(l), class(new)) {
            // Both big: the system allocator can often grow in place.
            // SAFETY: allocated by `System` with layout `l`.
            (None, None) => unsafe { System.realloc(p, l, new_size) },
            // Still fits the block it's in.
            (Some(a), Some(b)) if a == b => p,
            _ => {
                // SAFETY: `new` is valid; the old block holds at least
                // `min(old, new)` bytes, and the two don't overlap.
                unsafe {
                    let q = self.alloc(new);
                    if !q.is_null() {
                        std::ptr::copy_nonoverlapping(p, q, l.size().min(new_size));
                        self.dealloc(p, l);
                    }
                    q
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_reused_and_hold_their_contents() {
        let a = SmallCache;
        let l = Layout::from_size_align(24, 8).unwrap();
        unsafe {
            let p = a.alloc(l);
            a.dealloc(p, l);
            let q = a.alloc(Layout::from_size_align(30, 8).unwrap());
            assert_eq!(p, q, "a freed block of the same size is handed out again");
            for i in 0..30 {
                *q.add(i) = i as u8;
            }
            let r = a.realloc(q, Layout::from_size_align(30, 8).unwrap(), 300);
            assert!((0..30).all(|i| *r.add(i) == i as u8));
            a.dealloc(r, Layout::from_size_align(300, 8).unwrap());
        }
    }
}
