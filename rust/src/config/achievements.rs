use laravel::config::Section;

use crate::config::php_env::PhpEnv;
use crate::parity;

/// `config/achievements.php`: where streaks and convertible history start, and when the real share
/// of members holding a medal is shown. The money ladders live with the catalog
/// (`services::achievements::catalog`).
#[derive(Clone, Debug, Section)]
pub struct Achievements {
    /// `achievements.streaks_from`: the `Y-m` the "months in a row" medals start counting from.
    // @parity config:achievements.streaks_from
    pub streaks_from: String,
    /// `achievements.rates_from`: the first `Y-m` the rate provider holds, where a reader with a
    /// foreign currency is read from.
    // @parity config:achievements.rates_from
    pub rates_from: String,
    /// `achievements.rarity_floor`: how many members must have been evaluated before shares show.
    // @parity config:achievements.rarity_floor
    pub rarity_floor: u64,
}

impl Achievements {
    /// `config/achievements.php`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            streaks_from: env.value("ACHIEVEMENTS_STREAKS_FROM", "2026-09").to_text(),
            rates_from: env.value("ACHIEVEMENTS_RATES_FROM", "2024-03").to_text(),
            rarity_floor: env.value("ACHIEVEMENTS_RARITY_FLOOR", "100").to_int_as(0, u64::MAX),
        }
    }

    /// The section with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            streaks_from: parity::config("achievements.streaks_from", || env.streaks_from.clone()).await?,
            rates_from: parity::config("achievements.rates_from", || env.rates_from.clone()).await?,
            rarity_floor: parity::config("achievements.rarity_floor", || env.rarity_floor).await?,
        })
    }
}
