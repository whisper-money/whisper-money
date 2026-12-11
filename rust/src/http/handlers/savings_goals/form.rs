//! The savings goal form requests: `StoreSavingsGoalRequest`, `UpdateSavingsGoalRequest` and
//! `UpdateSavingsGoalCountingRequest`, with the rules their concerns share
//! (`ValidatesSavingsGoalName`, `ValidatesOneOffSavingsTarget`, `ValidatesMonthlySavingsTarget`,
//! `ValidatesAutoTagAccount`, `NamesSavingsGoalAttributes`).
//!
//! Partial: Laravel's own rule messages are English (the Rust port has no `lang/*/validation.php`);
//! the app's messages and the field names are translated. Amounts in the bound messages are
//! formatted for English and dot-grouped European locales only (`Money::formatIn` uses ICU).
//!
//! Checked by hand rather than through `Valid<T>`: which rules apply depends on the goal's kind,
//! some messages are the app's own in the user's language, and the amount bounds are stated in
//! the user's money.

use laravel::db::{self, col};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::currencies;
use crate::enums::{AccountType, MonthlyTargetType, SavingsGoalKind};
use crate::http::handlers::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Label, SavingsGoal, User};
use crate::rules::{laravel_uuid, php_int};
use crate::services::savings_goals::{GoalChanges, MonthlyTarget};

/// The fields a goal form names in its messages (`NamesSavingsGoalAttributes::attributes`).
fn attribute(field: &str) -> String {
    let name = match field {
        "name" => "goal name",
        "kind" => "goal type",
        "target_amount" => "target amount",
        "initial_amount" => "amount already saved",
        "target_date" => "target date",
        "monthly_target_type" => "monthly target type",
        "monthly_target_amount" => "monthly amount",
        "monthly_target_rate" => "percentage of income",
        "notify_on_month_end_reminder" => "month-end reminder",
        "auto_tag_account_id" => "savings account",
        other => return other.replace('_', " "),
    };

    translate(name)
}

/// The submitted fields, trimmed, with blank strings read as `null` (the `web` group's
/// `TrimStrings` and `ConvertEmptyStringsToNull`), and the errors found so far.
pub struct Form<'a> {
    input: Map<String, Value>,
    user: &'a User,
    pub errors: InvalidInput,
}

impl<'a> Form<'a> {
    /// # Errors
    ///
    /// Fails when the body can't be read.
    pub fn read(request: &Request, user: &'a User) -> laravel::Result<Self> {
        let input: Map<String, Value> = request.parse()?;
        let input = input
            .into_iter()
            .map(|(field, value)| match value {
                Value::String(text) if text.trim().is_empty() => (field, Value::Null),
                Value::String(text) => (field, Value::String(text.trim().to_owned())),
                other => (field, other),
            })
            .collect();

        Ok(Self {
            input,
            user,
            errors: InvalidInput::new(),
        })
    }

    pub fn has(&self, field: &str) -> bool {
        self.input.contains_key(field)
    }

    fn filled(&self, field: &str) -> Option<&Value> {
        self.input.get(field).filter(|value| match value {
            Value::Null => false,
            Value::Array(items) => !items.is_empty(),
            _ => true,
        })
    }

    pub fn raw(&self, field: &str) -> Option<&Value> {
        self.input.get(field)
    }

    fn fail(&mut self, field: &str, message: impl Into<String>) {
        self.errors.add(field, message.into());
    }

    fn fail_rule(&mut self, field: &str, template: &str) {
        let message = template.replace(":attribute", &attribute(field));
        self.fail(field, message);
    }

    fn require(&mut self, field: &str) -> bool {
        let filled = self.filled(field).is_some();
        if !filled {
            self.fail_rule(field, "The :attribute field is required.");
        }
        filled
    }

    /// `[sometimes|]required|string|max:255|unique:labels,name` among the user's live labels,
    /// the goal's own label aside (`savingsGoalNameRules`).
    pub async fn name(&mut self, creating: bool, own_label: Option<Uuid>) -> laravel::Result<Option<String>> {
        if (!creating && !self.has("name")) || !self.require("name") {
            return Ok(None);
        }
        let Some(name) = self.raw("name").and_then(Value::as_str).map(str::to_owned) else {
            self.fail_rule("name", "The :attribute field must be a string.");
            return Ok(None);
        };
        if name.chars().count() > 255 {
            self.fail_rule("name", "The :attribute field must not be greater than 255 characters.");
            return Ok(None);
        }
        let mut taken = Label::user_id.eq(self.user.id) & Label::name.eq(&name) & Label::not_deleted();
        if let Some(own_label) = own_label {
            taken &= Label::id.ne(own_label);
        }
        if Label::query().filter(taken).exists().await? {
            self.fail("name", translate("You already have a label or goal with this name."));
            return Ok(None);
        }

        Ok(Some(name))
    }

