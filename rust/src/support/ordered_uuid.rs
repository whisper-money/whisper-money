//! Version 7 UUIDs that keep their creation order within the process, as PHP's do.
//!
//! `laravel::str::uuid7()` fills the bits after the millisecond at random, so two rows created in
//! the same millisecond sort in random order. Laravel's `HasUuids` gets its UUIDs from ramsey/uuid,
//! whose generator increments the random part instead when the millisecond hasn't changed: a query
//! that orders by another column and leaves ties to the primary key (InnoDB's secondary indexes
//! end with it) returns them in creation order. Give such rows their key from [`ordered_uuid7`].

use std::sync::Mutex;

use laravel::str::Uuid;

/// The last UUID [`ordered_uuid7`] returned, as a number.
static LAST: Mutex<u128> = Mutex::new(0);

/// The low 62 bits of a version 7 UUID: the random bits after the variant.
const RAND_B: u128 = (1 << 62) - 1;

/// A version 7 UUID greater than any this function returned before.
#[must_use]
pub fn ordered_uuid7() -> Uuid {
    let fresh = laravel::str::uuid7().as_u128();
    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let next = if fresh > *last {
        fresh
    } else {
        next_after(*last).unwrap_or(fresh)
    };
    *last = next;

    Uuid::from_u128(next)
}

/// `last` with its random tail incremented, keeping the timestamp, version and variant bits, or
/// `None` when the tail is already at its maximum.
fn next_after(last: u128) -> Option<u128> {
    (last & RAND_B != RAND_B).then(|| last + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_of_the_same_millisecond_keep_their_creation_order() {
        let ids: Vec<Uuid> = (0..1_000).map(|_| ordered_uuid7()).collect();

        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(ids.iter().all(|id| id.get_version_num() == 7));
        // RFC 9562's variant: the two bits above the random tail are `10`.
        assert!(ids.iter().all(|id| id.as_u128() >> 62 & 0b11 == 0b10));
    }

    #[test]
    fn a_full_random_tail_does_not_overflow_into_the_variant() {
        assert_eq!(next_after(RAND_B), None);
        assert_eq!(next_after(5), Some(6));
    }
}
