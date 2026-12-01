<?php

use App\Mcp\Servers\WhisperMoneyServer;
use Laravel\Mcp\Server\Tool;

/**
 * The ChatGPT app directory submission declares these hints per tool, so the
 * served annotations must keep matching chatgpt-app-submission.json.
 */
$readOnly = [
    'search_transactions',
    'spending_by_category',
    'spending_by_label',
    'aggregate_transactions',
    'get_credit_card_usage',
    'get_monthly_savings',
    'get_cashflow',
    'get_net_worth',
    'get_forecast',
    'list_accounts',
    'list_categories',
    'list_labels',
    'list_budgets',
    'list_savings_goals',
    'list_automation_rules',
    'list_spaces',
    'list_achievements',
    'list_dashboards',
    'get_widget_sdk',
    'get_widget',
    'render_widget',
];

$destructive = [
    'delete_transaction',
    'delete_category',
    'delete_label',
    'delete_automation_rule',
    'delete_budget',
    // Merging a split back deletes its parts, and the category, labels and
    // notes set on each of them, for good.
    'merge_transaction_splits',
    // These overwrite what is already there. OpenAI's review flagged them as
    // destructive: being able to undo an overwrite does not make it additive.
    'update_transaction',
    'create_balance',
    'update_automation_rule',
    'apply_automation_rule',
    'update_savings_goal',
    'update_budget',
    'update_account',
    'update_category',
    'update_label',
    // Splitting rewrites an existing transaction into parts. Merging can undo
    // it, but that does not make the split additive.
    'split_transaction',
    // A new revision replaces what the widget draws everywhere it is placed.
    'update_widget',
    // Takes a widget off a dashboard, its size and position with it.
    'remove_widget',
    // Overwrites the values the user set from the widget.
    'set_widget_state',
];

/**
 * The ChatGPT submission portal caps each tool description at 200 characters,
 * so a longer one cannot be entered in the form. Detail that does not fit
 * belongs in the server instructions or a schema field description.
 */
it('keeps every tool description within the submission form limit', function () {
    /** @var array<int, class-string<Tool>> $tools */
    $tools = (new ReflectionClass(WhisperMoneyServer::class))->getDefaultProperties()['tools'];

    foreach ($tools as $class) {
        $tool = new $class;

        expect(mb_strlen((string) $tool->description()))
            ->toBeLessThanOrEqual(200, "description for {$tool->name()}");
    }
});

it('declares all three MCP hints on every tool', function () use ($readOnly, $destructive) {
    /** @var array<int, class-string<Tool>> $tools */
    $tools = (new ReflectionClass(WhisperMoneyServer::class))->getDefaultProperties()['tools'];

    expect($tools)->toHaveCount(count($readOnly) + 31);

    foreach ($tools as $class) {
        $tool = new $class;
        $annotations = $tool->annotations();
        $name = $tool->name();

        expect($annotations)->toHaveKeys(['readOnlyHint', 'destructiveHint', 'openWorldHint'])
            ->and($annotations['openWorldHint'])->toBe(! in_array($name, $readOnly, true), "openWorldHint for {$name}")
            ->and($annotations['readOnlyHint'])->toBe(in_array($name, $readOnly, true), "readOnlyHint for {$name}")
            ->and($annotations['destructiveHint'])->toBe(in_array($name, $destructive, true), "destructiveHint for {$name}");
    }
});

it('marks every update and delete tool as destructive', function () {
    /** @var array<int, class-string<Tool>> $tools */
    $tools = (new ReflectionClass(WhisperMoneyServer::class))->getDefaultProperties()['tools'];

    foreach ($tools as $class) {
        $tool = new $class;
        $name = $tool->name();

        if (str_starts_with($name, 'update_') || str_starts_with($name, 'delete_')) {
            expect($tool->annotations()['destructiveHint'])->toBeTrue("destructiveHint for {$name}");
        }
    }
});
