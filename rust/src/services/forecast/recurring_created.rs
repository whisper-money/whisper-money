//! The recurring charges the user creates from some payments, for when the detector finds none:
//! what the form proposes, and storing, changing and deleting them.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::{ForecastFrequency, RecurringChargeKind, RecurringLinkStatus};
use crate::models::concerns::BelongsToSpace;
use crate::models::{ForecastRecurringCharge, ForecastRecurringLink, Transaction, User};
use crate::services::forecast::calendar::on_day;
use crate::services::forecast::recurring::{self, History};
use crate::services::forecast::recurring_link_candidates::source_text;
use crate::services::forecast::recurring_links::{self, Concept};
use crate::services::forecast::recurring_name::readable_name;
use crate::services::forecast::suggestions::{
    currency_of, days_between, fingerprint_of, has_stopped, name, not_recurring_keys,
};
use crate::services::forecast::{history, median_of, transfers};

/// The days between two payments of each frequency.
const PERIOD_DAYS: [(ForecastFrequency, f64); 6] = [
    (ForecastFrequency::Weekly, 7.0),
    (ForecastFrequency::Monthly, 30.4),
    (ForecastFrequency::Bimonthly, 60.9),
    (ForecastFrequency::Quarterly, 91.3),
    (ForecastFrequency::Semiannual, 182.6),
    (ForecastFrequency::Yearly, 365.25),
];
/// How far from a frequency's days the payments can be, as a share of them.
const PERIOD_BAND: f64 = 0.25;
const MAX_NAME_LENGTH: usize = 255;

/// What the user says of a charge. The amount is positive, in minor units.
pub struct ChargeFields {
    pub name: String,
    pub frequency: ForecastFrequency,
    pub amount: i64,
    pub next_charge_on: Date,
    /// The charge's last payment the user was shown: one they didn't see moves the date on.
    pub last_charged_on: Date,
    pub kind: Option<RecurringChargeKind>,
}

/// Why some transactions can't make a charge.
pub enum Refusal {
    SeveralAccounts,
    NotPayments,
    NoConcept,
    AccountLeftOut,
    /// One is already in a listed charge.
    InCharge {
        key: String,
        name: String,
    },
}

/// What the form for a new charge starts with. Without a frequency there is no next date either.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    /// The key the charge will have.
    key: String,
    name: String,
    frequency: Option<ForecastFrequency>,
    amount: i64,
    currency_code: String,
    last_charged_on: Date,
    next_charge_on: Option<Date>,
    account_id: Uuid,
    account_name: String,
    /// How many payments it will have, and which descriptions bring them, its main one first.
    count: usize,
    concepts: Vec<ProposedConcept>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProposedConcept {
    /// The bank's text, which the next payments are recognized by.
    name: String,
    count: usize,
    first_date: Date,
    last_date: Date,
}

/// The charge some transactions make.
struct Draft {
    /// The concept of the latest payment of the ones picked, which the charge is known by.
    main: Concept,
    /// The other concepts picked.
    others: Vec<Concept>,
    /// Every payment of the concepts and of the ones linked to them, oldest first.
    payments: Vec<Transaction>,
}

/// The charges the user created in the accounts.
pub(super) async fn of_accounts(
    user_id: Uuid,
    space_id: Uuid,
    account_ids: Vec<Uuid>,
) -> laravel::Result<Vec<ForecastRecurringCharge>> {
    ForecastRecurringCharge::query()
        .filter(
            ForecastRecurringCharge::user_id.eq(user_id)
                & ForecastRecurringCharge::for_space(space_id)
                & ForecastRecurringCharge::account_id.is_in(account_ids),
        )
        .with(ForecastRecurringCharge::account)
        .get()
        .await
}