    /// `integer|min:$min|max:MAX_AMOUNT`, the bounds stated in the user's money
    /// (`amountBoundMessages`).
    fn amount(&mut self, field: &str, min: i64) -> Option<i64> {
        let value = self.filled(field)?;
        let Some(amount) = integer(value) else {
            self.fail_rule(field, "The :attribute field must be an integer.");
            return None;
        };
        let bound = if amount < min {
            Some(("The :attribute must be at least :amount.", min))
        } else if amount > SavingsGoal::MAX_AMOUNT {
            Some(("The :attribute can't be more than :amount.", SavingsGoal::MAX_AMOUNT))
        } else {
            None
        };
        if let Some((template, limit)) = bound {
            let message = translate(template).replace(":attribute", &attribute(field)).replace(
                ":amount",
                &money(limit, &self.user.currency_code, &self.user.formatting_locale()),
            );
            self.fail(field, message);
            return None;
        }

        Some(amount)
    }

    /// `sometimes|boolean`.
    pub fn boolean(&mut self, field: &str) -> Option<bool> {
        let value = self.raw(field)?;
        let parsed = match value {
            Value::Bool(flag) => Some(*flag),
            Value::Number(number) => match number.as_i64() {
                Some(0) => Some(false),
                Some(1) => Some(true),
                _ => None,
            },
            Value::String(text) => match text.as_str() {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            },
            _ => None,
        };
        if parsed.is_none() && !value.is_null() {
            self.fail_rule(field, "The :attribute field must be true or false.");
        }
        parsed
    }

    /// `kind` on a new goal: `sometimes|enum`.
    pub fn kind(&mut self) -> SavingsGoalKind {
        match self.raw("kind") {
            None => SavingsGoalKind::OneOff,
            Some(value) => match value.as_str() {
                Some("monthly") => SavingsGoalKind::Monthly,
                Some("one_off") => SavingsGoalKind::OneOff,
                _ => {
                    self.fail_rule("kind", "The selected :attribute is invalid.");
                    SavingsGoalKind::OneOff
                }
            },
        }
    }

    /// `kind` on an edit: sending another kind than the goal's is refused, never a switch.
    pub fn same_kind(&mut self, goal: &SavingsGoal) {
        let sent = self.raw("kind").and_then(Value::as_str);
        let own = match goal.kind {
            SavingsGoalKind::OneOff => "one_off",
            SavingsGoalKind::Monthly => "monthly",
        };
        if self.has("kind") && sent != Some(own) {
            self.fail(
                "kind",
                translate("A savings goal can't switch between one-off and monthly."),
            );
        }
    }

    /// A one-off goal's total, starting amount and date (`oneOffTargetRules`).
    pub fn one_off_target(&mut self, creating: bool, today: Date, changes: &mut GoalChanges) {
        if (creating || self.has("target_amount")) && self.require("target_amount") {
            changes.target_amount = self.amount("target_amount", 1);
        }
        // Nullable on a new goal; on an edit `sometimes|required`.
        if creating || (self.has("initial_amount") && self.require("initial_amount")) {
            changes.initial_amount = self.amount("initial_amount", 0);
        }
        if self.has("target_date") {
            changes.target_date = Some(self.target_date(creating, today));
        }
    }

    /// `nullable|date_format:Y-m-d`, after today on a new goal (1900 on an edit, which keeps a
    /// passed date editable) and not past 2100.
    fn target_date(&mut self, creating: bool, today: Date) -> Option<Date> {
        let value = self.filled("target_date")?;
        let Some(date) = value.as_str().and_then(strict_day) else {
            self.fail("target_date", translate("Please enter a valid target date."));
            return None;
        };
        let floor_ok = if creating {
            date > today
        } else {
            date >= laravel::time::civil::date(1900, 1, 1)
        };
        if !floor_ok {
            let rule = if creating {
                "The :attribute field must be a date after today."
            } else {
                "The :attribute field must be a date after or equal to 1900-01-01."
            };
            self.fail_rule("target_date", rule);
            return None;
        }
        if date > laravel::time::civil::date(2100, 1, 1) {
            self.fail_rule(
                "target_date",
                "The :attribute field must be a date before or equal to 2100-01-01.",
            );
            return None;
        }

        Some(date)
    }

