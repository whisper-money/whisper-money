//! The seeding half of `ResetDemoAccountCommand`: puts one seeded account back to its dataset,
//! drawing every random number from PHP's generator in PHP's order, so a reset seeded like PHP's
//! writes the rows PHP's writes.

use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use laravel::console::Console;
use laravel::db;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};

use super::transactions::transactions;
use super::{Dataset, SeedAccount, SeedBudget, SeedLabel};
use crate::actions::default_categories::{create_default_categories, localized_category_name};
use crate::console::console_output;
use crate::enums::{AccountType, BudgetPeriodType, TransactionSource};
use crate::events::TransactionCreated;
use crate::http::middleware::current_language;
use crate::models::concerns::SoftDeletes;
use crate::models::{
    Account, AccountBalance, AutomationRule, Bank, Budget, Category, Label, LoanDetail, RealEstateDetail, Subscription,
    Transaction, User, UserSetting,
};
use crate::services::budget_periods::generate_period;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::historical_balances::{self, BalanceLine};
use crate::support::dates::{add_months_overflowing, now_seconds};
use crate::support::mersenne_twister::MtRand;

/// How much the random-walk balances have grown over the year, at least.
const MIN_BALANCE_GROWTH_PERCENTAGE: f64 = 0.05;

/// Locally served logos for the banks the datasets use, so no seeded screen renders a dead remote
/// image.
const BANK_LOGOS: [(&str, &str); 3] = [
    ("BBVA", "/images/banks/logos/bbva.png"),
    ("ING Direct", "/images/banks/logos/ing.png"),
    ("Indexa Capital", "/images/banks/logos/indexa-capital.jpg"),
];

/// Which of the seeded account's ledgers read as bank-imported, so the read-only protections can be
/// demonstrated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Imported {
    None,
    /// `--imported`: the first ledger account, leaving manual ones beside it.
    First,
    /// The reviewer account: whichever Amazon charge the model picks has to be locked.
    All,
}

/// One reset: the dataset, the moment it runs at and the generator it draws from.
pub struct Seeder<'a> {
    dataset: Dataset,
    now: DateTime,
    random: MtRand,
    console: &'a mut Console,
    /// The transactions and their dates, in the order they were made. PHP's ids are monotonic
    /// UUIDv7s, so this is their id order; the framework's are random within a millisecond.
    creation_order: Vec<(Date, Uuid)>,
}

/// A label and how often it lands on a transaction.
struct SeededLabel {
    id: Uuid,
    assignment_percentage: i64,
}

impl<'a> Seeder<'a> {
    /// A seeder writing `dataset` and reporting on `console`.
    pub fn new(dataset: Dataset, random: MtRand, console: &'a mut Console) -> Self {
        let now = laravel::now()
            .timestamp()
            .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
            .datetime();

        Self {
            dataset,
            now,
            random,
            console,
            creation_order: Vec::new(),
        }
    }

    /// `handle()` from finding the user on: every step of the reset, in PHP's order.
    ///
    /// # Errors
    ///
    /// When the database can't be read or written.
    pub async fn reset(mut self, email: &str, password: &str, imported: Imported) -> laravel::Result<()> {
        console_output::info(self.console, &format!("Resetting seeded account: {email}"));
        let mut user = self.find_or_create_user(email, password).await?;
        self.delete_existing_data(&user).await?;
        self.apply_settings(&user).await?;
        self.create_categories(&mut user).await?;
        let labels = self.create_labels(&user).await?;
        let ledgers = self.create_accounts_with_transactions(&user, &labels).await?;
        self.create_automation_rules(&user, &labels).await?;
        self.create_budgets(&user).await?;
        self.assign_transactions_to_budgets(&user).await?;
        self.create_subscription(&user).await?;
        let marked = match imported {
            Imported::None => &ledgers[..0],
            Imported::First => &ledgers[..ledgers.len().min(1)],
            Imported::All => &ledgers[..],
        };
        self.mark_transactions_as_imported(marked).await?;
        console_output::info(self.console, "✓ Account reset successfully!");

        Ok(())
    }

