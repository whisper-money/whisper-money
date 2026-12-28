//! PHP's global Mersenne Twister, behind `mt_srand()`, `mt_rand()`, `rand()` and `array_rand()`.
//!
//! The seeded accounts draw every amount, date and label from it. Ported draw for draw, so a reset
//! seeded the same way writes the same rows as PHP's: that is what the cross-check against PHP
//! replays.

/// PHP's global generator as a service. Unseeded, as in production, a command draws from fresh
/// randomness, as PHP's first `rand()` does; a test swaps in [`RandomSource::seeded`] to draw what PHP
/// drew after `mt_srand($seed)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RandomSource {
    seed: Option<u32>,
}

impl RandomSource {
    /// What `mt_srand($seed)` leaves.
    #[must_use]
    pub const fn seeded(seed: u32) -> Self {
        Self { seed: Some(seed) }
    }

    /// A generator to draw a command's numbers from.
    ///
    /// # Errors
    ///
    /// When the system has no randomness to seed it with.
    pub fn generator(self) -> laravel::Result<MtRand> {
        match self.seed {
            Some(seed) => Ok(MtRand::seeded(seed)),
            None => MtRand::from_entropy(),
        }
    }
}

#[laravel::container::singleton]
async fn random_source() -> laravel::Result<RandomSource> {
    Ok(RandomSource::default())
}

/// The generator's state: `ext/random`'s `php_random_status_state_mt19937` in `MT_RAND_MT19937`
/// mode, which is the reference MT19937.
pub struct MtRand {
    state: [u32; 624],
    next: usize,
}

const N: usize = 624;
const M: usize = 397;

impl MtRand {
    /// `mt_srand($seed)`.
    #[must_use]
    pub fn seeded(seed: u32) -> Self {
        let mut state = [0_u32; N];
        state[0] = seed;
        for index in 1..N {
            let previous = state[index - 1];
            // `index` is below 624, so it always fits.
            #[allow(clippy::cast_possible_truncation)]
            let offset = index as u32;
            state[index] = 1_812_433_253_u32
                .wrapping_mul(previous ^ (previous >> 30))
                .wrapping_add(offset);
        }
        let mut generator = Self { state, next: N };
        generator.reload();
        generator
    }

    /// A generator seeded the way PHP seeds one nobody called `mt_srand()` on: from the system's
    /// randomness.
    ///
    /// # Errors
    ///
    /// When the system has no randomness to give.
    pub fn from_entropy() -> laravel::Result<Self> {
        let mut seed = [0_u8; 4];
        getrandom::fill(&mut seed).map_err(|error| laravel::Error::msg(error.to_string()))?;
        Ok(Self::seeded(u32::from_le_bytes(seed)))
    }

    fn reload(&mut self) {
        let twist = |m: u32, u: u32, v: u32| {
            m ^ (((u & 0x8000_0000) | (v & 0x7fff_ffff)) >> 1) ^ ((v & 1).wrapping_neg() & 0x9908_b0df)
        };
        for index in 0..N {
            let (u, v) = (self.state[index], self.state[(index + 1) % N]);
            self.state[index] = twist(self.state[(index + M) % N], u, v);
        }
        self.next = 0;
    }

    /// `php_mt_rand()`: the next 32 tempered bits.
    fn next_u32(&mut self) -> u32 {
        if self.next == N {
            self.reload();
        }
        let mut value = self.state[self.next];
        self.next += 1;
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c_5680;
        value ^= (value << 15) & 0xefc6_0000;
        value ^ (value >> 18)
    }

    /// `mt_rand()` with no bounds: 31 random bits.
    pub fn mt_rand(&mut self) -> i64 {
        i64::from(self.next_u32() >> 1)
    }

    /// `rand($min, $max)`: a uniform integer between both, either way round, drawn as
    /// `php_random_range()` draws it (one draw even when they are equal).
    pub fn rand(&mut self, min: i64, max: i64) -> i64 {
        let (min, max) = if max < min { (max, min) } else { (min, max) };
        // Two's complement, as PHP subtracts them as unsigned longs.
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap)]
        let spread = (max as u64).wrapping_sub(min as u64);
        let offset = match u32::try_from(spread) {
            Ok(spread) => u64::from(self.range32(spread)),
            Err(_) => self.range64(spread),
        };
        #[allow(clippy::cast_possible_wrap)]
        min.wrapping_add(offset as i64)
    }

    /// `array_rand($list)` over a list without holes: the index of one of its `len` items.
    ///
    /// # Panics
    ///
    /// When the list is empty, where PHP throws.
    pub fn pick(&mut self, len: usize) -> usize {
        assert!(len > 0, "array_rand() needs a non-empty array");
        let last = i64::try_from(len - 1).expect("a list's length fits an i64");
        usize::try_from(self.rand(0, last)).expect("the index is between 0 and the last one")
    }

    fn range32(&mut self, spread: u32) -> u32 {
        let mut result = self.next_u32();
        if spread == u32::MAX {
            return result;
        }
        let span = spread + 1;
        if span & (span - 1) == 0 {
            return result & (span - 1);
        }
        let limit = u32::MAX - (u32::MAX % span) - 1;
        while result > limit {
            result = self.next_u32();
        }
        result % span
    }

    fn range64(&mut self, spread: u64) -> u64 {
        let mut draw = || u64::from(self.next_u32()) | (u64::from(self.next_u32()) << 32);
        let mut result = draw();
        if spread == u64::MAX {
            return result;
        }
        let span = spread + 1;
        if span & (span - 1) == 0 {
            return result & (span - 1);
        }
        let limit = u64::MAX - (u64::MAX % span) - 1;
        while result > limit {
            result = draw();
        }
        result % span
    }
}

#[cfg(test)]
mod tests {
    use super::MtRand;

    /// What PHP 8.5 printed for `mt_srand(1)` followed by `mt_rand()` and these `rand()` calls.
    #[test]
    fn it_draws_what_php_draws() {
        let mut generator = MtRand::seeded(1);
        assert_eq!(generator.mt_rand(), 895_547_922);
        assert_eq!(generator.rand(1, 100), 40);
        assert_eq!(generator.rand(-15_000, -8_000), -14_780);
        assert_eq!(generator.rand(5, 5), 5);
        assert_eq!(generator.rand(10, 1), 4);
        assert_eq!(generator.pick(3), 1);
        assert_eq!(generator.rand(0, 4_294_967_295), 1_298_508_491);
        assert_eq!(generator.rand(0, 4_294_967_296 * 3), 12_670_677_014);

        let mut generator = MtRand::seeded(20_261_220);
        let draws: Vec<i64> = (0..8).map(|_| generator.rand(0, 99)).collect();
        assert_eq!(draws, [18, 58, 76, 1, 26, 4, 56, 29]);
    }
}
