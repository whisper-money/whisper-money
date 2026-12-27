//! The balance each day closed on, worked out from the balance a bank reports after each of its
//! transactions, whatever order the bank lists them in.
//!
//! Banks don't agree on the order: some list a day's transactions oldest first, others newest
//! first, and the dates carry only the day. Each transaction links two balances, the one before it
//! (its balance after, minus its signed amount) and the one after it, so a day's transactions chain
//! from the day's opening balance to its closing one. The closing balance is the end of that chain:
//! the balance after one transaction that no other transaction of the day starts from.
//!
//! A day whose chain has no single end (its movements cancel out, or some are missing) falls back,
//! in order, to the order the bank's other days show (its last transaction listed when they run
//! oldest first, its first when newest first), then to the neighbouring days: a day whose movements
//! cancel out closes on the balance it opened on, the previous day's closing. A day none of that
//! settles gets no balance at all rather than a guess.

use std::collections::{BTreeMap, HashMap};

/// One transaction the bank reported a balance after, in the account's currency's minor units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Movement {
    /// The day the transaction is booked on, as the bank wrote it.
    pub day: String,
    /// The signed amount: a debit negative.
    pub amount: i64,
    /// The balance the bank reports after it.
    pub balance_after: i64,
}

impl Movement {
    fn balance_before(&self) -> i64 {
        self.balance_after - self.amount
    }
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
    Path {
        opening: i64,
        closing: i64,
        order: Option<Order>,
    },
    /// The movements cancel out: the day closed on the balance it opened on, one of `balances`.
    Cycle { balances: Vec<i64> },
    /// Movements are missing, or don't link up.
    Broken,
}

/// The closing balance of every day `movements` settle, by day in ascending order. `movements`
/// are in the order the bank listed them, across every page.
#[must_use]
pub fn closing_balances(movements: &[Movement]) -> Vec<(String, i64)> {
    let mut days: BTreeMap<&str, Vec<&Movement>> = BTreeMap::new();
    for movement in movements {
        days.entry(movement.day.as_str()).or_default().push(movement);
    }
    let chains: Vec<(&str, &[&Movement], Chain)> = days
        .iter()
        .map(|(day, listed)| (*day, listed.as_slice(), chain(listed)))
        .collect();
    let order = listing_order(&chains);

    let mut closings: Vec<(String, i64)> = Vec::new();
    let mut previous: Option<i64> = None;
    for (index, (day, listed, chain)) in chains.iter().enumerate() {
        let closing = match chain {
            Chain::Path { closing, .. } => Some(*closing),
            _ => match order {
                Some(Order::OldestFirst) => listed.last().map(|movement| movement.balance_after),
                Some(Order::NewestFirst) => listed.first().map(|movement| movement.balance_after),
                None => match chain {
                    Chain::Cycle { balances } => opening_from_neighbours(balances, previous, chains.get(index + 1)),
                    _ => None,
                },
            },
        };
        if let Some(closing) = closing {
            closings.push(((*day).to_owned(), closing));
        }
        // A day left unsettled says nothing about how the next one opened.
        previous = closing;
    }

    closings
}

/// The chain a day's movements form: each one an edge from the balance before it to the balance
/// after it. A path from one balance to another has a single start and a single end; a cycle, none.
fn chain(listed: &[&Movement]) -> Chain {
    let mut net: HashMap<i64, i64> = HashMap::new();
    for movement in listed {
        *net.entry(movement.balance_after).or_default() += 1;
        *net.entry(movement.balance_before()).or_default() -= 1;
    }
    if !is_connected(listed) {
        return Chain::Broken;
    }
    let ends: Vec<(i64, i64)> = net
        .iter()
        .filter(|(_, net)| **net != 0)
        .map(|(balance, net)| (*balance, *net))
        .collect();
    match ends.as_slice() {
        // Movements that leave the balance as it was, such as one of no amount.
        [] if net.len() == 1 => {
            let balance = listed[0].balance_after;
            Chain::Path {
                opening: balance,
                closing: balance,
                order: None,
            }
        }
        [] => {
            let mut balances: Vec<i64> = net.into_keys().collect();
            balances.sort_unstable();
            Chain::Cycle { balances }
        }
        [(first, 1), (second, -1)] | [(second, -1), (first, 1)] => Chain::Path {
            opening: *second,
            closing: *first,
            order: order_listed(listed),
        },
        _ => Chain::Broken,
    }
}

