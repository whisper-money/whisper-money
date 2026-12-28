//! The `imports` and `import_chunks` tables: `App\Models\Import` and `App\Models\ImportChunk`.

use laravel::db::{self, Condition};
use laravel::model::{BelongsTo, Draft, Faker, HasMany, Hooks, IntoCreate, Model, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

use crate::enums::{ImportChunkKind, ImportMode, ImportSource, ImportStage, ImportStatus};
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{AccountBalance, Space, Transaction, User};

/// One full import from another app: the history row Settings lists, the progress the wizard
/// polls, and the anchor every row it wrote points back at.
///
/// `user_id`, `space_id`, `plan` and `options` are hidden, as PHP's `$hidden` keeps them out of any
/// serialized import: the plan and the options hold what the user's file said.
///
/// Partial: the scheduled `model:prune` that deletes [`Import::prunable`] waits for the scheduler
/// port (TODO(E6)); `scopeUndoable` and `isRunning` have no Rust caller, and the
/// `accounts`, `categories`, `transactions`, `banks` and `balances` relations are queries by
/// `import_id` where they're needed.
#[model(hooks)]
pub struct Import {
    pub id: Uuid,
    #[serde(skip)]
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub source: ImportSource,
    pub file_name: Option<String>,
    pub mode: ImportMode,
    pub status: ImportStatus,
    #[serde(skip)]
    pub plan: Option<Value>,
    #[serde(skip)]
    pub options: Option<Value>,
    pub stats: Option<Value>,
    pub error: Option<String>,
    pub started_at: Option<Timestamp>,
    pub finished_at: Option<Timestamp>,
    pub undone_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[has_many]
    pub chunks: HasMany<ImportChunk>,
}

impl Hooks for Import {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }

    /// The movements and balances it wrote stay, no longer linked to a history row that is gone.
    // @parity observer:App\Models\Import::deleting
    async fn deleting(&self) -> laravel::Result<()> {
        Transaction::query()
            .filter(Transaction::import_id.eq(self.id))
            .update()
            .import_id(None::<Uuid>)
            .await?;
        AccountBalance::query()
            .filter(AccountBalance::import_id.eq(self.id))
            .update()
            .import_id(None::<Uuid>)
            .await?;

        Ok(())
    }
}

impl BelongsToSpace for Import {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl Import {
    /// Drafts abandoned mid-upload, which `model:prune` deletes: nothing was written from them, and
    /// their staged rows (cascaded with them) are the user's file, not kept for an import that
    /// never ran. `prunable()`. Delete them one model at a time, as `model:prune` does: a query
    /// delete skips the `deleting` hook.
    #[must_use]
    pub fn prunable() -> Condition {
        Self::status.eq(ImportStatus::Draft) & Self::updated_at.lt(laravel::now().timestamp() - 24.hours())
    }

    /// Imports a worker has, or is about to have: `scopeRunning`.
    #[must_use]
    pub fn running() -> Condition {
        Self::status.is_in(ImportStatus::RUNNING)
    }

    /// Imports whose rows are in the user's data, on their way in or out: `scopeInUserData`.
    #[must_use]
    pub fn in_user_data() -> Condition {
        Self::undone_at.is_null()
            & Self::status.is_in([
                ImportStatus::Queued,
                ImportStatus::Processing,
                ImportStatus::Completed,
                ImportStatus::Failed,
                ImportStatus::Undoing,
            ])
    }

    #[must_use]
    pub fn is_undoable(&self) -> bool {
        self.undone_at.is_none() && self.status.is_finished()
    }

    /// Moves the import to `to`, along with the columns `changes` sets, only if it still is in one
    /// of the states of `from` and hasn't been undone. `false` when something else moved it first:
    /// nothing is written then, and whatever hangs from the transition must not run. Every change
    /// of status goes through here, so none is written from a stale copy.
    pub async fn transition(
        &mut self,
        from: impl IntoIterator<Item = ImportStatus>,
        to: ImportStatus,
        changes: impl FnOnce(<Self as Model>::MassUpdate) -> <Self as Model>::MassUpdate,
    ) -> laravel::Result<bool> {
        let update = Self::query()
            .filter(Self::id.eq(self.id) & Self::status.is_in(from) & Self::undone_at.is_null())
            .update()
            .status(to);
        if changes(update).await? == 0 {
            return Ok(false);
        }
        self.refresh().await?;

        Ok(true)
    }

    /// A value of the plan, by its dotted path.
    #[must_use]
    pub fn plan_at(&self, path: &str) -> Option<&Value> {
        path.split('.')
            .try_fold(self.plan.as_ref()?, |value, key| value.get(key))
    }

