//! Which concepts belong to the same recurring charge. The detector groups transactions by their
//! exact fingerprint, so a charge splits in two when the bank rewords it; a link puts the new
//! concept back into the charge it was.
//!
//! A charge can itself be linked to another, so the links make trees: [`RecurringLinks`] resolves
//! every concept to the root, and unlinking one gives back whatever had been linked to it.

use std::collections::{HashMap, HashSet};
use std::fmt;

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use crate::enums::{RecurringChargeKind, RecurringChargeKindSource, RecurringLinkSource, RecurringLinkStatus};
use crate::models::concerns::BelongsToSpace;
use crate::models::{Account, ForecastRecurringKind, ForecastRecurringLink, Transaction, User};
use crate::services::forecast::recurring::{self, RecurringCharge};
use crate::services::forecast::suggestions::{fingerprint_of, name};

/// What the bank calls a payment in one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    pub account_id: Uuid,
    pub fingerprint: String,
    pub name: String,
}

impl Concept {
    /// The transaction's concept: `None` for money that comes in and for a text without words,
    /// neither of which can be told to be a charge's.
    #[must_use]
    pub fn of(transaction: &Transaction) -> Option<Self> {
        let fingerprint = fingerprint_of(transaction);

        (transaction.amount < 0 && !fingerprint.is_empty()).then(|| Self {
            account_id: transaction.account_id,
            fingerprint,
            name: name(transaction),
        })
    }

    /// The key of the charge the concept makes on its own.
    #[must_use]
    pub fn key(&self) -> String {
        RecurringCharge::key_of(self.account_id, &self.fingerprint)
    }
}

/// The concepts linked in a space, oldest link first.
#[derive(Default)]
pub struct RecurringLinks(Vec<ForecastRecurringLink>);

impl RecurringLinks {
    /// # Errors
    ///
    /// Fails when the links can't be read.
    pub async fn of_space(user_id: Uuid, space_id: Uuid) -> laravel::Result<Self> {
        let links = ForecastRecurringLink::query()
            .filter(
                ForecastRecurringLink::user_id.eq(user_id)
                    & ForecastRecurringLink::for_space(space_id)
                    & ForecastRecurringLink::status.eq(RecurringLinkStatus::Linked),
            )
            .order_by(ForecastRecurringLink::created_at)
            .order_by(ForecastRecurringLink::id)
            .get()
            .await?;

        Ok(Self(links))
    }

    /// The link that puts the concept straight into another charge.
    pub(super) fn link_of(&self, concept_key: &str) -> Option<&ForecastRecurringLink> {
        self.0.iter().find(|link| link.concept_key == concept_key)
    }

    /// The last link on the way from a concept to the charge it ends up in, `None` for one that is
    /// its own.
    pub(super) fn link_to_root(&self, concept_key: &str) -> Option<&ForecastRecurringLink> {
        self.path(concept_key).last()
    }

    /// The links from a concept to the charge it ends up in.
    pub(super) fn path(&self, concept_key: &str) -> impl Iterator<Item = &ForecastRecurringLink> {
        std::iter::successors(self.link_of(concept_key), |link| self.link_of(&link.charge_key))
            // Bounded, so rows that made a cycle couldn't hang the page.
            .take(self.0.len())
    }

    /// The links that go through the concept: what moves with it to another charge.
    pub(super) fn through(&self, concept_key: &str) -> Vec<&ForecastRecurringLink> {
        self.0
            .iter()
            .filter(|link| self.path(&link.concept_key).any(|step| step.charge_key == concept_key))
            .collect()
    }

    /// The key of the charge a concept ends up in: its own when it isn't linked.
    #[must_use]
    pub fn root_key<'a>(&'a self, concept_key: &'a str) -> &'a str {
        self.link_to_root(concept_key)
            .map_or(concept_key, |link| &link.charge_key)
    }

    /// Every link that ends up in the charge.
    #[must_use]
    pub fn into_charge(&self, charge_key: &str) -> Vec<&ForecastRecurringLink> {
        self.0
            .iter()
            .filter(|link| self.root_key(&link.concept_key) == charge_key)
            .collect()
    }

