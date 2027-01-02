//! Recognizes the recurring charges the bank reworded: one that stopped arriving and a concept that
//! was first paid when its next payment was due. What leaves no doubt is linked, what leaves one is
//! asked, and the rest is left alone: a wrong link or a wrong question costs more than a missed one.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::models::{Transaction, User};
use crate::services::forecast::recurring::{History, RecurringCharge, detect};
use crate::services::forecast::recurring_links::{Concept, Rejections};
use crate::services::forecast::suggestions::{days_between, fingerprint_of, groups, name, not_recurring_keys};

/// How long ago a concept may have first arrived. Charges are judged as they were back then, so one
/// that looks stopped today still counts when the user hadn't opened the app.
pub(super) const LOOK_BACK_DAYS: i64 = 60;
/// How long after its due date a charge can still arrive under its own name.
const GRACE_DAYS: i64 = 3;
/// How far from the charge's due date the new concept may first arrive.
const DUE_BAND: i64 = 5;
/// The same when nothing but the amount and the date tells they are the same.
const WORDLESS_DUE_BAND: i64 = 3;
/// How far the price may move, as a share of the charge's last payment.
const PRICE_BAND: f64 = 0.25;
const MIN_WORD_LENGTH: usize = 4;
/// The shortest word that counts inside another ("youtube" in "youtubepremium").
const MIN_CONTAINED_LENGTH: usize = 5;

/// Words of four letters or more that say how something was paid, what kind of thing it is or where
/// it is billed from, in the languages the app speaks. They don't tell who is paid.
pub(super) const GENERIC_WORDS: &[&str] = &[
    // Spanish
    "pago",
    "pagos",
    "compra",
    "compras",
    "recibo",
    "recibos",
    "tarjeta",
    "tarj",
    "cargo",
    "cargos",
    "cobro",
    "adeudo",
    "adeudos",
    "domiciliacion",
    "domiciliación",
    "domiciliado",
    "transferencia",
    "transferencias",
    "transf",
    "traspaso",
    "cuota",
    "cuotas",
    "factura",
    "facturas",
    "suscripcion",
    "suscripción",
    "mensual",
    "mensualidad",
    "trimestral",
    "anual",
    "periodico",
    "periódico",
    "servicio",
    "servicios",
    "digital",
    "digitales",
    "concepto",
    "contrato",
    "cliente",
    "clientes",
    "cuenta",
    "banco",
    "credito",
    "crédito",
    "debito",
    "débito",
    "comercio",
    "tienda",
    "internet",
    "online",
    "favor",
    "para",
    "desde",
    "comision",
    "comisión",
    "seguro",
    "seguros",
    "sociedad",
    "grupo",
    "efectivo",
    "cajero",
    "movimiento",
    "contactless",
    "recurrente",
    "recurrentes",
    "españa",
    "espana",
    "madrid",
    "barcelona",
    "valencia",
    "sevilla",
    // English
    "payment",
    "payments",
    "purchase",
    "card",
    "bill",
    "bills",
    "billing",
    "invoice",
    "receipt",
    "direct",
    "debit",
    "credit",
    "transfer",
    "standing",
    "order",
    "subscription",
    "subscriptions",
    "membership",
    "monthly",
    "yearly",
    "annual",
    "recurring",
    "service",
    "services",
    "account",
    "customer",
    "bank",
    "fees",
    "charge",
    "charges",
    "store",
    "shop",
    "from",
    "with",
    "insurance",
    "premium",
    "plus",
    "limited",
    "gmbh",
    "sepa",
    "visa",
    "mastercard",
    "maestro",
    "paypal",
    "sumup",
    "stripe",
    "klarna",
    "zettle",
    "square",
    "redsys",
    "bizum",
    "http",
    "https",
    "spain",
    "ireland",
    "dublin",
    "amsterdam",
    "luxembourg",
    "london",
    // French
    "paiement",
    "paiements",
    "achat",
    "achats",
    "carte",
    "facture",
    "prelevement",
    "prélèvement",
    "prelevements",
    "prélèvements",
    "crédit",
    "débit",
    "récurrent",
    "recurrent",
    "virement",
    "abonnement",
    "abonnements",
    "mensuel",
    "mensuelle",
    "annuel",
    "cotisation",
    "echeance",
    "échéance",
    "compte",
    "banque",
    "client",
    "frais",
    "magasin",
    "assurance",
    "paris",
    "pour",
    "avec",
];

/// What makes a suggestion plausible but not certain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurringSuggestionReason {
    /// Nothing in the two texts says they are the same.
    SameAmountAndDate,
    PriceChanged,
    /// Another charge or another new concept would fit as well.
    SeveralCandidates,
}

/// A new concept that may be a charge's, for the user to say. Amounts are positive, in minor units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecurringSuggestion {
    pub charge: Concept,
    pub currency_code: String,
    /// What the charge's last payment took, and when.
    pub charge_amount: i64,
    pub charge_last_date: Date,
    pub concept: Concept,
    /// The concept's first payment.
    pub transaction_id: Uuid,
    pub amount: i64,
    pub date: Date,
    pub reason: RecurringSuggestionReason,
}

