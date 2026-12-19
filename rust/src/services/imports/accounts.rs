//! The accounts side of a full import: `ImportAccountWriter`, `ImportAccountMap`, `ImportIban` and
//! the accounts `ImportPlanValidator` lets an import write into.

use std::collections::{HashMap, HashSet};

use laravel::db::{self, Condition};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::actions::account_details::CreditCardChanges;
use crate::actions::accounts::{self, NewAccount};
use crate::currencies;
use crate::enums::{AccountType, ImportAccountAction};
use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Account, Bank, Import, User};
use crate::services::imports::banks;

/// The account types an import may create or write into: those that keep a ledger.
pub const TRANSACTIONAL_TYPES: [AccountType; 4] = [
    AccountType::Checking,
    AccountType::Savings,
    AccountType::CreditCard,
    AccountType::Others,
];

/// The accounts an import may write into: the user's own live manual ones in the space, not
/// archived, that keep a ledger (`ImportPlanValidator::mappableAccounts`).
#[must_use]
pub fn mappable(user_id: Uuid, space_id: Option<Uuid>) -> Condition {
    let space = space_id.map_or_else(|| Account::space_id.is_null(), Account::for_space);

    Account::user_id.eq(user_id)
        & space
        & Account::banking_connection_id.is_null()
        & Account::archived_at.is_null()
        & Account::r#type.is_in(TRANSACTIONAL_TYPES)
        & Account::not_deleted()
}

/// Why the import fails when an account it was mapped onto can't take rows any more.
pub const MAPPED_ACCOUNT_GONE: &str = "The account picked for the import can no longer receive imported transactions.";

/// Where each account of the file ended up: an account the import created, one of the user's own
/// it was mapped onto, the account another was merged into, or nowhere.
#[derive(Default)]
pub struct AccountMap {
    targets: HashMap<String, Account>,
    balance_keys: HashSet<String>,
    preexisting_ids: HashSet<Uuid>,
}

impl AccountMap {
    fn assign(&mut self, key: String, account: Account, owns_balances: bool, preexisting: bool) {
        if owns_balances {
            self.balance_keys.insert(key.clone());
        }
        if preexisting {
            self.preexisting_ids.insert(account.id);
        }
        self.targets.insert(key, account);
    }

    /// The account a file account's movements go to.
    #[must_use]
    pub fn target_for(&self, key: &str) -> Option<&Account> {
        self.targets.get(key)
    }

    /// The account a file account's balances go to: a merged or skipped account's balances stay
    /// out, as do a credit card's, which has a limit instead.
    #[must_use]
    pub fn balance_target_for(&self, key: &str) -> Option<&Account> {
        self.balance_keys
            .contains(key)
            .then(|| self.target_for(key))
            .flatten()
            .filter(|account| account.r#type.has_balance())
    }

    /// Whether the account held data before the import, so its rows are checked for duplicates.
    #[must_use]
    pub fn is_preexisting(&self, account: &Account) -> bool {
        self.preexisting_ids.contains(&account.id)
    }

    /// What a later run needs to carry on: account ids rather than models.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let targets: serde_json::Map<String, Value> = self
            .targets
            .iter()
            .map(|(key, account)| (key.clone(), json!(account.id)))
            .collect();

        json!({
            "targets": targets,
            "balance_keys": self.balance_keys,
            "preexisting_ids": self.preexisting_ids,
        })
    }