    /// A monthly goal's target (`monthlyTargetRules`): its type is required on a new goal, and on
    /// an edit alongside either value, so an amount sent without it fails instead of being dropped.
    pub fn monthly_target(&mut self, creating: bool, changes: &mut GoalChanges) {
        let values_sent =
            self.filled("monthly_target_amount").is_some() || self.filled("monthly_target_rate").is_some();
        if (creating || values_sent) && self.filled("monthly_target_type").is_none() {
            let message = if creating {
                "The :attribute field is required.".to_owned()
            } else {
                format!(
                    "The :attribute field is required when {} / {} is present.",
                    attribute("monthly_target_amount"),
                    attribute("monthly_target_rate")
                )
            };
            self.fail_rule("monthly_target_type", &message);
        }
        let kind = self.target_type();

        let amount = self
            .required_if_type("monthly_target_amount", kind, MonthlyTargetType::Amount, "amount")
            .then(|| self.amount("monthly_target_amount", 1))
            .flatten();
        let rate = self
            .required_if_type(
                "monthly_target_rate",
                kind,
                MonthlyTargetType::IncomeRate,
                "income_rate",
            )
            .then(|| self.rate())
            .flatten();
        changes.notify_on_month_end_reminder = self.boolean("notify_on_month_end_reminder");
        changes.monthly_target = kind.map(|kind| MonthlyTarget { kind, amount, rate });
    }

    /// `enum`: runs on a field sent empty too, which it refuses.
    fn target_type(&mut self) -> Option<MonthlyTargetType> {
        match self.raw("monthly_target_type")?.as_str() {
            Some("amount") => Some(MonthlyTargetType::Amount),
            Some("income_rate") => Some(MonthlyTargetType::IncomeRate),
            _ => {
                self.fail_rule("monthly_target_type", "The selected :attribute is invalid.");
                None
            }
        }
    }

    /// `nullable|required_if:monthly_target_type,$value`: whether the field has a value to check.
    fn required_if_type(
        &mut self,
        field: &str,
        kind: Option<MonthlyTargetType>,
        wanted: MonthlyTargetType,
        value: &str,
    ) -> bool {
        if self.filled(field).is_some() {
            return true;
        }
        if kind == Some(wanted) {
            let message = format!(
                "The :attribute field is required when {} is {value}.",
                attribute("monthly_target_type")
            );
            self.fail_rule(field, &message);
        }
        false
    }

    /// `numeric|gt:0|max:100|decimal:0,2`.
    fn rate(&mut self) -> Option<Decimal> {
        let field = "monthly_target_rate";
        let text = match self.filled(field)? {
            Value::Number(number) => number.to_string(),
            Value::String(text) => text.clone(),
            _ => String::new(),
        };
        let Some(rate) = text.parse::<f64>().ok().filter(|rate| rate.is_finite()) else {
            self.fail_rule(field, "The :attribute field must be a number.");
            return None;
        };
        if rate <= 0.0 {
            self.fail_rule(field, "The :attribute field must be greater than 0.");
            return None;
        }
        if rate > 100.0 {
            self.fail_rule(field, "The :attribute field must not be greater than 100.");
            return None;
        }
        // `decimal` reads the number as written, `^[+-]?\d*\.?(\d*)$`, so `1e1` fails it.
        let unsigned = text.strip_prefix(['+', '-']).unwrap_or(&text);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let written_plainly = whole.bytes().chain(fraction.bytes()).all(|byte| byte.is_ascii_digit());
        let parsed = text
            .parse::<Decimal>()
            .ok()
            .filter(|_| written_plainly && fraction.len() <= 2);
        if parsed.is_none() {
            self.fail_rule(field, "The :attribute field must have 0-2 decimal places.");
        }

        parsed
    }