/// The concepts that took a charge's place.
#[derive(Default)]
pub struct Matches {
    /// The charge and the concept to link to it.
    pub automatic: Vec<(Concept, Concept)>,
    pub suggestions: Vec<RecurringSuggestion>,
}

/// # Errors
///
/// Fails when what the user rejected or said isn't recurring can't be read.
pub async fn find(user: &User, space_id: Uuid, history: &History, today: Date) -> laravel::Result<Matches> {
    let pairs = pairs(history, &Rejections::of_space(user.id, space_id).await?, today);
    if pairs.is_empty() {
        return Ok(Matches::default());
    }

    Ok(sort_out(&pairs, &not_recurring_keys(user.id, space_id).await?))
}

/// A charge that stopped arriving and a concept that may have taken its place.
struct Pair<'a> {
    charge: Concept,
    currency_code: String,
    last: &'a Transaction,
    concept: Concept,
    first: &'a Transaction,
    days_off: i64,
    /// Whether the charge had time to arrive under its own name. Until then it only makes the
    /// others doubtful.
    is_overdue: bool,
    shares_word: bool,
}

impl Pair<'_> {
    fn same_amount(&self) -> bool {
        self.last.amount == self.first.amount
    }

    fn is_plausible(&self) -> bool {
        self.shares_word || (self.same_amount() && self.days_off <= WORDLESS_DUE_BAND)
    }

    fn competes_with(&self, other: &Self) -> bool {
        (self.charge == other.charge) != (self.concept == other.concept)
    }

    fn has_rivals(&self, pairs: &[Self]) -> bool {
        pairs.iter().any(|other| self.competes_with(other))
    }

    /// The likeliest first.
    fn rank(&self) -> (Reverse<bool>, i64, Uuid, Uuid) {
        (Reverse(self.same_amount()), self.days_off, self.last.id, self.first.id)
    }
}

/// The charge that looks like the concept's, by its key, and whether both take the same: what would
/// be linked or asked about, without waiting for the charge to be late.
pub(super) fn likely_charge(
    history: &History,
    rejections: &Rejections,
    not_recurring: &HashSet<String>,
    concept_key: &str,
    today: Date,
) -> Option<(String, bool)> {
    let pairs = pairs(history, rejections, today);

    pairs
        .iter()
        .filter(|pair| pair.concept.key() == concept_key && !not_recurring.contains(&pair.charge.key()))
        .filter(|pair| pair.shares_word || !pair.has_rivals(&pairs))
        .min_by_key(|pair| pair.rank())
        .map(|pair| (pair.charge.key(), pair.same_amount()))
}

/// Every plausible pair the user hasn't rejected.
fn pairs<'a>(history: &'a History, rejections: &Rejections, today: Date) -> Vec<Pair<'a>> {
    let since = today.saturating_sub(LOOK_BACK_DAYS.days());
    let own_concepts = groups(&history.transactions);
    let fingerprints: HashSet<&str> = own_concepts
        .iter()
        .filter(|(_, payments)| payments[0].amount < 0)
        .map(|(fingerprint, _)| fingerprint.as_str())
        .collect();
    let payments: HashMap<String, (String, Vec<&Transaction>)> = history
        .links
        .merge(own_concepts.clone())
        .into_iter()
        .filter(|(fingerprint, payments)| !fingerprint.is_empty() && payments[0].amount < 0)
        .map(|(fingerprint, payments)| {
            let key = RecurringCharge::key_of(payments[0].account_id, &fingerprint);
            (key, (fingerprint, payments))
        })
        .collect();
    let arrivals: Vec<(&String, &(String, Vec<&Transaction>))> = payments
        .iter()
        .filter(|(key, (_, payments))| {
            payments[0].transaction_date >= since
                && !history.legs.contains_key(&payments[0].id)
                && history.links.into_charge(key).is_empty()
                // The user said it is a charge of its own.
                && !history.is_created(key)
        })
        .collect();
    if arrivals.is_empty() {
        return Vec::new();
    }

    let mut pairs = Vec::new();
    for charge in history.charges(since) {
        let due = charge.next_charge_on;
        let (Some(original), Some((_, paid))) = (charge.concept(), payments.get(&charge.key)) else {
            continue;
        };
        let last = *paid.last().expect("a charge has payments");
        let fitting: Vec<(&str, &[&Transaction])> = arrivals
            .iter()
            .map(|(key, (fingerprint, arrived))| (key, fingerprint.as_str(), arrived.as_slice()))
            .filter(|(key, _, arrived)| {
                fits(last, due, arrived[0]) && !rejections.has(&history.links, &charge.key, key)
            })
            .map(|(_, fingerprint, arrived)| (fingerprint, arrived))
            .collect();
        let own: HashSet<String> = paid.iter().map(|payment| fingerprint_of(payment)).collect();
        // Another that fits as well makes the charge doubtful, not the word they share with it.
        let others: Vec<&str> = fingerprints
            .iter()
            .copied()
            .filter(|other| !own.contains(*other) && !fitting.iter().any(|(fingerprint, _)| fingerprint == other))
            .collect();
        for (fingerprint, arrived) in fitting {
            let first = arrived[0];
            let pair = Pair {
                charge: original.clone(),
                currency_code: charge.currency_code.clone(),
                last,
                concept: Concept {
                    account_id: first.account_id,
                    fingerprint: fingerprint.to_owned(),
                    name: name(first),
                },
                first,
                days_off: days_between(due, first.transaction_date),
                is_overdue: due.saturating_add(GRACE_DAYS.days()) <= today,
                shares_word: own
                    .iter()
                    .any(|own| share_a_distinctive_word(own, fingerprint, &others)),
            };
            if pair.is_plausible() && (charge.created_by_user || goes_on(history, &original, paid, arrived, today)) {
                pairs.push(pair);
            }
        }
    }

    pairs
}

