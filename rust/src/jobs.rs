//! Queued jobs.

use laravel::queue::{Queueable, job};
use laravel::time::civil::Date;
use serde::Serialize;

use crate::models::Account;
use crate::parity::PortOf;
use crate::services::historical_balances::{self, BalanceLine};

/// The part of a loan's balance history older than the last twelve months, which the request
/// that recorded the loan leaves to the queue.
// @parity job:App\Jobs\GenerateHistoricalLoanBalancesJob
#[derive(Queueable, Serialize)]
pub struct GenerateHistoricalLoanBalancesJob {
    pub account: Account,
    pub original_amount: i64,
    pub start_date: Date,
    pub current_balance: i64,
    pub from: Date,
    pub to: Date,
}

#[job(tries = 3, backoff = 10.seconds())]
impl GenerateHistoricalLoanBalancesJob {
    async fn handle(self) -> laravel::Result<()> {
        let line = BalanceLine {
            start_date: self.start_date,
            start_amount: self.original_amount,
            current_amount: self.current_balance,
        };

        historical_balances::generate(&self.account, line, Some(self.from), Some(self.to)).await
    }
}

impl PortOf for GenerateHistoricalLoanBalancesJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalLoanBalancesJob";
}

/// The part of a property's value history older than the last twelve months, which the request
/// that created the account leaves to the queue.
// @parity job:App\Jobs\GenerateHistoricalRealEstateBalancesJob
#[derive(Queueable, Serialize)]
pub struct GenerateHistoricalRealEstateBalancesJob {
    pub account: Account,
    pub purchase_price: i64,
    pub purchase_date: Date,
    pub current_value: i64,
    pub from: Date,
    pub to: Date,
}

#[job(tries = 3, backoff = 10.seconds())]
impl GenerateHistoricalRealEstateBalancesJob {
    async fn handle(self) -> laravel::Result<()> {
        let line = BalanceLine {
            start_date: self.purchase_date,
            start_amount: self.purchase_price,
            current_amount: self.current_value,
        };

        historical_balances::generate(&self.account, line, Some(self.from), Some(self.to)).await
    }
}

impl PortOf for GenerateHistoricalRealEstateBalancesJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\GenerateHistoricalRealEstateBalancesJob";
}