    pub async fn from_value(data: Option<&Value>) -> laravel::Result<Self> {
        let ids = |name: &str| -> Vec<String> {
            data.and_then(|data| data.get(name))
                .and_then(Value::as_array)
                .map(|items| items.iter().filter_map(|id| id.as_str().map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        let target_ids: Vec<(String, Uuid)> = data
            .and_then(|data| data.get("targets"))
            .and_then(Value::as_object)
            .map(|targets| {
                targets
                    .iter()
                    .filter_map(|(key, id)| Some((key.clone(), id.as_str()?.parse().ok()?)))
                    .collect()
            })
            .unwrap_or_default();
        let accounts: HashMap<Uuid, Account> = Account::query()
            .filter(
                Account::id.is_in(target_ids.iter().map(|(_, id)| *id).collect::<Vec<_>>()) & Account::not_deleted(),
            )
            .get()
            .await?
            .into_iter()
            .map(|account| (account.id, account))
            .collect();

        Ok(Self {
            targets: target_ids
                .into_iter()
                .filter_map(|(key, id)| Some((key, accounts.get(&id)?.clone())))
                .collect(),
            balance_keys: ids("balance_keys").into_iter().collect(),
            preexisting_ids: ids("preexisting_ids").iter().filter_map(|id| id.parse().ok()).collect(),
        })
    }
}

/// Turns the accounts plan into real accounts: creates the new ones, resolves the ones mapped onto
/// an account the user has, and points merged ones where their rows belong.
pub async fn write(import: &mut Import, plan: &[Value]) -> laravel::Result<AccountMap> {
    let user = User::find_or_fail(import.user_id).await?;
    let mut map = AccountMap::default();
    let mut own_banks: HashMap<String, Uuid> = HashMap::new();
    let mut banks_created = 0;
    let with_action = |action: &'static str| {
        plan.iter()
            .filter(move |entry| entry["action"].as_str() == Some(action))
    };

    for entry in in_creation_order(&user, with_action("create").collect()).await? {
        let bank_id = bank_id_for(import, entry, &mut own_banks, &mut banks_created).await?;
        let account = create(import, &user, entry, bank_id).await?;
        map.assign(key_of(entry), account, true, false);
    }

    for entry in with_action("map") {
        let account = Account::query()
            .filter(Account::id.eq(uuid(entry, "target_account_id")) & mappable(import.user_id, import.space_id))
            .first()
            .await?
            .ok_or_else(|| laravel::Error::msg(MAPPED_ACCOUNT_GONE))?;
        map.assign(key_of(entry), account, true, true);
    }

    for entry in with_action("merge") {
        if let Some(target) = map.target_for(&text(entry, "merge_into_key")).cloned() {
            let preexisting = map.is_preexisting(&target);
            map.assign(key_of(entry), target, false, preexisting);
        }
    }

    import
        .record_stats(json!({ "accounts": {
            "created": with_action("create").count(),
            "mapped": with_action("map").count(),
            "banks_created": banks_created,
        }}))
        .await?;

    Ok(map)
}

/// The first account a user has sets their main currency, and not every account currency may be
/// one: a user starting with none gets an account in a currency that can be created first.
async fn in_creation_order<'a>(user: &User, mut creates: Vec<&'a Value>) -> laravel::Result<Vec<&'a Value>> {
    let has_accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .exists()
        .await?;
    if !has_accounts {
        let primary: Vec<&str> = currencies::primary_codes().collect();
        creates.sort_by_key(|entry| {
            usize::from(
                !entry["currency_code"]
                    .as_str()
                    .is_some_and(|code| primary.contains(&code)),
            )
        });
    }

    Ok(creates)
}

/// Created and tied to the import in one transaction, as PHP writes it at once: an account left
/// without its `import_id` would be one the undo can't find.
async fn create(import: &Import, user: &User, entry: &Value, bank_id: Option<Uuid>) -> laravel::Result<Account> {
    let r#type: AccountType = serde_json::from_value(entry["type"].clone())?;
    let iban = normalize_iban(entry["iban"].as_str());

    db::transaction(async |_| {
        // Boxed: the account writer's future is large, and inside a transaction it overflows the
        // stack of a worker thread.
        let mut account = Box::pin(accounts::create(
            user,
            NewAccount {
                name: text(entry, "name"),
                bank_id,
                currency_code: text(entry, "currency_code"),
                r#type,
                balance: None,
                invested_amount: None,
                space_id: None,
                credit_card: CreditCardChanges::default(),
                real_estate: None,
                purchase_drawn_from: None,
                loan: None,
                linked_real_estate_account_id: None,
            },
        ))
        .await?;
        account
            .update()
            .space_id(import.space_id)
            .import_id(Some(import.id))
            .iban(iban.clone())
            .await?;
        account.space_id = import.space_id;
        account.import_id = Some(import.id);
        account.iban = iban;

        Ok(account)
    })
    .await
}