    /// The name a canonical (English) category was seeded under for the dataset's locale.
    fn category_name<'n>(&self, canonical: &'n str) -> &'n str {
        localized_category_name(canonical, self.dataset.locale.unwrap_or("en"))
    }

    /// `findOrCreateDemoUser()`: the row is never deleted, since an OAuth connection (a
    /// journalist's Claude Desktop) hangs off the user id; the profile is put back on it.
    async fn find_or_create_user(&mut self, email: &str, password: &str) -> laravel::Result<User> {
        let now = now_seconds()?;
        let existing = User::query()
            .filter(User::not_deleted() & User::email.eq(email))
            .first()
            .await?;
        let user = if let Some(mut user) = existing {
            let locale = self.dataset.locale.map(str::to_owned).or_else(|| user.locale.clone());
            let onboarded_at = Some(user.onboarded_at.unwrap_or(now));
            let email_verified_at = Some(user.email_verified_at.unwrap_or(now));
            laravel::model::update!(user {
                name: self.dataset.name,
                password: password,
                onboarded_at: onboarded_at,
                currency_code: self.dataset.currency,
                locale: locale,
                email_verified_at: email_verified_at,
            })
            .await?;
            user
        } else {
            create!(User {
                email: email,
                name: self.dataset.name,
                password: password,
                onboarded_at: Some(now),
                currency_code: self.dataset.currency,
                locale: self.dataset.locale.map(str::to_owned),
                email_verified_at: Some(now),
            })
            .await?
        };

        // Creating the user provisioned its personal space after the row was read back.
        User::find(user.id)
            .await?
            .ok_or_else(|| laravel::Error::msg("the seeded user was just saved"))
    }

    /// `deleteExistingData()`: everything the dataset seeds again. Tokens and settings stay; the
    /// savings goals go before the labels, which would only null a goal's label and leave an empty
    /// shell behind.
    async fn delete_existing_data(&mut self, user: &User) -> laravel::Result<()> {
        for table in [
            "transactions",
            "accounts",
            "savings_goals",
            "labels",
            "automation_rules",
            "categories",
            "budgets",
        ] {
            db::table(table).filter(db::col("user_id").eq(user.id)).delete().await?;
        }
        console_output::info(self.console, "  Deleted existing data");

        Ok(())
    }

    /// `applySettings()`: a seeded account is a fixture nobody reads mail for, so every e-mail it
    /// could trigger is off; the net worth chart shows the mortgage and the flat it seeds.
    async fn apply_settings(&mut self, user: &User) -> laravel::Result<()> {
        UserSetting::update_or_create(
            UserSetting::user_id.eq(user.id),
            create!(UserSetting {
                notify_on_bank_transactions_synced: false,
                notify_on_inactive_no_bank: false,
                notify_monthly_summary: false,
                notify_achievements: false,
                budget_notify_on_new_transaction: false,
                budget_notify_on_close_to_limit: false,
                budget_notify_on_over_limit: false,
                include_loans_in_net_worth_chart: true,
                include_real_estate_in_net_worth_chart: true,
                ..
            }),
        )
        .await?;
        console_output::info(self.console, "  Silenced e-mail notifications");

        Ok(())
    }

    async fn create_categories(&mut self, user: &mut User) -> laravel::Result<()> {
        create_default_categories(user, &current_language()).await?;
        let space_id = user.active_space().await?.id;
        for category in &self.dataset.extra_categories {
            create!(Category {
                user_id: user.id,
                space_id: Some(space_id),
                name: category.name,
                icon: category.icon,
                color: category.color,
                r#type: category.category_type,
            })
            .await?;
        }
        console_output::info(self.console, "  Created default categories");

        Ok(())
    }

    async fn create_labels(&mut self, user: &User) -> laravel::Result<Vec<SeededLabel>> {
        let mut labels = Vec::new();
        for SeedLabel {
            name,
            color,
            assignment_percentage,
        } in self.dataset.labels.clone()
        {
            let label = create!(Label {
                user_id: user.id,
                name: name,
                color: color,
            })
            .await?;
            labels.push(SeededLabel {
                id: label.id,
                assignment_percentage,
            });
        }
        console_output::info(self.console, &format!("  Created {} labels", labels.len()));

        Ok(labels)
    }

    /// `createAccountsWithTransactions()`: every account with its balances, then a year of
    /// transactions over the ones that keep a ledger, which it returns in dataset order.
    async fn create_accounts_with_transactions(
        &mut self,
        user: &User,
        labels: &[SeededLabel],
    ) -> laravel::Result<Vec<Account>> {
        let categories = categories_by_name(user).await?;
        let mut ledgers: Vec<Account> = Vec::new();
        for seed in self.dataset.accounts.clone() {
            let bank_id = match seed.bank {
                Some(name) => Some(find_or_create_bank(name).await?),
                None => None,
            };
            let account = create!(Account {
                user_id: user.id,
                name: seed.name,
                bank_id: bank_id,
                currency_code: self.dataset.currency,
                r#type: seed.account_type,
            })
            .await?;
            self.create_account_balances(&account, &seed).await?;
            if seed.account_type.has_transaction_ledger() {
                // Keyed by name, as PHP keys them: a second account of the same name replaces the
                // first, in the first one's place.
                match ledgers.iter_mut().find(|ledger| ledger.name == account.name) {
                    Some(ledger) => *ledger = account,
                    None => ledgers.push(account),
                }
            }
        }

        let created = self.create_mixed_transactions(&ledgers, &categories, labels).await?;
        console_output::info(
            self.console,
            &format!(
                "  Created {} accounts with {created} transactions and 12 months of balances",
                self.dataset.accounts.len(),
            ),
        );

        Ok(ledgers)
    }

    /// `createAccountBalances()`: a loan follows its amortization and a flat its revaluation;
    /// anything else takes a random walk.
    async fn create_account_balances(&mut self, account: &Account, seed: &SeedAccount) -> laravel::Result<()> {
        let current = self.realistic_balance(seed.balance_min, seed.balance_max);

        if let Some(loan) = seed.loan {
            let start = years_ago_month_start(self.now.date(), loan.start_years_ago);
            create!(LoanDetail {
                account_id: account.id,
                original_amount: loan.original_amount,
                annual_interest_rate: decimal(loan.annual_interest_rate)?,
                loan_term_months: i32::try_from(loan.loan_term_months)?,
                start_date: start,
            })
            .await?;
            let line = BalanceLine::from_day(start, loan.original_amount, current);
            return historical_balances::generate(account, line, None, None).await;
        }

        if let Some(property) = seed.real_estate {
            let purchased = years_ago_month_start(self.now.date(), property.purchase_years_ago);
            create!(RealEstateDetail {
                account_id: account.id,
                property_type: property.property_type,
                address: Some(property.address.to_owned()),
                purchase_price: Some(property.purchase_price),
                purchase_date: Some(purchased),
                area_value: Some(Decimal::from(property.area_value)),
                area_unit: Some(property.area_unit.to_owned()),
                revaluation_percentage: Some(decimal(property.revaluation_percentage)?),
            })
            .await?;
            let line = BalanceLine::from_day(purchased, property.purchase_price, current);
            return historical_balances::generate(account, line, None, None).await;
        }

        self.create_balance_history(account, current, seed.monthly_variance, seed.account_type)
            .await
    }

    /// `generateRealisticBalance()`: a whole number of euros or dollars plus random cents.
    fn realistic_balance(&mut self, min: i64, max: i64) -> i64 {
        let base = self.random.rand(min, max);
        let cents = self.random.rand(0, 99);

        base.div_euclid(100) * 100 + cents
    }

    /// `createBalanceHistory()`: thirteen month-end balances walking back from today's, then bent so
    /// the year shows some growth.
    async fn create_balance_history(
        &mut self,
        account: &Account,
        current: i64,
        monthly_variance: i64,
        account_type: AccountType,
    ) -> laravel::Result<()> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let target_first_month = (current as f64 / (1.0 + MIN_BALANCE_GROWTH_PERCENTAGE)) as i64;
        let mut balance = current;
        let mut balances: Vec<(Date, i64)> = Vec::with_capacity(13);
        for month in 0..=12_i64 {
            let date = if month == 0 {
                self.now.date()
            } else {
                self.now.date().saturating_sub(month.months()).last_of_month()
            };
            balances.push((date, balance));
            if month < 12 {
                let change = self.random.rand(-monthly_variance, monthly_variance);
                balance = (balance - change).max(10_000);
                balance = self.realistic_balance(balance - 5_000, balance + 5_000);
            }
        }

        let reduction_needed = balances[12].1 - target_first_month;
        if reduction_needed > 0 {
            #[allow(clippy::cast_precision_loss)]
            let per_month = (reduction_needed + 100) as f64 / 12.0;
            for (month, entry) in balances.iter_mut().enumerate() {
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                let reduction = (per_month * month as f64) as i64;
                entry.1 = (entry.1 - reduction).max(10_000);
            }
        }

        for (month, (date, balance)) in balances.into_iter().enumerate() {
            let invested_amount = account_type.supports_invested_amount().then(|| {
                #[allow(clippy::cast_precision_loss)]
                let gain = 0.05 + (0.20 - 0.05) * (month as f64 / 12.0);
                #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                let invested = (balance as f64 / (1.0 + gain)) as i64;
                invested
            });
            create!(AccountBalance {
                account_id: account.id,
                balance_date: date,
                balance: balance,
                invested_amount: invested_amount,
            })
            .await?;
        }

        Ok(())
    }

    /// `createMixedTransactions()`: the dataset's year of transactions, each on its own account or
    /// a random ledger, with labels drawn by their share. One whose category doesn't resolve in the
    /// account's locale is skipped, silently, as PHP skips it.
    async fn create_mixed_transactions(
        &mut self,
        ledgers: &[Account],
        categories: &HashMap<String, Uuid>,
        labels: &[SeededLabel],
    ) -> laravel::Result<usize> {
        if ledgers.is_empty() {
            return Ok(0);
        }

        let generated = transactions(&self.dataset.transaction_templates, self.now, &mut self.random);
        let mut count = 0;
        for transaction in generated {
            let Some(&category_id) = categories.get(self.category_name(transaction.category_name)) else {
                continue;
            };
            let account = match transaction
                .account_name
                .and_then(|name| ledgers.iter().find(|ledger| ledger.name == name))
            {
                Some(account) => account,
                None => &ledgers[self.random.pick(ledgers.len())],
            };

            let created = create!(Transaction {
                user_id: account.user_id,
                account_id: account.id,
                category_id: Some(category_id),
                description: transaction.description,
                transaction_date: transaction.transaction_date,
                amount: transaction.amount,
                currency_code: self.dataset.currency,
                source: TransactionSource::ManuallyCreated,
            })
            .await?;
            TransactionCreated {
                transaction: created.clone(),
            }
            .dispatch()
            .await?;

            let drawn: Vec<Uuid> = labels
                .iter()
                .filter(|label| self.random.rand(1, 100) <= label.assignment_percentage)
                .map(|label| label.id)
                .collect();
            created.attach_labels(drawn).await?;
            self.creation_order.push((created.transaction_date, created.id));
            count += 1;
        }

        Ok(count)
    }

    async fn create_automation_rules(&mut self, user: &User, labels: &[SeededLabel]) -> laravel::Result<()> {
        let rules = self.dataset.rules.clone();
        for seed in &rules {
            let category_id = match seed.category_name {
                Some(name) => Category::query()
                    .filter(
                        Category::user_id.eq(user.id)
                            & Category::name.eq(self.category_name(name))
                            & Category::not_deleted(),
                    )
                    .first()
                    .await?
                    .map(|category| category.id),
                None => None,
            };
            let mut rule = create!(AutomationRule {
                user_id: user.id,
                title: seed.title,
                priority: i32::try_from(seed.priority)?,
                rules_json: seed.rules_json.clone(),
                action_category_id: category_id,
                action_note: seed.action_note.map(str::to_owned),
            })
            .await?;
            // `rand(0, 1)` is drawn first, so it is drawn even without labels.
            if self.random.rand(0, 1) == 1 && !labels.is_empty() {
                let label = &labels[self.random.pick(labels.len())];
                rule.sync_labels(&[label.id]).await?;
            }
        }
        console_output::info(self.console, &format!("  Created {} automation rules", rules.len()));

        Ok(())
    }

    async fn create_budgets(&mut self, user: &User) -> laravel::Result<()> {
        let categories = categories_by_name(user).await?;
        let budgets = self.dataset.budgets.clone();
        for seed in &budgets {
            let Some(&category_id) = categories.get(self.category_name(seed.category_name)) else {
                console_output::warn(
                    self.console,
                    &format!("  Skipping budget '{}' - category not found", seed.name),
                );
                continue;
            };

            // A budget copies the user's notification defaults; a seeded account must not e-mail
            // anyone when a reseed pushes a period over its limit.
            let mut budget = create!(Budget {
                user_id: user.id,
                name: seed.name,
                period_type: seed.period_type,
                period_start_day: Some(i32::try_from(seed.period_start_day)?),
                rollover_type: seed.rollover_type,
                notify_on_new_transaction: false,
                notify_on_close_to_limit: false,
                notify_on_over_limit: false,
            })
            .await?;
            // What a budget tracks lives in the pivot: without it nothing is ever assigned.
            budget.categories().sync([category_id]).await?;
            self.generate_historical_periods(&mut budget, seed).await?;

            let periods = budget.periods().count().await?;
            let current = if budget.current_period().await?.is_some() {
                " (has current period)"
            } else {
                " (no current period)"
            };
            console_output::info(
                self.console,
                &format!("    - {}: {periods} periods{current}", seed.name),
            );
        }
        console_output::info(
            self.console,
            &format!("  Created {} budgets with historical periods", budgets.len()),
        );

        Ok(())
    }

    /// `generateHistoricalPeriods()`: every period from a year ago to a week ahead, walked with
    /// Carbon's moments (a week's start keeps the time of day until the first period ends).
    async fn generate_historical_periods(&mut self, budget: &mut Budget, seed: &SeedBudget) -> laravel::Result<()> {
        let start_day = budget.period_start_day.map(i64::from);
        let end = self.now.saturating_add(1.week());
        let mut current = add_months_overflowing(self.now.date(), -12).to_datetime(self.now.time());
        match budget.period_type {
            BudgetPeriodType::Weekly => {
                while weekday(current.date()) != start_day.unwrap_or(0) {
                    current = current.saturating_sub(1.day());
                }
            }
            BudgetPeriodType::Monthly => {
                current = current.date().first_of_month().to_datetime(midnight());
                if let Some(day) = start_day.filter(|day| *day != 0) {
                    current = carbon_day(current, day);
                }
            }
            _ => {}
        }

        for _ in 0..1000 {
            if current > end {
                break;
            }
            let period = generate_period(budget, Some(seed.allocated_amount), Some(current.date()), false).await?;
            let period_end = period.end_date.to_datetime(midnight());
            if period_end >= end {
                break;
            }
            current = period_end.saturating_add(1.day());
            match budget.period_type {
                BudgetPeriodType::Monthly => {
                    current = match start_day.filter(|day| *day != 0) {
                        Some(day) => carbon_day(current, day),
                        None => current.date().first_of_month().to_datetime(midnight()),
                    };
                }
                BudgetPeriodType::Weekly | BudgetPeriodType::Biweekly => {
                    while weekday(current.date()) != start_day.unwrap_or(0) && current <= end {
                        current = current.saturating_add(1.day());
                    }
                }
                _ => {}
            }
        }

        Ok(())
    }

    /// `assignTransactionsToBudgets()`: every transaction into the periods it belongs to, then a
    /// count per budget, in the order the transactions are read.
    async fn assign_transactions_to_budgets(&mut self, user: &User) -> laravel::Result<()> {
        let all = Transaction::query()
            .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted())
            .order_by(Transaction::id)
            .get()
            .await?;
        BudgetTransactions::default().assign_transactions(all, true).await?;

        let links: Vec<(Uuid, String)> = db::table("budget_transactions")
            .join(
                "transactions",
                db::col("transactions.id").eq(db::col("budget_transactions.transaction_id")),
            )
            .join(
                "budget_periods",
                db::col("budget_periods.id").eq(db::col("budget_transactions.budget_period_id")),
            )
            .join("budgets", db::col("budgets.id").eq(db::col("budget_periods.budget_id")))
            .filter(db::col("transactions.user_id").eq(user.id) & db::col("transactions.deleted_at").is_null())
            .order_by(db::col("budget_transactions.id"))
            .select(("transactions.id", "budgets.name"))
            .get()
            .await?;
        let mut budgets_of: HashMap<Uuid, Vec<String>> = HashMap::new();
        for (transaction, budget) in links {
            budgets_of.entry(transaction).or_default().push(budget);
        }

        // PHP counts each budget as it first meets it, walking the transactions the way MySQL reads
        // them unordered: along `idx_transactions_budget_lookup`, by date and then id. The sort is
        // stable, so creation order stands in for PHP's monotonic ids.
        let mut walk = self.creation_order.clone();
        walk.sort_by_key(|(date, _)| *date);
        let mut assigned = 0;
        let mut per_budget: Vec<(String, usize)> = Vec::new();
        for (_, id) in &walk {
            let Some(budgets) = budgets_of.remove(id) else {
                continue;
            };
            assigned += 1;
            for name in budgets {
                match per_budget.iter_mut().find(|(budget, _)| *budget == name) {
                    Some((_, count)) => *count += 1,
                    None => per_budget.push((name, 1)),
                }
            }
        }
        console_output::info(self.console, &format!("  Assigned {assigned} transactions to budgets"));
        for (name, count) in per_budget {
            console_output::info(self.console, &format!("    - {name}: {count} transactions"));
        }

        Ok(())
    }

    /// `createSubscription()`: the fake subscription, its id derived from the user (it is unique,
    /// and `--email` lets several seeded accounts coexist) and prefixed so the metrics leave it out.
    async fn create_subscription(&mut self, user: &User) -> laravel::Result<()> {
        Subscription::query()
            .filter(Subscription::user_id.eq(user.id))
            .delete()
            .await?;
        create!(Subscription {
            user_id: user.id,
            r#type: "default",
            stripe_id: format!("{}{}", self.dataset.subscription_prefix, user.id),
            stripe_status: "active",
            stripe_price: Some("price_demo_free".to_owned()),
        })
        .await?;
        console_output::info(self.console, "  Created seeded subscription");

        Ok(())
    }

    /// `markTransactionsAsImported()`: the accounts keep no banking connection, so no sync ever
    /// runs on them.
    async fn mark_transactions_as_imported(&mut self, accounts: &[Account]) -> laravel::Result<()> {
        let now = now_seconds()?;
        for account in accounts {
            let count = db::table("transactions")
                .filter(db::col("account_id").eq(account.id) & db::col("deleted_at").is_null())
                .update(db::values! {
                    source: TransactionSource::EnableBanking,
                    updated_at: now,
                })
                .await?;
            console_output::info(
                self.console,
                &format!("  Marked {count} transactions on '{}' as bank-imported", account.name),
            );
        }

        Ok(())
    }
}

