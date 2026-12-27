//! How much memory each traced request and job takes, which Sentry's Rust SDK has no profiler for.
//!
//! [`CountingAllocator`] counts, per thread, the bytes handed out and given back. [`MemoryUsage`]
//! reads those counts each time a span of the transaction is entered and exited (tokio re-enters it
//! on every poll, on whichever thread runs it, and tasks spawned with it enter it on theirs) and adds
//! up what happened in between. Memory is counted where it is freed, so what another task frees of
//! the transaction's, or it of another's, makes the figures close rather than exact.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};

use sentry::integrations::tracing::SpanLayer;
use sentry::{Hub, Transaction, TransactionOrSpan};
use tracing::Subscriber;
use tracing::span::{Attributes, Id, Record};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::{LookupSpan, SpanRef};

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
    // Never gone: the cells have no destructor, so reading them registers none from inside the
    // allocator, which would allocate.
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

    /// Counted as the old block freed and a new one handed out, grown in place or not: the moment
    /// both are held never reaches the peak.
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

/// The SDK's `SpanLayer`, which also adds `memory.allocated_bytes` and `memory.peak_bytes` to each
/// transaction.
///
/// It measures strictly inside what `SpanLayer` does on enter and exit: what that allocates for the
/// span's hub on enter and frees on exit would otherwise lower the held memory on every poll.
pub struct MemoryUsage(pub SpanLayer);

/// A transaction's totals so far, kept in its root span.
struct Usage {
    transaction: Transaction,
    allocated: u64,
    live: i64,
    peak: i64,
}

/// A span this thread entered, under the root it is measured for. Only the first of a root's spans
/// a thread enters measures (`entered_at`): the others are already inside its window.
struct Entered {
    span: Id,
    root: Id,
    entered_at: Option<Snapshot>,
}

thread_local! {
    static ENTERED: RefCell<Vec<Entered>> = const { RefCell::new(Vec::new()) };
}

impl<S> Layer<S> for MemoryUsage
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        self.0.on_new_span(attributes, id, ctx);
    }

    fn on_record(&self, span: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        self.0.on_record(span, values, ctx);
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        self.0.on_enter(id, ctx.clone());

        if let Some(root) = ctx.span(id).and_then(measured_root) {
            let _ = ENTERED.try_with(|entered| {
                let mut entered = entered.borrow_mut();
                let first = !entered.iter().any(|span| span.root == root);
                // Pushed before reading the counts, so its own allocation isn't the span's.
                entered.push(Entered {
                    span: id.clone(),
                    root,
                    entered_at: None,
                });
                if first && let (Some(last), Some(now)) = (entered.last_mut(), snapshot()) {
                    last.entered_at = Some(now);
                    set_high(now.live);
                }
            });
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        if let Some(now) = snapshot()
            && let Ok(Some(Entered {
                root,
                entered_at: Some(entered_at),
                ..
            })) = ENTERED.try_with(|entered| {
                let mut entered = entered.borrow_mut();
                let position = entered.iter().rposition(|span| span.span == *id)?;
                Some(entered.remove(position))
            })
        {
            // Whatever else is measured on this thread keeps its own high mark.
            set_high(entered_at.high.max(now.high));
            if let Some(root) = ctx.span(&root)
                && let Some(usage) = root.extensions_mut().get_mut::<Usage>()
            {
                usage.add(entered_at, now);
            }
        }

        self.0.on_exit(id, ctx);
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(&id)
            && let Some(usage) = span.extensions_mut().remove::<Usage>()
        {
            usage.transaction.set_data(ALLOCATED_BYTES, usage.allocated.into());
            usage.transaction.set_data(PEAK_BYTES, usage.peak.into());
        }

        self.0.on_close(id, ctx);
    }
}

impl Usage {
    /// What one thread did between entering and leaving the transaction.
    fn add(&mut self, entered_at: Snapshot, now: Snapshot) {
        self.allocated = self
            .allocated
            .saturating_add(now.allocated.wrapping_sub(entered_at.allocated));
        self.peak = self
            .peak
            .max(self.live.saturating_add(now.high.wrapping_sub(entered_at.live)));
        self.live = self.live.saturating_add(now.live.wrapping_sub(entered_at.live));
    }
}

/// The root of the span, when it is a transaction: its first enter is when `SpanLayer` has just made
/// the transaction the hub's current span.
fn measured_root<S>(span: SpanRef<'_, S>) -> Option<Id>
where
    S: for<'a> LookupSpan<'a>,
{
    let mut root = span;
    while let Some(parent) = root.parent() {
        root = parent;
    }
    let mut extensions = root.extensions_mut();
    if extensions.get_mut::<Usage>().is_none() {
        let TransactionOrSpan::Transaction(transaction) = Hub::current().configure_scope(|scope| scope.get_span())?
        else {
            return None;
        };
        extensions.insert(Usage {
            transaction,
            allocated: 0,
            live: 0,
            peak: 0,
        });
    }

    Some(root.id())
}