    /// How many rows the plan announced of a kind.
    #[must_use]
    pub fn expected_rows(&self, kind: ImportChunkKind) -> i64 {
        self.plan_at(&format!("expected.{}", kind.value()))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// How many rows of a kind the browser has staged so far.
    pub async fn staged_row_count(&self, kind: ImportChunkKind) -> laravel::Result<i64> {
        Ok(self
            .chunks()
            .filter(ImportChunk::kind.eq(kind))
            .sum(ImportChunk::row_count)
            .await?
            .unwrap_or(0))
    }

    /// The next staged chunk of a kind still to be written, in the order the browser cut the
    /// file. A chunk is deleted with the transaction that writes it, so what is left is exactly
    /// what a resumed run still has to do.
    pub async fn next_chunk(&self, kind: ImportChunkKind) -> laravel::Result<Option<ImportChunk>> {
        self.chunks()
            .filter(ImportChunk::kind.eq(kind))
            .order_by(ImportChunk::position)
            .first()
            .await
    }

    /// Merges counts into the stats the progress screen polls, on a locked fresh read
    /// (`array_replace_recursive`), so the import job and the AI pass never wipe out each other's
    /// progress.
    pub async fn record_stats(&mut self, stats: Value) -> laravel::Result<()> {
        let id = self.id;
        let merged = db::transaction(async |_| {
            let current = Self::query()
                .filter(Self::id.eq(id))
                .lock_for_update()
                .value(Self::stats)
                .await?
                .flatten();
            let mut merged = match current {
                Some(current @ (Value::Object(_) | Value::Array(_))) => current,
                _ => json!([]),
            };
            replace_recursive(&mut merged, stats);
            Self::query()
                .filter(Self::id.eq(id))
                .update()
                .stats(Some(merged.clone()))
                .await?;

            Ok(merged)
        })
        .await?;
        self.stats = Some(merged);

        Ok(())
    }

    pub async fn record_stage(&mut self, stage: ImportStage) -> laravel::Result<()> {
        self.record_stats(json!({ "stage": stage })).await
    }
}

/// PHP's `array_replace_recursive`: lists and objects merge key by key (a list by position),
/// anything else is replaced.
fn replace_recursive(base: &mut Value, replacement: Value) {
    match (base, replacement) {
        (Value::Object(base), Value::Object(replacement)) => {
            for (key, value) in replacement {
                match base.get_mut(&key) {
                    Some(existing) if existing.is_object() || existing.is_array() => replace_recursive(existing, value),
                    _ => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (Value::Array(base), Value::Array(replacement)) => {
            for (index, value) in replacement.into_iter().enumerate() {
                match base.get_mut(index) {
                    Some(existing) if existing.is_object() || existing.is_array() => replace_recursive(existing, value),
                    Some(existing) => *existing = value,
                    None => base.push(value),
                }
            }
        }
        (Value::Object(base), Value::Array(replacement)) => {
            for (index, value) in replacement.into_iter().enumerate() {
                let key = index.to_string();
                match base.get_mut(&key) {
                    Some(existing) if existing.is_object() || existing.is_array() => replace_recursive(existing, value),
                    _ => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base @ Value::Array(_), Value::Object(replacement)) => {
            // An empty PHP array decodes as a list; keys make it an object.
            let mut object: serde_json::Map<String, Value> = match std::mem::take(base) {
                Value::Array(items) => items
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| (index.to_string(), value))
                    .collect(),
                _ => serde_json::Map::new(),
            };
            for (key, value) in replacement {
                match object.get_mut(&key) {
                    Some(existing) if existing.is_object() || existing.is_array() => replace_recursive(existing, value),
                    _ => {
                        object.insert(key, value);
                    }
                }
            }
            *base = Value::Object(object);
        }
        (base, replacement) => *base = replacement,
    }
}

// @parity policy:App\Policies\ImportPolicy
concerns::handles_user_ownership!(ImportPolicy for Import, view: owner);

/// `Database\Factories\ImportFactory`.
#[factory(Import)]
pub struct ImportFactory;

impl ImportFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<Import> {
        create!(Import {
            user: User::factory(),
            source: ImportSource::Banktrack,
            file_name: Some("banktrack-export.csv".to_owned()),
            mode: ImportMode::Add,
            status: ImportStatus::Completed,
            stats: Some(json!([])),
            started_at: Some(laravel::now()),
            finished_at: Some(laravel::now()),
        })
    }

    #[must_use]
    pub fn undone(self) -> Self {
        self.state(|import, _| import.undone_at(Some(laravel::now())))
    }

    #[must_use]
    pub fn draft(self) -> Self {
        self.state(|import, _| {
            import
                .status(ImportStatus::Draft)
                .started_at(None::<Timestamp>)
                .finished_at(None::<Timestamp>)
        })
    }
}

/// A slice of a full import's rows, staged between the browser uploading it and the job writing
/// it.
#[model]
pub struct ImportChunk {
    pub id: u64,
    pub import_id: Uuid,
    pub kind: ImportChunkKind,
    pub position: u32,
    pub row_count: u32,
    pub rows: Value,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub import: BelongsTo<Import>,
}
