//! How much memory each traced request and job takes, which Sentry's Rust SDK has no profiler for.
//!
//! [`CountingAllocator`] counts, per thread, the bytes handed out and given back. [`MemoryUsage`]
//! reads those counts each time a transaction's span is entered and exited (tokio re-enters it on
//! every poll, on whichever thread runs it) and adds up what happened in between. What another task
//! frees of the span's memory, or the span of another's, counts where it is freed: the figures are
//! close, not exact.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use sentry::{Hub, Transaction, TransactionOrSpan};
use tracing::Subscriber;
use tracing::span::Id;
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

/// The span data the totals are sent as, both in bytes.
pub const ALLOCATED_BYTES: &str = "memory.allocated_bytes";
pub const PEAK_BYTES: &str = "memory.peak_bytes";

/// The system allocator, counting. It never allocates or locks itself: the counters are plain
/// thread-local cells.
pub struct CountingAllocator;

thread_local! {
    static COUNTS: Counts = const {
        Counts { allocated: Cell::new(0), live: Cell::new(0), high: Cell::new(0) }
    };
}

/// What this thread allocated in all, how much of it is still held (less what it freed of other
/// threads' memory, so it can go below zero) and the most it held since [`MemoryUsage`] last
/// reset it.
struct Counts {
    allocated: Cell<u64>,
    live: Cell<i64>,
    high: Cell<i64>,
}

#[derive(Clone, Copy, Default)]
struct Snapshot {
    allocated: u64,
    live: i64,
    high: i64,
}

impl Counts {
    fn grew(&self, bytes: usize) {
        self.allocated.set(self.allocated.get().wrapping_add(bytes as u64));
        let live = self.live.get().wrapping_add(bytes as i64);
        self.live.set(live);
        if live > self.high.get() {
            self.high.set(live);
        }
    }

    fn shrank(&self, bytes: usize) {
        self.live.set(self.live.get().wrapping_sub(bytes as i64));
    }
}

fn counted(change: impl FnOnce(&Counts)) {
    // Gone only while the thread ends, when nothing is being measured.
    let _ = COUNTS.try_with(change);
}

fn snapshot() -> Option<Snapshot> {
    COUNTS
        .try_with(|counts| Snapshot {
            allocated: counts.allocated.get(),
            live: counts.live.get(),
            high: counts.high.get(),
        })
        .ok()
}

fn set_high(high: i64) {
    counted(|counts| counts.high.set(high));
}

// SAFETY: every call goes to `System` unchanged; the counting around it doesn't allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            counted(|counts| counts.grew(layout.size()));
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            counted(|counts| counts.grew(layout.size()));
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(pointer, layout) };
        counted(|counts| counts.shrank(layout.size()));
    }

    /// Counted as a new block and the old one freed, which is what it costs when it moves.
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            counted(|counts| {
                counts.shrank(layout.size());
                counts.grew(new_size);
            });
        }
        moved
    }
}

/// Adds `memory.allocated_bytes` and `memory.peak_bytes` to every transaction.
///
/// It goes after the SDK's `SpanLayer` (`SpanLayer::new().and_then(MemoryUsage)`): that one makes
/// the span's transaction the hub's current span when it is entered, where this finds it.
pub struct MemoryUsage;

/// A transaction's totals so far, kept in its span.
struct Usage {
    transaction: Transaction,
    /// Times the span is entered on the thread running it now: only the outermost enter counts.
    depth: u32,
    entered_at: Snapshot,
    allocated: u64,
    live: i64,
    peak: i64,
}

impl<S> Layer<S> for MemoryUsage
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut extensions = span.extensions_mut();
        if extensions.get_mut::<Usage>().is_none() {
            // A transaction has no parent; a span without one may still be outside it.
            if span.parent().is_some() {
                return;
            }
            let Some(transaction) = current_transaction() else {
                return;
            };
            extensions.insert(Usage {
                transaction,
                depth: 0,
                entered_at: Snapshot::default(),
                allocated: 0,
                live: 0,
                peak: 0,
            });
        }
        let (Some(usage), Some(now)) = (extensions.get_mut::<Usage>(), snapshot()) else {
            return;
        };

        usage.depth += 1;
        if usage.depth == 1 {
            usage.entered_at = now;
            set_high(now.live);
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        let mut extensions = span.extensions_mut();
        let (Some(usage), Some(now)) = (extensions.get_mut::<Usage>(), snapshot()) else {
            return;
        };

        usage.depth = usage.depth.saturating_sub(1);
        if usage.depth > 0 {
            return;
        }
        let entered_at = usage.entered_at;
        usage.allocated = usage
            .allocated
            .wrapping_add(now.allocated.wrapping_sub(entered_at.allocated));
        usage.peak = usage.peak.max(usage.live + now.high.wrapping_sub(entered_at.live));
        usage.live += now.live.wrapping_sub(entered_at.live);
        // Whatever else is measured on this thread keeps its own high mark.
        set_high(entered_at.high.max(now.high));

        // Sent with the last exit, before the span closes and the transaction is finished.
        usage.transaction.set_data(ALLOCATED_BYTES, usage.allocated.into());
        usage.transaction.set_data(PEAK_BYTES, usage.peak.into());
    }
}

/// The transaction the span just entered stands for. One Sentry doesn't keep ignores its data.
fn current_transaction() -> Option<Transaction> {
    match Hub::current().configure_scope(|scope| scope.get_span())? {
        TransactionOrSpan::Transaction(transaction) => Some(transaction),
        TransactionOrSpan::Span(_) => None,
    }
}