/// Whether a concept that first arrived with `first` was due when the charge was, at about its price.
#[allow(clippy::cast_precision_loss, reason = "minor-unit amounts, far below 2^52")]
fn fits(last: &Transaction, due: Date, first: &Transaction) -> bool {
    first.account_id == last.account_id
        && first.transaction_date > last.transaction_date
        && days_between(due, first.transaction_date) <= DUE_BAND
        && (last.amount - first.amount).abs() as f64 <= last.amount.abs() as f64 * PRICE_BAND
}

/// Whether the payments of both still make a charge that hasn't stopped, without which the link is
/// refused.
fn goes_on(history: &History, charge: &Concept, paid: &[&Transaction], arrived: &[&Transaction], today: Date) -> bool {
    let together = [paid, arrived].concat();

    !detect(&[(charge.fingerprint.clone(), together)], &history.legs, today).is_empty()
}

/// Whether two concepts have a word in common that none of the others has.
fn share_a_distinctive_word(one: &str, two: &str, others: &[&str]) -> bool {
    let is_distinctive = |word: &str| {
        !others
            .iter()
            .flat_map(|other| other.split(' '))
            .any(|other| other == word || (word.chars().count() >= MIN_CONTAINED_LENGTH && other.contains(word)))
    };

    one.split(' ').any(|word| {
        two.split(' ')
            .any(|other| shared_word(word, other).is_some_and(is_distinctive))
    })
}

/// The word two have in common: the same one, or the shorter when it is inside the other.
fn shared_word<'a>(one: &'a str, other: &'a str) -> Option<&'a str> {
    let (short, long) = if one.len() <= other.len() {
        (one, other)
    } else {
        (other, one)
    };
    let min_length = if short == long {
        MIN_WORD_LENGTH
    } else {
        MIN_CONTAINED_LENGTH
    };

    (short.chars().count() >= min_length
        && long.contains(short)
        && !GENERIC_WORDS.contains(&short)
        && !GENERIC_WORDS.contains(&long))
    .then_some(short)
}

/// Tells the pairs to link from the ones to ask about, at most one for each charge and concept.
fn sort_out(pairs: &[Pair<'_>], not_recurring: &HashSet<String>) -> Matches {
    let mut matches = Matches::default();
    let mut doubtful: Vec<(&Pair<'_>, RecurringSuggestionReason)> = Vec::new();
    for pair in pairs {
        if !pair.is_overdue || not_recurring.contains(&pair.charge.key()) || not_recurring.contains(&pair.concept.key())
        {
            continue;
        }
        let reason = match (pair.shares_word, pair.same_amount(), pair.has_rivals(pairs)) {
            (true, true, false) => {
                matches.automatic.push((pair.charge.clone(), pair.concept.clone()));
                continue;
            }
            (true, false, _) => RecurringSuggestionReason::PriceChanged,
            (true, true, true) => RecurringSuggestionReason::SeveralCandidates,
            (false, _, false) => RecurringSuggestionReason::SameAmountAndDate,
            (false, _, true) => continue,
        };
        doubtful.push((pair, reason));
    }

    doubtful.sort_by_key(|(pair, _)| pair.rank());
    for (pair, reason) in doubtful {
        if matches
            .suggestions
            .iter()
            .any(|asked| asked.charge == pair.charge || asked.concept == pair.concept)
        {
            continue;
        }
        matches.suggestions.push(RecurringSuggestion {
            charge: pair.charge.clone(),
            currency_code: pair.currency_code.clone(),
            charge_amount: pair.last.amount.abs(),
            charge_last_date: pair.last.transaction_date,
            concept: pair.concept.clone(),
            transaction_id: pair.first.id,
            amount: pair.first.amount.abs(),
            date: pair.first.transaction_date,
            reason,
        });
    }

    matches
}
