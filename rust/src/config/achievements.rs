use laravel::config::Section;

use crate::parity;

/// `config/achievements.php`: where streaks and convertible history start, and when the real share
/// of members holding a medal is shown. The money ladders live with the catalog
/// (`services::achievements::catalog`).
#[derive(Clone, Debug, Section)]
pub struct Achievements {
    /// `achievements.streaks_from`: the `Y-m` the "months in a row" medals start counting from.
    // @parity config:achievements.streaks_from
    #[env("ACHIEVEMENTS_STREAKS_FROM", default = "2026-09")]
    pub streaks_from: String,
    /// `achievements.rates_from`: the first `Y-m` the rate provider holds, where a reader with a
    /// foreign currency is read from.
    // @parity config:achievements.rates_from
    #[env("ACHIEVEMENTS_RATES_FROM", default = "2024-03")]
    pub rates_from: String,
    /// `achievements.rarity_floor`: how many members must have been evaluated before shares show.
    // @parity config:achievements.rarity_floor
    #[env("ACHIEVEMENTS_RARITY_FLOOR", default = 100)]
    pub rarity_floor: u64,
}

impl Achievements {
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
