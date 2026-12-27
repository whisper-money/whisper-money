//! The balance each day closed on, worked out from the balance a bank reports after each of its
//! transactions, whatever order the bank lists them in.
//!
//! Banks don't agree on the order: some list a day's transactions oldest first, others newest
//! first, and the dates carry only the day. Each transaction links two balances, the one before it
//! (its balance after, minus its signed amount) and the one after it, so a day's transactions chain
//! from the day's opening balance to its closing one. The closing balance is the end of that chain:
//! the balance after one transaction that no other transaction of the day starts from.
//!
//! A day the chain doesn't settle falls back, in order, to the order its own movements are listed
//! in, then to the order the bank's other days show (its last transaction listed when they run
//! oldest first, its first when newest first), then, for a day whose movements cancel out, to the
//! balance it opened on: the previous day's closing or the next day's opening. A day with a
//! transaction the bank gave no balance after is settled only by the order, and only when that
//! order ends the day on a transaction with a balance. A day none of that settles gets no balance
//! at all rather than a guess.

use std::collections::{BTreeMap, HashMap};

use laravel::time::civil::Date;

/// One settled transaction of the account, amounts in the account's currency's minor units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Movement {
    /// The day the transaction is booked on.
    pub day: Date,
    /// The signed amount: a debit negative.
    pub amount: i64,
    /// The balance the bank reports after it, if it reports one.
    pub balance_after: Option<i64>,
}

/// The order a bank lists a day's transactions in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    OldestFirst,
    NewestFirst,
}

/// What a day's chain of balances says on its own.
enum Chain {
    /// The chain runs from one balance to another: the day closed on `closing`.
    Path { opening: i64, closing: i64 },
    /// The movements cancel out: the day closed on the balance it opened on, one of `balances`.
    Cycle { balances: Vec<i64> },
    /// Movements are missing, or don't link up.
    Broken,
}

/// One day's movements, as the bank listed them.
struct Day {
    day: Date,
    /// `(balance before, balance after)` of each movement with a balance, in the order listed.
    links: Vec<(i64, i64)>,
    /// Whether a movement of the day has no balance after.
    has_unknown: bool,
    /// Whether the movements listed first and last have a balance after.
    first_known: bool,
    last_known: bool,
    chain: Chain,
    order: Option<Order>,
}

impl Day {
    fn new(day: Date, listed: &[&Movement]) -> Self {
        let links: Vec<(i64, i64)> = listed
            .iter()
            .filter_map(|movement| movement.balance_after.map(|after| (after - movement.amount, after)))
            .collect();
        let known = |movement: Option<&&Movement>| movement.is_some_and(|movement| movement.balance_after.is_some());

        Self {
            day,
            chain: chain(&links),
            order: order_listed(&links),
            has_unknown: links.len() < listed.len(),
            first_known: known(listed.first()),
            last_known: known(listed.last()),
            links,
        }
    }

    /// The day's closing balance, given the order the bank's days show and its neighbours.
    fn closing(&self, listing: Option<Order>, previous: Option<i64>, next: Option<&Day>) -> Option<i64> {
        if let Chain::Path { closing, .. } = self.chain
            && !self.has_unknown
        {
            return Some(closing);
        }
        if let Some(order) = self.order.or(listing) {
            return self.booked_last(order);
        }
        match &self.chain {
            Chain::Cycle { balances } if !self.has_unknown => opening_from_neighbours(balances, previous, next),
            _ => None,
        }
    }

    /// The balance after the transaction booked last, by the order the bank lists in.
    fn booked_last(&self, order: Order) -> Option<i64> {
        match order {
            Order::OldestFirst if self.last_known => self.links.last().map(|link| link.1),
            Order::NewestFirst if self.first_known => self.links.first().map(|link| link.1),
            _ => None,
        }
    }
}

/// The closing balance of every day `movements` settle, by day in ascending order. `movements`
/// are the account's settled transactions in the order the bank listed them, across every page,
/// each listed once.
#[must_use]
pub fn closing_balances(movements: &[Movement]) -> Vec<(Date, i64)> {
    let mut by_day: BTreeMap<Date, Vec<&Movement>> = BTreeMap::new();
    for movement in movements {
        by_day.entry(movement.day).or_default().push(movement);
    }
    let days: Vec<Day> = by_day.iter().map(|(day, listed)| Day::new(*day, listed)).collect();
    let listing = listing_order(&days);

    let mut closings = Vec::new();
    let mut previous = None;
    for (index, day) in days.iter().enumerate() {
        let closing = day.closing(listing, previous, days.get(index + 1));
        closings.extend(closing.map(|closing| (day.day, closing)));
        // A day left unsettled says nothing about how the next one opened.
        previous = closing;
    }

    closings
}