    /// The groups with each linked concept's payments in its charge's, under the charge's own
    /// fingerprint even when none of its payments are left, oldest first.
    #[must_use]
    pub fn merge<'a>(&self, groups: Vec<(String, Vec<&'a Transaction>)>) -> Vec<(String, Vec<&'a Transaction>)> {
        if self.0.is_empty() {
            return groups;
        }

        let mut merged: Vec<(String, Vec<&Transaction>)> = Vec::new();
        let mut positions: HashMap<String, usize> = HashMap::new();
        for (fingerprint, charges) in groups {
            if fingerprint.is_empty() || charges[0].amount > 0 {
                merged.push((fingerprint, charges));
                continue;
            }
            let key = RecurringCharge::key_of(charges[0].account_id, &fingerprint);
            let (root, fingerprint) = match self.link_to_root(&key) {
                Some(link) => (link.charge_key.clone(), link.charge_fingerprint.clone()),
                None => (key, fingerprint),
            };
            let position = *positions.entry(root).or_insert_with(|| {
                merged.push((fingerprint, Vec::new()));
                merged.len() - 1
            });
            merged[position].1.extend(charges);
        }
        for (_, charges) in &mut merged {
            charges.sort_by_key(|charge| (charge.transaction_date, charge.id));
        }

        merged
    }

    /// The groups, as they came, of the charges with linked concepts that aren't in `found`.
    #[must_use]
    pub fn apart<'a>(
        &self,
        mut groups: Vec<(String, Vec<&'a Transaction>)>,
        found: &HashSet<String>,
    ) -> Vec<(String, Vec<&'a Transaction>)> {
        groups.retain(|(fingerprint, charges)| {
            if self.0.is_empty() || fingerprint.is_empty() || charges[0].amount > 0 {
                return false;
            }
            let key = RecurringCharge::key_of(charges[0].account_id, fingerprint);
            let root = self.root_key(&key);

            !found.contains(root) && self.0.iter().any(|link| link.charge_key == root)
        });

        groups
    }
}

/// The charge would stop being one with the concept's payments in it.
#[derive(Debug)]
struct BreaksTheCharge;

impl fmt::Display for BreaksTheCharge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the linked payments don't make a recurring charge")
    }
}

impl std::error::Error for BreaksTheCharge {}

/// Puts a concept into a charge, or into the one that charge is linked to, and whether it is there
/// now. It isn't when they are of different accounts or the payments together don't repeat, which
/// would take the charge out of the list with no way back.
///
/// The user's link replaces a rejected one and takes the concept out of the charge it was in, which
/// counts as rejecting that one. An automatic link does neither. A charge the user gave no kind takes
/// the one they gave the concept.
///
/// # Errors
///
/// Fails when the links or the history can't be read, or the link stored.
pub async fn link(
    user: &User,
    space_id: Uuid,
    charge: &Concept,
    concept: &Concept,
    source: RecurringLinkSource,
) -> laravel::Result<bool> {
    if charge.account_id != concept.account_id {
        return Ok(false);
    }

    let stored = db::transaction(async |_| {
        // One link at a time per account: two at once could link each charge to the other, or a
        // concept to both.
        lock_account(charge.account_id).await?;
        store_link(user, space_id, charge, concept, source).await
    })
    .await;
    match stored {
        Ok(linked) => {
            recurring::forget(user.id, space_id).await?;
            Ok(linked)
        }
        Err(error) if error.downcast_ref::<BreaksTheCharge>().is_some() => Ok(false),
        Err(error) => Err(error),
    }
}

/// Holds the account's row, so its links and created charges change one at a time.
pub(super) async fn lock_account(account_id: Uuid) -> laravel::Result<()> {
    Account::query()
        .filter(Account::id.eq(account_id))
        .lock_for_update()
        .first()
        .await?;

    Ok(())
}

