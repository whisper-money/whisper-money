//! `model:prune` for the app's two prunable models, which the schedule runs every night: the API
//! request log past its retention window (`MassPrunable`, a query delete) and abandoned import
//! drafts (`Prunable`, one model at a time, so the `deleting` hook unlinks what it wrote). The output
//! is Laravel's `PruneCommand`'s, byte for byte.

use laravel::console::{Console, command};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;

use crate::console::console_output::Components;
use crate::models::{ApiRequest, Import};

/// The prunable models, in the order PHP's model discovery finds them when `--model` is left out.
const PRUNABLE: [Prunable; 2] = [Prunable::ApiRequest, Prunable::Import];

#[derive(Clone, Copy)]
enum Prunable {
    ApiRequest,
    Import,
}

impl Prunable {
    /// The model a `--model` class name names, with or without its leading backslash, as
    /// `class_exists()` reads it.
    fn named(class: &str) -> Option<Self> {
        PRUNABLE
            .into_iter()
            .find(|model| model.class() == class.strip_prefix('\\').unwrap_or(class))
    }

    const fn class(self) -> &'static str {
        match self {
            Self::ApiRequest => "App\\Models\\ApiRequest",
            Self::Import => "App\\Models\\Import",
        }
    }

    async fn count(self) -> laravel::Result<u64> {
        match self {
            Self::ApiRequest => ApiRequest::query().filter(ApiRequest::prunable()).count().await,
            Self::Import => Import::query().filter(Import::prunable()).count().await,
        }
    }

    /// Deletes the prunable rows `chunk` at a time, reporting the running total after each chunk
    /// as the `ModelsPruned` event does, and returns the total.
    async fn prune(self, chunk: u64, mut pruned: impl FnMut(u64)) -> laravel::Result<u64> {
        let mut total = 0;
        match self {
            Self::ApiRequest => loop {
                let ids: Vec<Uuid> = ApiRequest::query()
                    .filter(ApiRequest::prunable())
                    .limit(chunk)
                    .pluck(ApiRequest::id)
                    .await?;
                if ids.is_empty() {
                    break;
                }
                total += ApiRequest::query().filter(ApiRequest::id.is_in(ids)).delete().await?;
                pruned(total);
            },
            Self::Import => {
                let mut pages = Import::query().filter(Import::prunable()).chunk_by_id(chunk);
                while let Some(imports) = pages.try_next().await? {
                    for import in imports {
                        import.delete().await?;
                        total += 1;
                    }
                    pruned(total);
                }
            }
        }

        Ok(total)
    }
}

/// Prune models that are no longer needed
///
/// Laravel's own command, so it has no inventory item: the schedule entries that run it do.
/// `--except` and `--path` aren't ported: the schedule names its model, and the app has no
/// models outside `app/Models`.
#[command("model:prune")]
pub async fn prune_models(
    /// Class names of the models to be pruned
    #[arg(long)]
    model: Vec<String>,
    /// The number of models to retrieve per chunk of models to be deleted
    #[arg(long, default_value = "1000", allow_negative_numbers = true)]
    chunk: i64,
    /// Display the number of prunable records found instead of deleting them
    #[arg(long)]
    pretend: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    // A chunk of 0 deletes nothing, as PHP's `limit(0)` and `chunkById(0)` take no rows; a negative
    // one sets no limit, so everything goes in one chunk.
    let chunk = u64::try_from(chunk).unwrap_or(u64::from(u32::MAX));
    let models: Vec<(String, Prunable)> = if model.is_empty() {
        PRUNABLE
            .into_iter()
            .map(|model| (model.class().to_owned(), model))
            .collect()
    } else {
        model
            .iter()
            .filter_map(|class| Prunable::named(class).map(|model| (class.clone(), model)))
            .collect()
    };

    let mut output = Components::new(console);
    if models.is_empty() {
        output.info_badge("No prunable models found.");
        return Ok(0);
    }

    for (class, model) in models {
        let found = if pretend { model.count().await? } else { 0 };
        if pretend && found > 0 {
            output.info_badge(&format!("{found} [{class}] records will be pruned."));
            continue;
        }
        if !pretend && prune(&mut output, model, chunk).await? > 0 {
            continue;
        }
        output.info_badge(&format!("No prunable [{class}] records found."));
    }

    Ok(0)
}

/// Prunes `model`, announcing it before its first chunk as PHP's `ModelsPruned` listener does,
/// under the model's own class name (`static::class`) rather than the one `--model` gave.
async fn prune(output: &mut Components<'_>, model: Prunable, chunk: u64) -> laravel::Result<u64> {
    if chunk == 0 {
        return Ok(0);
    }
    let class = model.class();
    let mut started = false;
    model
        .prune(chunk, |total| {
            if !started {
                started = true;
                output.new_line();
                output.info_badge(&format!("Pruning [{class}] records."));
            }
            output.two_column_detail(class, &format!("{total} records"));
        })
        .await
}