/// When the charge is due next: the date saved, moved on by the frequency with each payment since
/// (`payments` oldest first). One that arrives far from the date, as a second one in the same
/// period, doesn't move it; one that arrives just before a later date, with some missed in between,
/// pays that one.
pub(super) fn next_charge(charge: &ForecastRecurringCharge, payments: &[&Transaction]) -> Date {
    let half_a_period = charge.frequency.months().map_or(3, |months| i64::from(months) * 15);
    let mut periods = 0;
    let mut next = charge.next_charge_on;
    for payment in payments {
        let paid_on = payment.transaction_date;
        if paid_on <= charge.last_charged_on || paid_on < next.saturating_sub(half_a_period.days()) {
            continue;
        }
        let pays_until = paid_on.saturating_add((half_a_period / 2).days());
        periods += 1;
        next = due_after(charge, periods);
        while next <= pays_until {
            periods += 1;
            next = due_after(charge, periods);
        }
    }

    next
}

/// The date `periods` after the one saved, which a short month doesn't move for good: one saved for
/// 28 February after a payment on the 31st goes back to it.
fn due_after(charge: &ForecastRecurringCharge, periods: i32) -> Date {
    let (saved, last_day) = (charge.next_charge_on, charge.last_charged_on.day());
    let due = after_periods(saved, charge.frequency, periods);
    if charge.frequency.months().is_some() && saved == saved.last_of_month() && saved.day() < last_day {
        on_day(due, last_day)
    } else {
        due
    }
}

fn after_periods(date: Date, frequency: ForecastFrequency, periods: i32) -> Date {
    frequency.occurrence(date, periods).expect("a repeating frequency")
}