/// The user's categories by name, the last of a name winning, as `keyBy('name')` keeps it.
async fn categories_by_name(user: &User) -> laravel::Result<HashMap<String, Uuid>> {
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .order_by(Category::id)
        .get()
        .await?;

    Ok(categories
        .into_iter()
        .map(|category| (category.name, category.id))
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .collect())
}

/// `bankId()`: the shared bank of that name, built when the catalogue lacks it, repointed at the
/// logo we ship for it.
async fn find_or_create_bank(name: &str) -> laravel::Result<Uuid> {
    let found = Bank::query()
        .filter(Bank::user_id.is_null() & Bank::name.eq(name) & Bank::not_deleted())
        .first()
        .await?;
    let mut bank = match found {
        Some(bank) => bank,
        None => create!(Bank { name: name }).await?,
    };
    if let Some((_, logo)) = BANK_LOGOS.iter().find(|(bank_name, _)| *bank_name == name)
        && bank.logo.as_deref() != Some(*logo)
    {
        laravel::model::update!(bank {
            logo: Some((*logo).to_owned())
        })
        .await?;
    }

    Ok(bank.id)
}

/// `now()->subYears($years)->startOfMonth()`: Carbon's year arithmetic overflows a 29 February.
fn years_ago_month_start(today: Date, years: i64) -> Date {
    add_months_overflowing(today, i32::try_from(-12 * years).unwrap_or(i32::MIN)).first_of_month()
}

/// A dataset's float as the decimal column stores it, as PHP prints the float.
fn decimal(value: f64) -> laravel::Result<Decimal> {
    Ok(Decimal::from_str(&value.to_string())?)
}

fn midnight() -> laravel::time::civil::Time {
    laravel::time::civil::Time::midnight()
}

/// Carbon's `dayOfWeek`: 0 for Sunday.
fn weekday(date: Date) -> i64 {
    i64::from(date.weekday().to_sunday_zero_offset())
}

/// Carbon's `day($day)`: the month's `$day`th day, overflowing into the next month.
fn carbon_day(at: DateTime, day: i64) -> DateTime {
    at.date()
        .first_of_month()
        .saturating_add((day - 1).days())
        .to_datetime(at.time())
}