async fn store_link(
    user: &User,
    space_id: Uuid,
    charge: &Concept,
    concept: &Concept,
    source: RecurringLinkSource,
) -> laravel::Result<bool> {
    let links = RecurringLinks::of_space(user.id, space_id).await?;
    let (charge_key, concept_key) = (charge.key(), concept.key());
    let root = links
        .link_to_root(&charge_key)
        .map_or_else(|| charge.clone(), charge_of);
    let root_key = root.key();
    if links.root_key(&concept_key) == root_key {
        return Ok(true);
    }

    let current = links.link_of(&concept_key);
    if source == RecurringLinkSource::Auto
        && (current.is_some()
            || Rejections::of_space(user.id, space_id)
                .await?
                .has(&links, &root_key, &concept_key))
    {
        return Ok(false);
    }
    take_out(&links, &concept_key).await?;
    store(user.id, space_id, &root, concept, RecurringLinkStatus::Linked, source).await?;
    keep_kind(user.id, space_id, &root_key, &concept_key).await?;

    let charges = recurring::for_user(user.id, space_id, user.local_today()).await?;
    let paid = match charges.into_iter().find(|charge| charge.key == root_key) {
        Some(charge) => {
            Transaction::query()
                .filter(Transaction::id.is_in(charge.transaction_ids))
                .get()
                .await?
        }
        None => Vec::new(),
    };
    if !paid
        .iter()
        .any(|payment| fingerprint_of(payment) == concept.fingerprint)
    {
        return Err(BreaksTheCharge.into());
    }

    Ok(true)
}

/// Makes the charge of `main` out of it and the other concepts, each taken out of the one it was in.
/// For a transaction that holds the account's row, as [`link`]'s does.
pub(super) async fn gather(user_id: Uuid, space_id: Uuid, main: &Concept, others: &[Concept]) -> laravel::Result<()> {
    let main_key = main.key();
    take_out(&RecurringLinks::of_space(user_id, space_id).await?, &main_key).await?;
    for concept in others {
        let links = RecurringLinks::of_space(user_id, space_id).await?;
        let concept_key = concept.key();
        if links.root_key(&concept_key) == main_key {
            continue;
        }
        take_out(&links, &concept_key).await?;
        let (status, source) = (RecurringLinkStatus::Linked, RecurringLinkSource::User);
        store(user_id, space_id, main, concept, status, source).await?;
    }

    Ok(())
}

async fn take_out(links: &RecurringLinks, concept_key: &str) -> laravel::Result<()> {
    match links.link_of(concept_key) {
        Some(link) => mark_rejected(&mut link.clone()).await,
        None => Ok(()),
    }
}

/// The charge some concept is or was linked to, by its key, whether or not it is still paid.
///
/// # Errors
///
/// Fails when the links can't be read.
pub async fn once_linked_charge(user_id: Uuid, space_id: Uuid, charge_key: &str) -> laravel::Result<Option<Concept>> {
    Ok(ForecastRecurringLink::query()
        .filter(
            ForecastRecurringLink::user_id.eq(user_id)
                & ForecastRecurringLink::for_space(space_id)
                & ForecastRecurringLink::charge_key.eq(charge_key),
        )
        .first()
        .await?
        .map(|link| charge_of(&link)))
}

fn charge_of(link: &ForecastRecurringLink) -> Concept {
    Concept {
        account_id: link.account_id,
        fingerprint: link.charge_fingerprint.clone(),
        name: link.charge_name.clone(),
    }
}

/// Gives the charge the kind the user gave the concept when it was a charge of its own, unless they
/// gave the charge one too.
async fn keep_kind(user_id: Uuid, space_id: Uuid, charge_key: &str, concept_key: &str) -> laravel::Result<()> {
    let kinds = ForecastRecurringKind::query()
        .filter(
            ForecastRecurringKind::user_id.eq(user_id)
                & ForecastRecurringKind::for_space(space_id)
                & ForecastRecurringKind::charge_key.is_in([charge_key, concept_key])
                & ForecastRecurringKind::source.eq(RecurringChargeKindSource::User),
        )
        .get()
        .await?;
    let given_to = |key: &str| {
        kinds
            .iter()
            .find(|kind| kind.charge_key == key)
            .and_then(|kind| kind.kind)
    };
    let (None, Some(kind @ (RecurringChargeKind::Subscription | RecurringChargeKind::Fixed))) =
        (given_to(charge_key), given_to(concept_key))
    else {
        return Ok(());
    };

    recurring::set_kind(user_id, space_id, charge_key, Some(kind)).await
}

/// The pairs the user said aren't the same charge.
pub struct Rejections(Vec<ForecastRecurringLink>);

impl Rejections {
    /// # Errors
    ///
    /// Fails when the links can't be read.
    pub async fn of_space(user_id: Uuid, space_id: Uuid) -> laravel::Result<Self> {
        let rejected = ForecastRecurringLink::query()
            .filter(
                ForecastRecurringLink::user_id.eq(user_id)
                    & ForecastRecurringLink::for_space(space_id)
                    & ForecastRecurringLink::status.eq(RecurringLinkStatus::Rejected),
            )
            .get()
            .await?;

        Ok(Self(rejected))
    }

