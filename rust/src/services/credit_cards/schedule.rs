//! `App\Services\CreditCards\StatementSchedule` and `StatementCycle`: the statement cycles of a
//! credit card, monthly or weekly, projected from one anchor closing date and its due date.
//!
//! Every cycle is projected from the anchor itself, never from the cycle before it: chaining month
//! by month would let a closing on the 31st fall to the 28th in February and stay there for good.

use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::StatementFrequency;
use crate::models::CreditCardDetail;

/// One statement: the purchases from the day after the previous closing through its own closing
/// date, both inclusive, charged on its due date. Serializes as PHP's `toArray()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StatementCycle {
    pub period_from: Date,
    pub closing_date: Date,
    pub due_date: Date,
}

impl StatementCycle {
    #[must_use]
    pub fn contains(&self, day: Date) -> bool {
        (self.period_from..=self.closing_date).contains(&day)
    }
}

/// The statement charged next, and whether its amount no longer moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NextPayment {
    pub cycle: StatementCycle,
    pub is_final: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct StatementSchedule {
    closing_anchor: Date,
    due_anchor: Date,
    frequency: StatementFrequency,
}

impl StatementSchedule {
    #[must_use]
    pub const fn new(closing_anchor: Date, due_anchor: Date, frequency: StatementFrequency) -> Self {
        Self {
            closing_anchor,
            due_anchor,
            frequency,
        }
    }

    /// The schedule a card's statement dates project, or `None` while it has none (a card can
    /// carry just a credit limit).
    #[must_use]
    pub fn from_detail(detail: Option<&CreditCardDetail>) -> Option<Self> {
        let detail = detail?;

        Some(Self::new(
            detail.statement_closing_date?,
            detail.payment_due_date?,
            detail.statement_frequency,
        ))
    }

    /// The cycle `offset` cycles away from the anchor one (negative goes back).
    #[must_use]
    pub fn cycle(&self, offset: i64) -> StatementCycle {
        StatementCycle {
            period_from: self.closing_date(offset - 1) + 1.day(),
            closing_date: self.closing_date(offset),
            due_date: self.frequency.add_cycles(self.due_anchor, offset),
        }
    }

    /// The cycle still collecting purchases on `day`: the first one whose closing date is not
    /// before it.
    #[must_use]
    pub fn open_cycle_on(&self, day: Date) -> StatementCycle {
        self.cycle(self.open_offset_on(day))
    }

    /// The last cycle whose closing date is before `day`.
    #[must_use]
    pub fn closed_cycle_before(&self, day: Date) -> StatementCycle {
        self.cycle(self.open_offset_on(day) - 1)
    }

    /// The statement a payment made on `day` pays: the last one closed before it, unless the cycle
    /// closing on `day` is also charged that day, as banks that charge a statement the day it
    /// closes do.
    #[must_use]
    pub fn statement_paid_on(&self, day: Date) -> StatementCycle {
        let open_cycle = self.open_cycle_on(day);
        if open_cycle.due_date <= day {
            return open_cycle;
        }

        self.closed_cycle_before(day)
    }

    /// The statement charged next as of `today`: the oldest closed statement whose due date
    /// (inclusive) hasn't passed, final; once every closed one is past due, the open cycle, still a
    /// running total.
    #[must_use]
    pub fn next_payment_on(&self, today: Date) -> NextPayment {
        let open_offset = self.open_offset_on(today);
        let mut offset = open_offset;
        while today <= self.cycle(offset - 1).due_date {
            offset -= 1;
        }

        NextPayment {
            cycle: self.cycle(offset),
            is_final: offset < open_offset,
        }
    }

    fn closing_date(&self, offset: i64) -> Date {
        self.frequency.add_cycles(self.closing_anchor, offset)
    }

    fn open_offset_on(&self, day: Date) -> i64 {
        let mut offset = self.frequency.approximate_cycles_between(self.closing_anchor, day);
        while self.closing_date(offset) < day {
            offset += 1;
        }
        while self.closing_date(offset - 1) >= day {
            offset -= 1;
        }

        offset
    }
}
