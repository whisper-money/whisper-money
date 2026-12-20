//! `model:prune` and its nightly schedule entries, ported from `tests/Feature/Api/V1/UsageMetricsTest.php`
//! (the API request log) and `tests/Feature/FullImport/FullImportValidationTest.php` (abandoned
//! import drafts).

use app::enums::ImportChunkKind;
use app::models::{AccountBalance, ApiRequest, Import, ImportChunk, Transaction};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;

/// A `twoColumnDetail` line for the API request log, 80 columns wide.
fn detail_line(count: u32) -> String {
    let (class, second) = ("App\\Models\\ApiRequest", format!("{count} records"));
    format!(
        "  {class} {} {second}  \n",
        ".".repeat(80 - 6 - class.len() - second.len())
    )
}

#[laravel::test]
async fn prunes_rows_older_than_the_retention_window(app: Application) -> laravel::Result<()> {
    let old = create!(ApiRequest::factory() { created_at: laravel::now() - (91 * 24).hours() }).await?;
    let recent = create!(ApiRequest::factory() { created_at: laravel::now() - (89 * 24).hours() }).await?;

    app.command(r"model:prune --model='App\Models\ApiRequest'")
        .await
        .assert_successful();

    let left: Vec<_> = ApiRequest::query()
        .get()
        .await?
        .into_iter()
        .map(|request| request.id)
        .collect();
    assert_eq!(left, [recent.id]);
    assert_ne!(old.id, recent.id);

    Ok(())
}

#[laravel::test]
async fn reports_each_chunk_it_prunes_as_php_does(app: Application) -> laravel::Result<()> {
    for _ in 0..2 {
        create!(ApiRequest::factory() { created_at: laravel::now() - (100 * 24).hours() }).await?;
    }

    let output = app
        .command(r"model:prune --model='App\Models\ApiRequest' --chunk=1")
        .await
        .assert_successful()
        .output()
        .to_owned();
    assert_eq!(
        output,
        format!(
            "\n   INFO  Pruning [App\\Models\\ApiRequest] records.  \n\n{}{}",
            detail_line(1),
            detail_line(2)
        )
    );

    let output = app
        .command(r"model:prune --model='App\Models\ApiRequest' --pretend")
        .await
        .assert_successful()
        .output()
        .to_owned();
    assert_eq!(
        output,
        "\n   INFO  No prunable [App\\Models\\ApiRequest] records found.  \n\n"
    );

    Ok(())
}

#[laravel::test]
async fn pretends_names_unknown_models_and_prunes_every_model_without_one(app: Application) -> laravel::Result<()> {
    create!(ApiRequest::factory() { created_at: laravel::now() - (100 * 24).hours() }).await?;

    app.command(r"model:prune --model='App\Models\ApiRequest' --pretend")
        .await
        .assert_successful()
        .assert_output_contains("INFO  1 [App\\Models\\ApiRequest] records will be pruned.");
    assert_eq!(ApiRequest::query().count().await?, 1);

    let output = app
        .command("model:prune --model=Nope")
        .await
        .assert_successful()
        .output()
        .to_owned();
    assert_eq!(output, "\n   INFO  No prunable models found.  \n\n");

    let output = app.command("model:prune").await.assert_successful().output().to_owned();
    assert!(output.starts_with("\n   INFO  Pruning [App\\Models\\ApiRequest] records.  \n\n"));
    assert!(output.ends_with("\n   INFO  No prunable [App\\Models\\Import] records found.  \n\n"));
    assert_eq!(ApiRequest::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_chunk_of_zero_prunes_nothing_and_a_negative_one_prunes_all_at_once(app: Application) -> laravel::Result<()> {
    for _ in 0..3 {
        create!(ApiRequest::factory() { created_at: laravel::now() - (100 * 24).hours() }).await?;
    }

    let output = app
        .command(r"model:prune --model='App\Models\ApiRequest' --chunk=0")
        .await
        .assert_successful()
        .output()
        .to_owned();
    assert_eq!(
        output,
        "\n   INFO  No prunable [App\\Models\\ApiRequest] records found.  \n\n"
    );
    assert_eq!(ApiRequest::query().count().await?, 3);

    let output = app
        .command(r"model:prune --model='App\Models\ApiRequest' --chunk=-1")
        .await
        .assert_successful()
        .output()
        .to_owned();
    assert_eq!(
        output,
        format!(
            "\n   INFO  Pruning [App\\Models\\ApiRequest] records.  \n\n{}",
            detail_line(3)
        )
    );
    assert_eq!(ApiRequest::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn prunes_drafts_abandoned_for_a_day_with_their_staged_rows(app: Application) -> laravel::Result<()> {
    let stale = Import::factory().draft().create().await?;
    create!(ImportChunk {
        import_id: stale.id,
        kind: ImportChunkKind::Transactions,
        position: 0_u32,
        row_count: 1_u32,
        rows: json!([{"description": "private"}]),
    })
    .await?;
    let finished = Import::factory().create().await?;
    app.travel((2 * 24).hours());
    let fresh = Import::factory().draft().create().await?;

    app.command(r"model:prune --model='App\Models\Import'")
        .await
        .assert_successful();

    assert!(Import::find(stale.id).await?.is_none());
    assert_eq!(ImportChunk::query().count().await?, 0);
    assert!(Import::find(fresh.id).await?.is_some());
    assert!(Import::find(finished.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn pruning_a_draft_unlinks_what_it_wrote_instead_of_deleting_it(app: Application) -> laravel::Result<()> {
    let stale = Import::factory().draft().create().await?;
    let transaction = create!(Transaction::factory() { import_id: Some(stale.id) }).await?;
    let balance = create!(AccountBalance::factory() { import_id: Some(stale.id) }).await?;
    app.travel((2 * 24).hours());

    app.command(r"model:prune --model='App\Models\Import'")
        .await
        .assert_successful();

    assert!(Import::find(stale.id).await?.is_none());
    assert_eq!(
        Transaction::find(transaction.id).await?.map(|kept| kept.import_id),
        Some(None)
    );
    assert_eq!(
        AccountBalance::find(balance.id).await?.map(|kept| kept.import_id),
        Some(None)
    );

    Ok(())
}

#[laravel::test]
async fn schedules_the_pruning_daily(app: Application) -> laravel::Result<()> {
    let output = app
        .command("schedule:list")
        .await
        .assert_successful()
        .output()
        .to_owned();

    for (command, minute) in [
        (r"model:prune --model='App\Models\Import'", 45),
        (r"model:prune --model='App\Models\ApiRequest'", 50),
    ] {
        let entry = output.lines().find(|line| line.starts_with(command));
        assert!(
            entry.is_some_and(|line| line.contains(&format!("{minute} * * * *"))),
            "{command} at minute {minute}, read in Madrid: {output}"
        );
    }

    Ok(())
}