    /// `nullable|uuid|exists` among the user's savings accounts of `space_id`, and fed by no other
    /// running goal (`autoTagAccountRules`).
    pub async fn auto_tag_account(
        &mut self,
        space_id: Uuid,
        except: Option<&SavingsGoal>,
    ) -> laravel::Result<Option<Uuid>> {
        let field = "auto_tag_account_id";
        let Some(value) = self.filled(field) else {
            return Ok(None);
        };
        let Some(account_id) = value.as_str().and_then(laravel_uuid) else {
            self.fail_rule(field, "The :attribute field must be a valid UUID.");
            return Ok(None);
        };
        let owned = db::table("accounts")
            .filter(
                col("id").eq(account_id)
                    & col("user_id").eq(self.user.id)
                    & col("type").eq(AccountType::Savings)
                    & col("space_id").eq(space_id),
            )
            .exists()
            .await?;
        if !owned {
            self.fail(field, translate("Pick one of your savings accounts."));
            return Ok(None);
        }
        if let Some(owner) = SavingsGoal::auto_tagging_account(account_id, except).await? {
            let message = translate(
                "This account already feeds “:goal”. Pick another one, or leave contributions to be linked by hand.",
            )
            .replace(":goal", &owner.name);
            self.fail(field, message);
            return Ok(None);
        }

        Ok(Some(account_id))
    }

    /// `required_if_accepted:auto_tag` on the account of a monthly goal: ticked, the rule needs an
    /// account.
    pub fn auto_tag_needs_account(&mut self) {
        let accepted = matches!(self.raw("auto_tag"), Some(Value::Bool(true)))
            || matches!(
                self.raw("auto_tag").and_then(Value::as_str),
                Some("1" | "true" | "yes" | "on")
            )
            || self.raw("auto_tag").and_then(Value::as_i64) == Some(1);
        if accepted && self.filled("auto_tag_account_id").is_none() {
            self.fail(
                "auto_tag_account_id",
                translate("Pick a savings account to tag contributions from, or untick automatic tagging."),
            );
        }
    }

    /// The checks passed, or every error found.
    ///
    /// # Errors
    ///
    /// Fails, as a validation error, when any check failed.
    pub fn finish(self) -> Result<(), InvalidInput> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(self.errors)
        }
    }
}

/// What PHP's `integer` rule accepts: an integer, or text `FILTER_VALIDATE_INT` reads as one.
fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => php_int(text),
        Value::Bool(true) => Some(1),
        _ => None,
    }
}

/// `date_format:Y-m-d`: a real day written exactly so.
fn strict_day(text: &str) -> Option<Date> {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7) {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });

    shaped.then(|| text.parse().ok()).flatten()
}

/// An amount in the reader's money (`Money::formatIn`): `€1,000.00` for English, `1.000,00 €` for
/// the dot-grouped European locales, with narrow no-break spaces.
fn money(minor: i64, currency: &str, locale: &str) -> String {
    let decimals = usize::from(currencies::decimals_of(currency));
    let factor = 10_i64.pow(u32::try_from(decimals).unwrap_or(0));
    let english = locale.starts_with("en");
    let (group, point) = if english { (',', '.') } else { ('.', ',') };

    let whole = (minor.abs() / factor).to_string();
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(group);
        }
        grouped.push(digit);
    }
    if decimals > 0 {
        grouped.push(point);
        grouped.push_str(&format!("{:0decimals$}", minor.abs() % factor));
    }
    let sign = if minor < 0 { "-" } else { "" };
    let symbol = match currency.to_ascii_uppercase().as_str() {
        "EUR" => "€".to_owned(),
        "USD" if english => "$".to_owned(),
        "GBP" => "£".to_owned(),
        code => code.to_owned(),
    };

    if english {
        let gap = if symbol.chars().count() > 1 { "\u{202F}" } else { "" };
        format!("{sign}{symbol}{gap}{grouped}")
    } else {
        format!("{sign}{grouped}\u{202F}{symbol}")
    }
}

#[cfg(test)]
mod tests {
    use super::money;

    #[test]
    fn amounts_read_in_the_users_money() {
        assert_eq!(money(100_000_000_000, "EUR", "en"), "€1,000,000,000.00");
        assert_eq!(money(1, "EUR", "es-ES"), "0,01\u{202F}€");
        assert_eq!(money(100_000_000_000, "EUR", "es-ES"), "1.000.000.000,00\u{202F}€");
        assert_eq!(money(0, "USD", "en-US"), "$0.00");
    }
}