/// What the form proposes for a charge with the transactions, the user's in the space, or why they
/// can't make one.
///
/// # Errors
///
/// Fails when the history or the links can't be read.
pub async fn propose(
    user: &User,
    space_id: Uuid,
    picked: &[Transaction],
) -> laravel::Result<Result<Proposal, Refusal>> {
    let draft = match draft(user, space_id, picked).await? {
        Ok(draft) => draft,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let payments = &draft.payments;
    let last = payments.last().expect("a payment");
    let concepts = proposed_concepts(&draft);
    let frequency = frequency_of(payments);
    let today = user.local_today();

    Ok(Ok(Proposal {
        key: draft.main.key(),
        name: readable_name(&concepts.iter().map(|concept| concept.name.as_str()).collect::<Vec<_>>())
            .unwrap_or_else(|| name(last))
            .chars()
            .take(MAX_NAME_LENGTH)
            .collect(),
        frequency,
        amount: last.amount.abs(),
        currency_code: currency_of(last),
        last_charged_on: last.transaction_date,
        next_charge_on: frequency.map(|frequency| next_after(last.transaction_date, frequency, today)),
        account_id: last.account_id,
        account_name: last
            .account
            .try_loaded()
            .map_or_else(String::new, |account| account.name.clone()),
        count: payments.len(),
        concepts,
    }))
}

/// The payments by concept, the charge's main one first and then the latest paid.
fn proposed_concepts(draft: &Draft) -> Vec<ProposedConcept> {
    let mut concepts: Vec<(String, ProposedConcept)> = Vec::new();
    for payment in draft.payments.iter().rev() {
        let fingerprint = fingerprint_of(payment);
        match concepts.iter_mut().find(|(seen, _)| *seen == fingerprint) {
            Some((_, concept)) => {
                concept.count += 1;
                concept.first_date = payment.transaction_date;
            }
            None => concepts.push((
                fingerprint,
                ProposedConcept {
                    name: source_text(payment).to_owned(),
                    count: 1,
                    first_date: payment.transaction_date,
                    last_date: payment.transaction_date,
                },
            )),
        }
    }
    concepts.sort_by_key(|(fingerprint, _)| *fingerprint != draft.main.fingerprint);

    concepts.into_iter().map(|(_, concept)| concept).collect()
}

/// The frequency closest to the usual gap between the payments; `None` for one payment, or when
/// none is close.
#[allow(clippy::cast_precision_loss, reason = "a number of days")]
fn frequency_of(payments: &[Transaction]) -> Option<ForecastFrequency> {
    let mut days: Vec<Date> = payments.iter().map(|payment| payment.transaction_date).collect();
    days.dedup();
    let gaps: Vec<i64> = days.windows(2).map(|pair| days_between(pair[0], pair[1])).collect();
    let usual = median_of(gaps) as f64;

    PERIOD_DAYS
        .into_iter()
        .map(|(frequency, days)| (frequency, (usual / days - 1.0).abs()))
        .filter(|(_, distance)| *distance <= PERIOD_BAND)
        .min_by(|(_, one), (_, other)| one.total_cmp(other))
        .map(|(frequency, _)| frequency)
}

/// The first date due after the last payment that isn't long overdue.
fn next_after(last: Date, frequency: ForecastFrequency, today: Date) -> Date {
    (1..)
        .map(|periods| after_periods(last, frequency, periods))
        .find(|next| !has_stopped(*next, 0, today))
        .expect("a date to come")
}

/// Works the charge out of the transactions, or why they can't make one.
async fn draft(user: &User, space_id: Uuid, picked: &[Transaction]) -> laravel::Result<Result<Draft, Refusal>> {
    let account_id = picked[0].account_id;
    if picked.iter().any(|transaction| transaction.account_id != account_id) {
        return Ok(Err(Refusal::SeveralAccounts));
    }
    let today = user.local_today();
    let history = History::of_space(user.id, space_id, today).await?;
    // The history pairs the two sides of a transfer; for older ones only their category tells.
    let by_category = transfers::pair(picked);
    if picked.iter().any(|transaction| {
        transaction.amount >= 0
            || history.legs.contains_key(&transaction.id)
            || by_category.contains_key(&transaction.id)
    }) {
        return Ok(Err(Refusal::NotPayments));
    }
    let Some(mut concepts) = picked.iter().map(Concept::of).collect::<Option<Vec<_>>>() else {
        return Ok(Err(Refusal::NoConcept));
    };
    if !history.account_ids.contains(&account_id) {
        return Ok(Err(Refusal::AccountLeftOut));
    }

    let mut seen = HashSet::new();
    concepts.retain(|concept| seen.insert(concept.fingerprint.clone()));
    let not_recurring = not_recurring_keys(user.id, space_id).await?;
    let listed: HashMap<String, String> = history
        .charges(today)
        .into_iter()
        .filter(|charge| !not_recurring.contains(&charge.key))
        .map(|charge| (charge.key, charge.name))
        .collect();
    for concept in &concepts {
        let key = concept.key();
        for key in [history.links.root_key(&key), &key] {
            if let Some(name) = listed.get(key) {
                let (key, name) = (key.to_owned(), name.clone());
                // The kept ones may be from before it was detected, and the user is sent to it.
                recurring::forget(user.id, space_id).await?;
                return Ok(Err(Refusal::InCharge { key, name }));
            }
        }
    }

    let with_their_links: Vec<(Uuid, &str)> = concepts
        .iter()
        .flat_map(|concept| {
            history
                .links
                .through(&concept.key())
                .into_iter()
                .map(|link| link.fingerprint.as_str())
                .chain([concept.fingerprint.as_str()])
        })
        .map(|fingerprint| (account_id, fingerprint))
        .collect();
    let latest_picked = picked.iter().map(|transaction| transaction.transaction_date).max();
    let payments = history::payments_of_concepts(
        user.id,
        space_id,
        // One picked may be dated ahead.
        latest_picked.map_or(today, |latest| latest.max(today)),
        &with_their_links,
    )
    .await?;
    let main = payments
        .iter()
        .rev()
        .map(fingerprint_of)
        .find_map(|latest| concepts.iter().position(|concept| concept.fingerprint == latest))
        .ok_or_else(|| laravel::abort(404))?;

    Ok(Ok(Draft {
        main: concepts.remove(main),
        others: concepts,
        payments,
    }))
}

/// Creates the charge the transactions make, unless they can't.
///
/// # Errors
///
/// Fails when the history or the links can't be read, or the charge stored.
pub async fn create(
    user: &User,
    space_id: Uuid,
    picked: &[Transaction],
    fields: &ChargeFields,
) -> laravel::Result<Result<(), Refusal>> {
    let created = db::transaction(async |_| {
        recurring_links::lock_account(picked[0].account_id).await?;
        let draft = match draft(user, space_id, picked).await? {
            Ok(draft) => draft,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let key = draft.main.key();
        let last_charged_on = draft.payments.last().expect("a payment").transaction_date;
        recurring_links::gather(user.id, space_id, &draft.main, &draft.others).await?;
        // There is one already when the user created it and then said it isn't recurring.
        ForecastRecurringCharge::update_or_create(
            ForecastRecurringCharge::user_id.eq(user.id)
                & ForecastRecurringCharge::space_id.eq(Some(space_id))
                & ForecastRecurringCharge::charge_key.eq(key.as_str()),
            create!(ForecastRecurringCharge {
                account_id: draft.main.account_id,
                fingerprint: draft.main.fingerprint.as_str(),
                name: fields.name.as_str(),
                frequency: fields.frequency,
                amount: fields.amount,
                next_charge_on: fields.next_charge_on,
                last_charged_on: last_charged_on.min(fields.last_charged_on),
                ..
            }),
        )
        .await?;
        recurring::set_kind(user.id, space_id, &key, fields.kind).await?;

        Ok(Ok(()))
    })
    .await?;
    recurring::forget(user.id, space_id).await?;

    Ok(created)
}

/// The charge with `key`, if the user created it in the space.
///
/// # Errors
///
/// Fails when it can't be read.
pub async fn find(user_id: Uuid, space_id: Uuid, key: &str) -> laravel::Result<Option<ForecastRecurringCharge>> {
    ForecastRecurringCharge::query()
        .filter(
            ForecastRecurringCharge::user_id.eq(user_id)
                & ForecastRecurringCharge::for_space(space_id)
                & ForecastRecurringCharge::charge_key.eq(key),
        )
        .first()
        .await
}

/// # Errors
///
/// Fails when the charge can't be read or stored.
pub async fn update(
    user: &User,
    space_id: Uuid,
    charge: &mut ForecastRecurringCharge,
    fields: ChargeFields,
) -> laravel::Result<()> {
    let shown = recurring::find(user, space_id, &charge.charge_key).await?;
    let is_same_schedule = charge.frequency == fields.frequency
        && shown
            .as_ref()
            .is_some_and(|shown| shown.next_charge_on == fields.next_charge_on);
    // Left as it was saved, the date keeps the day it is counted from.
    let (next_charge_on, last_charged_on) = if is_same_schedule {
        (charge.next_charge_on, charge.last_charged_on)
    } else {
        let last = shown.map_or(charge.last_charged_on, |shown| shown.last_charged_on);
        (fields.next_charge_on, last.min(fields.last_charged_on))
    };
    db::transaction(async |_| {
        update!(charge {
            name: fields.name.as_str(),
            frequency: fields.frequency,
            amount: fields.amount,
            next_charge_on: next_charge_on,
            last_charged_on: last_charged_on,
        })
        .await?;
        recurring::set_kind(user.id, space_id, &charge.charge_key, fields.kind).await
    })
    .await?;

    recurring::forget(user.id, space_id).await
}

/// Deletes the charge and the links to it, which leaves its payments as they were: the detector may
/// find it by itself again. Its kind stays for then, and what the user said isn't the charge's.
///
/// # Errors
///
/// Fails when they can't be deleted.
pub async fn delete(user_id: Uuid, space_id: Uuid, charge: ForecastRecurringCharge) -> laravel::Result<()> {
    db::transaction(async |_| {
        recurring_links::lock_account(charge.account_id).await?;
        ForecastRecurringLink::query()
            .filter(
                ForecastRecurringLink::user_id.eq(user_id)
                    & ForecastRecurringLink::for_space(space_id)
                    & ForecastRecurringLink::charge_key.eq(charge.charge_key.as_str())
                    & ForecastRecurringLink::status.eq(RecurringLinkStatus::Linked),
            )
            .delete()
            .await?;
        ForecastRecurringCharge::query()
            .filter(ForecastRecurringCharge::id.eq(charge.id))
            .delete()
            .await?;

        Ok(())
    })
    .await?;

    recurring::forget(user_id, space_id).await
}