/// The chain a day's links form, each an edge from the balance before a movement to the balance
/// after it. A path from one balance to another has a single start and a single end; a cycle, none.
fn chain(links: &[(i64, i64)]) -> Chain {
    if links.is_empty() || !is_connected(links) {
        return Chain::Broken;
    }
    let mut net: HashMap<i64, i64> = HashMap::new();
    for (before, after) in links {
        *net.entry(*after).or_default() += 1;
        *net.entry(*before).or_default() -= 1;
    }
    let ends: Vec<(i64, i64)> = net
        .iter()
        .filter(|(_, net)| **net != 0)
        .map(|(balance, net)| (*balance, *net))
        .collect();
    match ends.as_slice() {
        // Movements that leave the balance as it was, such as one of no amount.
        [] if net.len() == 1 => Chain::Path {
            opening: links[0].1,
            closing: links[0].1,
        },
        [] => {
            let mut balances: Vec<i64> = net.into_keys().collect();
            balances.sort_unstable();
            Chain::Cycle { balances }
        }
        [(closing, 1), (opening, -1)] | [(opening, -1), (closing, 1)] => Chain::Path {
            opening: *opening,
            closing: *closing,
        },
        _ => Chain::Broken,
    }
}

/// Whether every link of the day connects to the others through shared balances.
fn is_connected(links: &[(i64, i64)]) -> bool {
    let mut group: HashMap<i64, i64> = HashMap::new();
    for (before, after) in links {
        let before = root(&mut group, *before);
        let after = root(&mut group, *after);
        group.insert(before, after);
    }
    let balances: Vec<i64> = group.keys().copied().collect();
    let mut roots = balances.into_iter().map(|balance| root(&mut group, balance));
    let first = roots.next();

    roots.all(|root| Some(root) == first)
}

/// The balance that stands for the group `balance` belongs to, in a union-find over balances.
fn root(group: &mut HashMap<i64, i64>, balance: i64) -> i64 {
    let parent = *group.entry(balance).or_insert(balance);
    if parent == balance {
        return balance;
    }
    let top = root(group, parent);
    group.insert(balance, top);

    top
}

/// The order a day's links are listed in, when each picks up where its neighbour left off in one
/// direction only: a movement and its reversal read the same both ways.
fn order_listed(links: &[(i64, i64)]) -> Option<Order> {
    if links.len() < 2 {
        return None;
    }
    let oldest_first = links.windows(2).all(|pair| pair[0].1 == pair[1].0);
    let newest_first = links.windows(2).all(|pair| pair[1].1 == pair[0].0);
    match (oldest_first, newest_first) {
        (true, false) => Some(Order::OldestFirst),
        (false, true) => Some(Order::NewestFirst),
        _ => None,
    }
}

/// The order every day whose order shows agrees on, if any day shows one and none disagrees.
fn listing_order(days: &[Day]) -> Option<Order> {
    let mut shown = days.iter().filter_map(|day| day.order);
    let first = shown.next()?;

    shown.all(|order| order == first).then_some(first)
}

