<?php

use App\Console\Commands\SweepAchievementsCommand;
use App\Http\Controllers\AccountController;
use App\Http\Middleware\EnsureUserIsAdmin;
use App\Http\Requests\Ai\PreviewRuleSuggestionRequest;
use App\Jobs\ApplySingleAutomationRuleJob;
use App\Mail\BankConnectFailedEmail;
use App\Mcp\Tools\GetCreditCardUsage;
use App\Services\Parity\Coverage\CodeRegion;
use App\Services\Parity\Coverage\RegionResolver;
use App\Services\Parity\Coverage\UnresolvableItem;
use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;

/**
 * The item with $id of the app's inventory, as the generator makes it now.
 */
function inventoryItem(string $id): InventoryItem
{
    static $items = null;
    $items ??= collect(app(InventoryGenerator::class)->generate())->keyBy('id')->all();

    expect($items)->toHaveKey($id);

    return $items[$id];
}

/**
 * @return list<CodeRegion>|null
 */
function regionsOf(string $id): ?array
{
    return app(RegionResolver::class)->resolve(inventoryItem($id));
}

function methodRegion(string $class, string $method): CodeRegion
{
    $reflection = new ReflectionMethod($class, $method);

    return CodeRegion::span(
        str_replace(base_path().'/', '', (string) $reflection->getFileName()),
        (int) $reflection->getStartLine(),
        (int) $reflection->getEndLine(),
    );
}

test('a controller route maps to its action method', function () {
    expect(regionsOf('route:GET /accounts/{account}'))->toEqual([methodRegion(AccountController::class, 'show')]);
});

test('a closure route maps to the closure body, not the lines that define it', function () {
    $regions = regionsOf('route:GET /');
    $definedAt = (int) explode(':', inventoryItem('route:GET /')->source)[1];

    expect($regions)->toHaveCount(1)
        ->and($regions[0]->file)->toBe('routes/web.php')
        ->and($regions[0]->lines)->not->toContain($definedAt)
        ->and($regions[0]->lines[0])->toBeGreaterThan($definedAt)
        ->and(file(base_path('routes/web.php'))[$regions[0]->lines[count($regions[0]->lines) - 1]])->toContain('})')
        ->and(count($regions[0]->lines))->toBeGreaterThan(5);
});

test('classes run as a unit of work map to their entry point', function (string $id, string $class) {
    expect(regionsOf($id))->toEqual([methodRegion($class, 'handle')]);
})->with([
    'job' => ['job:App\Jobs\ApplySingleAutomationRuleJob', ApplySingleAutomationRuleJob::class],
    'command' => ['command:achievements:sweep', SweepAchievementsCommand::class],
    'schedule, through the command it runs' => ['schedule:achievements:sweep', SweepAchievementsCommand::class],
    'middleware alias' => ['middleware:alias:admin', EnsureUserIsAdmin::class],
]);

test('an MCP tool maps to its own code, not the base handle() every tool shares nor the schema every listing reads', function () {
    expect(regionsOf('mcp:tool:get_credit_card_usage'))->toEqual([methodRegion(GetCreditCardUsage::class, 'respond')]);
});

test('a form request maps to rules()', function () {
    expect(regionsOf('form-request:App\Http\Requests\Ai\PreviewRuleSuggestionRequest'))
        ->toEqual([methodRegion(PreviewRuleSuggestionRequest::class, 'rules')]);
});

test('a mailable maps to every method it writes but its constructor', function () {
    expect(regionsOf('mailable:App\Mail\BankConnectFailedEmail'))->toEqual([
        methodRegion(BankConnectFailedEmail::class, 'envelope'),
        methodRegion(BankConnectFailedEmail::class, 'content'),
        methodRegion(BankConnectFailedEmail::class, 'middleware'),
    ]);
});

test('a model hook maps to its closure body', function () {
    $source = inventoryItem('listener:closure:eloquent.updated: App\Models\Account@app/Models/Account.php')->source;
    $line = (int) explode(':', $source)[1];

    expect(regionsOf('listener:closure:eloquent.updated: App\Models\Account@app/Models/Account.php'))
        ->toEqual([CodeRegion::span('app/Models/Account.php', $line + 1, $line + 3)])
        ->and(regionsOf('observer:App\Models\Account::updated'))
        ->toEqual([CodeRegion::span('app/Models/Account.php', $line + 1, $line + 3)]);
});

test('an inertia page maps to its render call', function () {
    $regions = regionsOf('inertia:Accounts/Index');
    $line = (int) explode(':', inventoryItem('inertia:Accounts/Index')->source)[1];

    expect($regions)->toHaveCount(1)
        ->and($regions[0]->file)->toBe('app/Http/Controllers/AccountController.php')
        ->and($regions[0]->lines[0])->toBe($line)
        ->and(count($regions[0]->lines))->toBeGreaterThan(1);
});

test('a render call keeps the lines of a closure body, not the ones that run when the closure is defined', function () {
    $privacy = (int) explode(':', inventoryItem('inertia:privacy')->source)[1];

    expect(regionsOf('inertia:privacy'))->toEqual([CodeRegion::span('routes/web.php', $privacy, $privacy)])
        // Inside an arrow function: pcov counts the body as run when it is defined.
        ->and(regionsOf('inertia:auth/login')[0]->lines)->toBe([]);
});

test('an item whose code is gone is reported, not guessed', function (InventoryItem $item, string $message) {
    expect(fn () => app(RegionResolver::class)->resolve($item))->toThrow(UnresolvableItem::class, $message);
})->with([
    'missing class' => [InventoryItem::make('job', 'App\Jobs\RemovedJob', 'app/Jobs/RemovedJob.php:1'), 'Class App\Jobs\RemovedJob does not exist.'],
    'missing method' => [InventoryItem::make('listener', AccountController::class.'@gone', 'x:1'), 'has no gone method'],
    'moved closure' => [InventoryItem::make('route', 'GET /moved', 'routes/web.php:1', ['action' => 'Closure']), 'No closure starts at routes/web.php:1.'],
]);

test('coverage cannot tell for declarations and framework-only routes', function (string $id) {
    expect(regionsOf($id))->toBeNull();
})->with([
    'enum' => 'enum:App\Enums\AccountType',
    'config key' => 'config:achievements.ladders',
    'middleware group' => 'middleware:group:web',
    'redirect route' => 'route:GET /settings/accounts',
]);