/// The bank picked, or a bank of the user's own named after the other app's when nothing in the
/// catalog matched. Every account naming the same bank shares it, and one the user already has
/// under that name is reused.
async fn bank_id_for(
    import: &Import,
    entry: &Value,
    own_banks: &mut HashMap<String, Uuid>,
    banks_created: &mut u32,
) -> laravel::Result<Option<Uuid>> {
    if let Some(bank_id) = entry["bank_id"].as_str().filter(|id| !id.trim().is_empty()) {
        return Ok(bank_id.parse().ok());
    }

    let name = entry["new_bank_name"].as_str().unwrap_or_default().trim();
    let normalized = banks::normalize_name(name);
    if name.is_empty() || entry["type"].as_str() == Some(AccountType::Others.as_str()) || normalized.is_empty() {
        return Ok(None);
    }
    if let Some(id) = own_banks.get(&normalized) {
        return Ok(Some(*id));
    }

    let existing = Bank::query()
        .filter(Bank::user_id.eq(import.user_id) & Bank::not_deleted())
        .get()
        .await?
        .into_iter()
        .find(|bank| banks::normalize_name(&bank.name) == normalized);
    let id = match existing {
        Some(bank) => bank.id,
        None => {
            *banks_created += 1;
            Bank::create()
                .name(name)
                .user_id(Some(import.user_id))
                .import_id(Some(import.id))
                .await?
                .id
        }
    };
    own_banks.insert(normalized, id);

    Ok(Some(id))
}

/// The new accounts the user chose to archive, once their rows are in. Only an account the import
/// created is ever archived.
pub async fn archive_marked(import: &Import, map: &AccountMap) -> laravel::Result<()> {
    let entries = import
        .plan_at("accounts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let marked = entries
        .iter()
        .filter(|entry| entry["action"] == json!(ImportAccountAction::Create) && entry["archive"] == json!(true));

    for entry in marked {
        let Some(account) = map.target_for(&key_of(entry)) else {
            continue;
        };
        if map.is_preexisting(account) {
            continue;
        }
        let Some(mut account) = Account::query()
            .filter(Account::id.eq(account.id) & Account::not_deleted())
            .first()
            .await?
        else {
            continue;
        };
        if !account.is_archived() {
            crate::actions::archive_account::set_archived(&mut account, true).await?;
        }
    }

    Ok(())
}

/// `ImportIban::normalize`: the IBAN without spaces, upper case, or `None` when it is masked or
/// not an IBAN at all (the wrong shape, or check digits that don't add up).
#[must_use]
pub fn normalize_iban(iban: Option<&str>) -> Option<String> {
    let raw = iban.unwrap_or_default();
    if raw.contains(['*', '•']) || raw.to_uppercase().contains("XX") {
        return None;
    }

    let normalized: String = raw
        .chars()
        .filter(|char| !char.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    let bytes = normalized.as_bytes();
    let shaped = (14..=34).contains(&bytes.len())
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..4].iter().all(u8::is_ascii_digit)
        && bytes[4..]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    if !shaped {
        return None;
    }

    let remainder = normalized[4..]
        .chars()
        .chain(normalized[..4].chars())
        .flat_map(|char| {
            char.to_digit(36)
                .map_or_else(String::new, |digit| digit.to_string())
                .into_bytes()
        })
        .fold(0_u32, |remainder, digit| {
            (remainder * 10 + u32::from(digit - b'0')) % 97
        });

    (remainder == 1).then_some(normalized)
}

fn uuid(entry: &Value, field: &str) -> Uuid {
    entry[field].as_str().and_then(|id| id.parse().ok()).unwrap_or_default()
}

fn key_of(entry: &Value) -> String {
    text(entry, "key")
}

fn text(entry: &Value, field: &str) -> String {
    match &entry[field] {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_only_real_ibans() {
        assert_eq!(
            normalize_iban(Some("es91 2100 0418 4502 0005 1332")).as_deref(),
            Some("ES9121000418450200051332")
        );
        assert_eq!(normalize_iban(Some("ES12 3456 7890 1234 5678 XXXX")), None);
        assert_eq!(normalize_iban(Some("ES9121000418450200051333")), None);
        assert_eq!(normalize_iban(Some("•••• 1332")), None);
        assert_eq!(normalize_iban(None), None);
    }
}