/// The balance a day whose movements cancel out opened, and so closed, on: the previous day's
/// closing, or the next day's opening, when it is one of the day's balances and they don't disagree.
fn opening_from_neighbours(balances: &[i64], previous: Option<i64>, next: Option<&Day>) -> Option<i64> {
    let next_opening = next.and_then(|next| match next.chain {
        Chain::Path { opening, .. } if !next.has_unknown => Some(opening),
        _ => None,
    });
    let candidates: Vec<i64> = [previous, next_opening]
        .into_iter()
        .flatten()
        .filter(|balance| balances.contains(balance))
        .collect();
    match candidates.as_slice() {
        [only] => Some(*only),
        [first, second] if first == second => Some(*first),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(day: i8) -> Date {
        Date::new(2025, 1, day).expect("a date")
    }

    fn movement(day: i8, amount: i64, balance_after: i64) -> Movement {
        Movement {
            day: date(day),
            amount,
            balance_after: Some(balance_after),
        }
    }

    fn unknown(day: i8, amount: i64) -> Movement {
        Movement {
            day: date(day),
            amount,
            balance_after: None,
        }
    }

    fn closed(day: i8, closing: i64) -> (Date, i64) {
        (date(day), closing)
    }

    #[test]
    fn a_day_listed_oldest_first_closes_on_its_last_transaction() {
        let movements = [movement(15, -50, 950), movement(15, -30, 920)];

        assert_eq!(closing_balances(&movements), [closed(15, 920)]);
    }

    #[test]
    fn a_day_listed_newest_first_closes_on_its_first_transaction() {
        let movements = [movement(15, -30, 920), movement(15, -50, 950), movement(15, 100, 1000)];

        assert_eq!(closing_balances(&movements), [closed(15, 920)]);
    }

    #[test]
    fn a_day_listed_in_no_order_closes_on_the_end_of_its_chain() {
        let movements = [movement(15, -50, 950), movement(15, 10, 930), movement(15, -30, 920)];

        assert_eq!(closing_balances(&movements), [closed(15, 930)]);
    }

    #[test]
    fn a_movement_of_no_amount_closes_on_its_balance() {
        assert_eq!(closing_balances(&[movement(15, 0, 1000)]), [closed(15, 1000)]);
    }

    #[test]
    fn a_repeated_amount_still_chains() {
        let movements = [movement(15, -10, 980), movement(15, -10, 1000), movement(15, -10, 990)];

        assert_eq!(closing_balances(&movements), [closed(15, 980)]);
    }

    #[test]
    fn a_day_whose_movements_cancel_out_follows_the_order_the_other_days_show() {
        let newest_first = [
            movement(16, -5, 1015),
            movement(16, 20, 1020),
            movement(15, -10, 1000),
            movement(15, 10, 1010),
        ];
        let oldest_first = [
            movement(15, 10, 1010),
            movement(15, -10, 1000),
            movement(16, 20, 1020),
            movement(16, -5, 1015),
        ];

        assert_eq!(closing_balances(&newest_first), [closed(15, 1000), closed(16, 1015)]);
        assert_eq!(closing_balances(&oldest_first), [closed(15, 1000), closed(16, 1015)]);
    }

    #[test]
    fn a_day_whose_movements_cancel_out_follows_its_own_order() {
        let movements = [movement(15, 30, 1030), movement(15, -10, 1020), movement(15, -20, 1000)];

        assert_eq!(closing_balances(&movements), [closed(15, 1000)]);
    }

    #[test]
    fn a_day_whose_movements_cancel_out_closes_on_the_previous_days_closing() {
        let movements = [movement(14, -10, 1000), movement(15, 10, 1010), movement(15, -10, 1000)];

        assert_eq!(closing_balances(&movements), [closed(14, 1000), closed(15, 1000)]);
    }

    #[test]
    fn a_day_whose_movements_cancel_out_with_nothing_around_it_gets_no_balance() {
        let movements = [movement(15, 10, 1010), movement(15, -10, 1000)];

        assert_eq!(closing_balances(&movements), []);
    }

    #[test]
    fn a_day_with_a_gap_in_its_chain_gets_no_balance_unless_the_order_shows() {
        let gap = [movement(15, -50, 950), movement(15, -30, 800)];
        let mut ordered = vec![movement(14, -1, 1000), movement(14, -1, 999)];
        ordered.extend(gap.clone());

        assert_eq!(closing_balances(&gap), []);
        assert_eq!(closing_balances(&ordered), [closed(14, 999), closed(15, 800)]);
    }

    #[test]
    fn days_that_disagree_on_the_order_settle_no_broken_day() {
        let movements = [
            movement(14, -1, 1000),
            movement(14, -1, 999),
            movement(16, -1, 500),
            movement(16, -1, 501),
            movement(15, -50, 950),
            movement(15, -30, 800),
        ];

        assert_eq!(closing_balances(&movements), [closed(14, 999), closed(16, 500)]);
    }

    #[test]
    fn a_day_with_a_movement_without_a_balance_needs_the_order_to_end_on_one_with_a_balance() {
        let alone = [movement(15, -50, 950), unknown(15, -30)];
        let ends_unknown = [
            movement(14, -1, 1000),
            movement(14, -1, 999),
            movement(15, -49, 950),
            unknown(15, -30),
        ];
        let ends_known = [
            movement(14, -1, 1000),
            movement(14, -1, 999),
            unknown(15, -30),
            movement(15, -49, 920),
        ];

        assert_eq!(closing_balances(&alone), []);
        assert_eq!(closing_balances(&ends_unknown), [closed(14, 999)]);
        assert_eq!(closing_balances(&ends_known), [closed(14, 999), closed(15, 920)]);
    }
}