    /// Whether the two were rejected, whichever was linked to the other and whatever that charge has
    /// been linked to since.
    #[must_use]
    pub fn has(&self, links: &RecurringLinks, charge_key: &str, concept_key: &str) -> bool {
        self.0.iter().any(|link| {
            let pair = (links.root_key(&link.charge_key), link.concept_key.as_str());
            pair == (charge_key, concept_key) || pair == (concept_key, charge_key)
        })
    }
}

async fn store(
    user_id: Uuid,
    space_id: Uuid,
    charge: &Concept,
    concept: &Concept,
    status: RecurringLinkStatus,
    source: RecurringLinkSource,
) -> laravel::Result<()> {
    ForecastRecurringLink::update_or_create(
        ForecastRecurringLink::user_id.eq(user_id)
            & ForecastRecurringLink::space_id.eq(Some(space_id))
            & ForecastRecurringLink::charge_key.eq(charge.key())
            & ForecastRecurringLink::concept_key.eq(concept.key()),
        create!(ForecastRecurringLink {
            account_id: concept.account_id,
            charge_fingerprint: charge.fingerprint.as_str(),
            charge_name: charge.name.as_str(),
            fingerprint: concept.fingerprint.as_str(),
            name: concept.name.as_str(),
            status: status,
            source: source,
            ..
        }),
    )
    .await?;

    Ok(())
}

async fn mark_rejected(link: &mut ForecastRecurringLink) -> laravel::Result<()> {
    update!(link {
        status: RecurringLinkStatus::Rejected,
        source: RecurringLinkSource::User,
    })
    .await
}

/// Takes a linked concept out of its charge. The row stays as rejected, so it isn't linked again
/// automatically.
///
/// # Errors
///
/// Fails when the link can't be stored.
pub async fn unlink(link: &mut ForecastRecurringLink) -> laravel::Result<()> {
    mark_rejected(link).await?;
    if let Some(space_id) = link.space_id {
        recurring::forget(link.user_id, space_id).await?;
    }

    Ok(())
}

/// Takes a linked concept out of its charge and back into the one it was in, by the link it had
/// there: that charge may have left the list since, and [`link`] would refuse it. `false` when the
/// links changed meanwhile and there is no going back.
///
/// # Errors
///
/// Fails when the links can't be read or stored.
pub async fn move_back(link: &ForecastRecurringLink, previous_id: Uuid) -> laravel::Result<bool> {
    let Some(space_id) = link.space_id else {
        return Ok(false);
    };
    let moved = db::transaction(async |_| {
        // As when linking: one change at a time per account.
        lock_account(link.account_id).await?;
        let links = RecurringLinks::of_space(link.user_id, space_id).await?;
        let Some(mut current) = links
            .link_of(&link.concept_key)
            .filter(|current| current.id == link.id)
            .cloned()
        else {
            return Ok(false);
        };
        let Some(mut previous) = ForecastRecurringLink::find(previous_id).await?.filter(|previous| {
            previous.user_id == link.user_id
                && previous.space_id == link.space_id
                && previous.concept_key == link.concept_key
                // Linked to the concept since, they would go round in circles.
                && links.root_key(&previous.charge_key) != links.root_key(&link.concept_key)
        }) else {
            return Ok(false);
        };
        mark_rejected(&mut current).await?;
        update!(previous {
            status: RecurringLinkStatus::Linked
        })
        .await?;

        Ok(true)
    })
    .await?;
    if moved {
        recurring::forget(link.user_id, space_id).await?;
    }

    Ok(moved)
}

/// Keeps that the user said a concept isn't the charge's, so it isn't proposed again.
///
/// # Errors
///
/// Fails when the answer can't be stored.
pub async fn reject(user_id: Uuid, space_id: Uuid, charge: &Concept, concept: &Concept) -> laravel::Result<()> {
    store(
        user_id,
        space_id,
        charge,
        concept,
        RecurringLinkStatus::Rejected,
        RecurringLinkSource::User,
    )
    .await?;

    recurring::forget(user_id, space_id).await
}
