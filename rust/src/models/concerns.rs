//! The PHP app's model traits (`app/Models/Concerns`), shared by the models that use them.

use laravel::db::Condition;
use laravel::model::{Column, Draft, Model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;

/// `BelongsToSpace`: a row of a space (the tenant), filled on create from its owner's current
/// space unless the create sets `space_id` itself.
///
/// A model opts in by naming its two columns and calling [`fill_default_space`] from its
/// `creating` hook.
pub trait BelongsToSpace: Model {
    const USER_ID: Column<Self, Uuid>;
    const SPACE_ID: Column<Self, Option<Uuid>>;

    /// Rows of one space: `scopeForSpace`.
    #[must_use]
    fn for_space(space_id: Uuid) -> Condition {
        Self::SPACE_ID.eq(space_id)
    }
}

/// Gives a new row its owner's current space when the create left `space_id` empty, as
/// `BelongsToSpace::bootBelongsToSpace` does. A soft-deleted owner, like a missing one, leaves it
/// empty.
///
/// # Errors
///
/// Fails when the owner's space can't be read.
// @parity observer:App\Models\Concerns\BelongsToSpace::creating partial
// Partial: `Account`, `BankingConnection`, `Transaction` (which tries its account's space first),
// `Category`, `Label`, `AutomationRule`, `SavedFilter`, `Budget`, `SavingsGoal` and the forecast models
// are ported; `Import`, the last model with the trait, calls this from its own `creating` hook.
pub async fn fill_default_space<M: BelongsToSpace>(draft: &mut Draft<M>) -> laravel::Result<()> {
    if draft.get(M::SPACE_ID).is_some_and(Option::is_some) {
        return Ok(());
    }
    let Some(&user_id) = draft.get(M::USER_ID) else {
        return Ok(());
    };

    let space_id = User::query()
        .filter(User::id.eq(user_id) & User::not_deleted())
        .value(User::current_space_id)
        .await?
        .flatten();
    draft.set(M::SPACE_ID, space_id);

    Ok(())
}

/// `SoftDeletes`: a row deleted by stamping `deleted_at`. Laravel for Rust has no global scopes,
/// so every query of such a model adds [`SoftDeletes::not_deleted`] itself.
pub trait SoftDeletes: Model {
    const DELETED_AT: Column<Self, Option<Timestamp>>;

    /// The scope the PHP model's `SoftDeletes` applies to every query.
    #[must_use]
    fn not_deleted() -> Condition {
        Self::DELETED_AT.is_null()
    }

    fn is_deleted(&self) -> bool {
        Self::DELETED_AT.get(self).is_some()
    }
}

/// `Archivable`: a row that can be archived, recording the moment in `archived_at`.
pub trait Archivable: Model {
    const ARCHIVED_AT: Column<Self, Option<Timestamp>>;

    /// `scopeNotArchived`.
    #[must_use]
    fn not_archived() -> Condition {
        Self::ARCHIVED_AT.is_null()
    }

    /// `scopeArchived`.
    #[must_use]
    fn archived() -> Condition {
        Self::ARCHIVED_AT.is_not_null()
    }

    fn is_archived(&self) -> bool {
        Self::ARCHIVED_AT.get(self).is_some()
    }
}

/// `App\Policies\Concerns\HandlesUserOwnership`: only the row's owner may update or delete it;
/// listing, creating, restoring and force-deleting are refused. `view` is refused too unless the
/// policy overrides it, which `view: owner` stands for (as `AccountPolicy` and `ImportPolicy` do).
///
/// The parity marker goes above the invocation, which is where the policy is declared.
macro_rules! handles_user_ownership {
    ($policy:ident for $model:ident) => {
        $crate::models::concerns::handles_user_ownership!(@policy $policy, $model, false);
    };
    ($policy:ident for $model:ident, view: owner) => {
        $crate::models::concerns::handles_user_ownership!(@policy $policy, $model, true);
    };
    (@policy $policy:ident, $model:ident, $owner_views:literal) => {
        pub struct $policy;

        #[laravel::auth::policy]
        impl $policy {
            pub fn view_any(_user: &crate::models::User) -> bool {
                false
            }

            pub fn view(user: &crate::models::User, model: &$model) -> bool {
                $owner_views && user.id == model.user_id
            }

            pub fn create(_user: &crate::models::User) -> bool {
                false
            }

            pub fn update(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }

            pub fn delete(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }

            pub fn restore(_user: &crate::models::User, _model: &$model) -> bool {
                false
            }

            pub fn force_delete(_user: &crate::models::User, _model: &$model) -> bool {
                false
            }
        }
    };
}

pub(crate) use handles_user_ownership;

/// `BudgetPolicy` and `SavingsGoalPolicy`, which PHP writes out twice alike: anyone may list and
/// create, only the owner may see, delete, restore or force-delete the row, and archiving is
/// one-way, so an archived row can no longer be updated (nor archived again). The refusal lives in
/// the policy so every caller, web or MCP, is covered.
macro_rules! archivable_by_owner {
    ($policy:ident for $model:ident) => {
        pub struct $policy;

        #[laravel::auth::policy]
        impl $policy {
            pub fn view_any(_user: &crate::models::User) -> bool {
                true
            }

            pub fn view(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }

            pub fn create(_user: &crate::models::User) -> bool {
                true
            }

            pub fn update(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id && !$crate::models::concerns::Archivable::is_archived(model)
            }

            pub fn archive(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id && !$crate::models::concerns::Archivable::is_archived(model)
            }

            pub fn delete(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }

            pub fn restore(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }

            pub fn force_delete(user: &crate::models::User, model: &$model) -> bool {
                user.id == model.user_id
            }
        }
    };
}

pub(crate) use archivable_by_owner;

/// `App\Policies\Concerns\HandlesForecastOwnership`: anyone may list and create forecast rows,
/// and only the row's owner may see, update or delete one, also inside a shared space. Each policy
/// names where the owner lives: on the row itself, or on the line, account or transaction it hangs
/// off. A parent PHP's soft-delete scope hides reads as no owner, so the check fails.
///
/// The parity marker goes above the invocation, which is where the policy is declared.
macro_rules! handles_forecast_ownership {
    ($policy:ident for $model:ident, owner: |$row:ident| $owner:expr) => {
        pub struct $policy;

        #[laravel::auth::policy]
        impl $policy {
            pub fn view_any(_user: &crate::models::User) -> bool {
                true
            }

            pub async fn view(user: &crate::models::User, model: &$model) -> laravel::Result<bool> {
                Self::owns(user, model).await
            }

            pub fn create(_user: &crate::models::User) -> bool {
                true
            }

            pub async fn update(user: &crate::models::User, model: &$model) -> laravel::Result<bool> {
                Self::owns(user, model).await
            }

            pub async fn delete(user: &crate::models::User, model: &$model) -> laravel::Result<bool> {
                Self::owns(user, model).await
            }
        }

        impl $policy {
            async fn owns(user: &crate::models::User, $row: &$model) -> laravel::Result<bool> {
                let owner: Option<laravel::str::Uuid> = $owner;

                Ok(owner == Some(user.id))
            }
        }
    };
}

pub(crate) use handles_forecast_ownership;