/// Whether every movement of the day links up with the others through shared balances.
fn is_connected(listed: &[&Movement]) -> bool {
    let mut group: HashMap<i64, i64> = HashMap::new();
    for movement in listed {
        let before = root(&mut group, movement.balance_before());
        let after = root(&mut group, movement.balance_after);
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

/// The order a day's movements are listed in, when each one picks up where its neighbour left off.
fn order_listed(listed: &[&Movement]) -> Option<Order> {
    let pairs = || listed.windows(2).map(|pair| (pair[0], pair[1]));
    if listed.len() < 2 {
        None
    } else if pairs().all(|(earlier, later)| earlier.balance_after == later.balance_before()) {
        Some(Order::OldestFirst)
    } else if pairs().all(|(earlier, later)| later.balance_after == earlier.balance_before()) {
        Some(Order::NewestFirst)
    } else {
        None
    }
}

/// The order every day whose order shows agrees on, if any day shows one and none disagrees.
fn listing_order(chains: &[(&str, &[&Movement], Chain)]) -> Option<Order> {
    let mut shown = chains.iter().filter_map(|(_, _, chain)| match chain {
        Chain::Path { order, .. } => *order,
        _ => None,
    });
    let first = shown.next()?;

    shown.all(|order| order == first).then_some(first)
}

/// The balance a day whose movements cancel out opened, and so closed, on: the previous day's
/// closing, or the next day's opening, when it is one of the day's balances and they don't disagree.
fn opening_from_neighbours(
    balances: &[i64],
    previous: Option<i64>,
    next: Option<&(&str, &[&Movement], Chain)>,
) -> Option<i64> {
    let next_opening = match next {
        Some((_, _, Chain::Path { opening, .. })) => Some(*opening),
        _ => None,
    };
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

    fn movement(day: &str, amount: i64, balance_after: i64) -> Movement {
        Movement {
            day: day.to_owned(),
            amount,
            balance_after,
        }
    }

    fn day(day: &str, closing: i64) -> (String, i64) {
        (day.to_owned(), closing)
    }

    #[test]
    fn a_day_listed_oldest_first_closes_on_its_last_transaction() {
        let movements = [movement("2025-01-15", -50, 950), movement("2025-01-15", -30, 920)];

        assert_eq!(closing_balances(&movements), [day("2025-01-15", 920)]);
    }

    #[test]
    fn a_day_listed_newest_first_closes_on_its_first_transaction() {
        let movements = [
            movement("2025-01-15", -30, 920),
            movement("2025-01-15", -50, 950),
            movement("2025-01-15", 100, 1000),
        ];

        assert_eq!(closing_balances(&movements), [day("2025-01-15", 920)]);
    }

    #[test]
    fn a_day_listed_in_no_order_closes_on_the_end_of_its_chain() {
        let movements = [
            movement("2025-01-15", -50, 950),
            movement("2025-01-15", 10, 930),
            movement("2025-01-15", -30, 920),
        ];

        assert_eq!(closing_balances(&movements), [day("2025-01-15", 930)]);
    }

    #[test]
    fn a_day_whose_movements_cancel_out_follows_the_order_the_other_days_show() {
        let newest_first = [
            movement("2025-01-16", -5, 1015),
            movement("2025-01-16", 20, 1020),
            movement("2025-01-15", -10, 1000),
            movement("2025-01-15", 10, 1010),
        ];
        let oldest_first = [
            movement("2025-01-15", 10, 1010),
            movement("2025-01-15", -10, 1000),
            movement("2025-01-16", 20, 1020),
            movement("2025-01-16", -5, 1015),
        ];

        assert_eq!(
            closing_balances(&newest_first),
            [day("2025-01-15", 1000), day("2025-01-16", 1015)]
        );
        assert_eq!(
            closing_balances(&oldest_first),
            [day("2025-01-15", 1000), day("2025-01-16", 1015)]
        );
    }

    #[test]
    fn a_day_whose_movements_cancel_out_closes_on_the_previous_days_closing() {
        let movements = [
            movement("2025-01-14", -10, 1000),
            movement("2025-01-15", 10, 1010),
            movement("2025-01-15", -10, 1000),
        ];

        assert_eq!(
            closing_balances(&movements),
            [day("2025-01-14", 1000), day("2025-01-15", 1000)]
        );
    }

    #[test]
    fn a_day_whose_movements_cancel_out_with_nothing_around_it_gets_no_balance() {
        let movements = [movement("2025-01-15", 10, 1010), movement("2025-01-15", -10, 1000)];

        assert_eq!(closing_balances(&movements), []);
    }

    #[test]
    fn a_day_with_a_gap_in_its_chain_gets_no_balance_unless_the_order_shows() {
        let gap = [movement("2025-01-15", -50, 950), movement("2025-01-15", -30, 800)];
        let mut ordered = vec![movement("2025-01-14", -1, 1000), movement("2025-01-14", -1, 999)];
        ordered.extend(gap.clone());

        assert_eq!(closing_balances(&gap), []);
        assert_eq!(
            closing_balances(&ordered),
            [day("2025-01-14", 999), day("2025-01-15", 800)]
        );
    }

    #[test]
    fn days_that_disagree_on_the_order_settle_no_broken_day() {
        let movements = [
            movement("2025-01-14", -1, 1000),
            movement("2025-01-14", -1, 999),
            movement("2025-01-16", -1, 500),
            movement("2025-01-16", -1, 501),
            movement("2025-01-15", -50, 950),
            movement("2025-01-15", -30, 800),
        ];

        assert_eq!(
            closing_balances(&movements),
            [day("2025-01-14", 999), day("2025-01-16", 500)]
        );
    }

    #[test]
    fn a_movement_of_no_amount_closes_on_its_balance() {
        assert_eq!(
            closing_balances(&[movement("2025-01-15", 0, 1000)]),
            [day("2025-01-15", 1000)]
        );
    }

    #[test]
    fn a_repeated_amount_still_chains() {
        let movements = [
            movement("2025-01-15", -10, 980),
            movement("2025-01-15", -10, 1000),
            movement("2025-01-15", -10, 990),
        ];

        assert_eq!(closing_balances(&movements), [day("2025-01-15", 980)]);
    }
}
