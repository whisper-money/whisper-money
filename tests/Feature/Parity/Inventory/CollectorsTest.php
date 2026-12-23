<?php

use App\Http\Middleware\EnsureUserIsAdmin;
use App\Services\Parity\Inventory\Collectors\ApiResourceCollector;
use App\Services\Parity\Inventory\Collectors\CommandCollector;
use App\Services\Parity\Inventory\Collectors\ConfigKeyCollector;
use App\Services\Parity\Inventory\Collectors\EnumCollector;
use App\Services\Parity\Inventory\Collectors\EventCollector;
use App\Services\Parity\Inventory\Collectors\FeatureCollector;
use App\Services\Parity\Inventory\Collectors\FormRequestCollector;
use App\Services\Parity\Inventory\Collectors\InertiaPageCollector;
use App\Services\Parity\Inventory\Collectors\JobCollector;
use App\Services\Parity\Inventory\Collectors\ListenerCollector;
use App\Services\Parity\Inventory\Collectors\MailableCollector;
use App\Services\Parity\Inventory\Collectors\McpCollector;
use App\Services\Parity\Inventory\Collectors\MiddlewareCollector;
use App\Services\Parity\Inventory\Collectors\NotificationCollector;
use App\Services\Parity\Inventory\Collectors\ObserverCollector;
use App\Services\Parity\Inventory\Collectors\PolicyCollector;
use App\Services\Parity\Inventory\Collectors\RouteCollector;
use App\Services\Parity\Inventory\Collectors\ScheduleCollector;
use App\Services\Parity\Inventory\InventoryItem;

/**
 * Runs one collector and keys its items by id.
 *
 * @param  class-string  $collector
 * @return array<string, InventoryItem>
 */
function inventoryOf(string $collector): array
{
    return collect(app($collector)->collect())->keyBy(fn (InventoryItem $item): string => $item->id)->all();
}

test('every item carries its collector kind and a path:line source', function (string $collector) {
    $items = inventoryOf($collector);

    expect($items)->not->toBeEmpty();

    foreach ($items as $id => $item) {
        expect($item->kind)->toBe(app($collector)->kind())
            ->and($id)->toStartWith($item->kind.':')
            ->and($item->source)->toMatch('/^[\w.\-\/]+\.php:\d+$/');
    }
})->with([
    ApiResourceCollector::class, CommandCollector::class, ConfigKeyCollector::class, EnumCollector::class,
    EventCollector::class, FeatureCollector::class, FormRequestCollector::class, InertiaPageCollector::class,
    JobCollector::class, ListenerCollector::class, MailableCollector::class, McpCollector::class,
    MiddlewareCollector::class, NotificationCollector::class, ObserverCollector::class, PolicyCollector::class,
    RouteCollector::class, ScheduleCollector::class,
]);

test('routes are the app routes plus the packages it is built on', function () {
    $routes = inventoryOf(RouteCollector::class);

    expect($routes['route:GET /accounts/{account}']->signature)
        ->toMatchArray([
            'methods' => ['GET'],
            'name' => 'accounts.show',
            'action' => 'App\Http\Controllers\AccountController@show',
            'vendor' => null,
        ])
        ->and($routes['route:GET /accounts/{account}']->source)->toStartWith('app/Http/Controllers/AccountController.php:')
        ->and($routes['route:POST /login']->signature['vendor'])->toBe('laravel/fortify')
        ->and($routes['route:POST /oauth/token']->signature['vendor'])->toBe('laravel/passport')
        ->and($routes['route:POST /stripe/webhook']->signature['vendor'])->toBe('laravel/cashier')
        ->and($routes['route:GET /up']->signature['vendor'])->toBe('laravel/framework')
        ->and($routes)->not->toHaveKey('route:GET /sanctum/csrf-cookie')
        ->and($routes)->not->toHaveKey('route:GET /storage/{path}');
});

test('a redirect route points at the route file that declares it', function () {
    $routes = inventoryOf(RouteCollector::class);

    expect($routes['route:GET /settings/accounts']->signature['action'])->toBe('Illuminate\Routing\RedirectController')
        ->and($routes['route:GET /settings/accounts']->source)->toStartWith('routes/');
});

test('commands are the app commands with their arguments and options', function () {
    $commands = inventoryOf(CommandCollector::class);

    expect($commands)->toHaveKey('command:achievements:sweep')
        ->and($commands)->not->toHaveKey('command:migrate')
        ->and($commands['command:achievements:sweep']->signature['options'])->toBe(['--user=', '--quiet-notifications']);
});

test('jobs, events, notifications and mailables are their concrete classes', function () {
    $jobs = inventoryOf(JobCollector::class);
    $mailables = inventoryOf(MailableCollector::class);

    expect($jobs)->toHaveKey('job:App\Jobs\SyncBankingConnectionJob')
        ->and($jobs)->not->toHaveKey('job:App\Jobs\Drip\SendDripEmailJob')
        ->and($jobs['job:App\Jobs\SyncBankingConnectionJob']->signature['contracts'])->toContain('Illuminate\Contracts\Queue\ShouldQueue')
        ->and($mailables)->toHaveKey('mailable:App\Mail\Drip\WelcomeEmail')
        ->and($mailables)->not->toHaveKey('mailable:App\Mail\Drip\DripMail')
        ->and(inventoryOf(EventCollector::class)['event:App\Events\TransactionCreated']->signature['constructor'])
        ->toBe(['App\Models\Transaction $transaction'])
        ->and(inventoryOf(NotificationCollector::class))->toHaveKey('notification:App\Notifications\AchievementUnlocked');
});

test('schedule entries are keyed by what runs, with when in the signature', function () {
    $schedule = inventoryOf(ScheduleCollector::class);
    $item = $schedule['schedule:budgets:generate-periods'];

    expect($item->signature)->toMatchArray(['task' => 'budgets:generate-periods', 'expression' => '0 * * * *', 'without_overlapping' => true])
        ->and($item->source)->toStartWith('routes/console.php:')
        // The same command scheduled twice points at each of its own lines.
        ->and($schedule["schedule:model:prune --model='App\\Models\\Import'"]->source)
        ->not->toBe($schedule["schedule:model:prune --model='App\\Models\\ApiRequest'"]->source);
});

test('mcp tools and resources carry their input schema or uri', function () {
    $mcp = inventoryOf(McpCollector::class);

    expect($mcp['mcp:tool:list_labels']->signature['inputSchema']['properties'])->toHaveKey('space')
        ->and($mcp['mcp:tool:list_labels']->signature['class'])->toBe('App\Mcp\Tools\ListLabels')
        ->and($mcp['mcp:resource:ui://whisper-money/widget-preview']->signature['class'])->toBe('App\Mcp\Resources\WidgetPreview');
});

test('listeners list the events they handle, closures included', function () {
    $listeners = inventoryOf(ListenerCollector::class);

    expect($listeners['listener:App\Listeners\ApplyAutomationRules@handle']->signature['events'])->toContain('App\Events\TransactionCreated')
        ->and($listeners)->toHaveKey('listener:closure:Illuminate\Auth\Events\Registered@app/Providers/FortifyServiceProvider.php');
});

test('observers are the model hooks, a trait hook listing the models using it', function () {
    $observers = inventoryOf(ObserverCollector::class);

    expect($observers)->toHaveKey('observer:App\Models\User::created')
        ->and($observers['observer:App\Models\Concerns\BelongsToSpace::creating']->signature['models'])->toContain('App\Models\Transaction');
});

test('hooks a model registers twice for one event are told apart', function () {
    $observers = inventoryOf(ObserverCollector::class);

    expect($observers['observer:App\Models\Transaction::updating']->source)
        ->not->toBe($observers['observer:App\Models\Transaction::updating#2']->source);
});

test('policies list the model they guard and their abilities', function () {
    $policy = inventoryOf(PolicyCollector::class)['policy:App\Policies\AccountPolicy'];

    expect($policy->signature['models'])->toBe(['App\Models\Account'])
        ->and($policy->signature['abilities'])->toContain('view', 'update');
});

test('features, enums and middleware are described', function () {
    $middleware = inventoryOf(MiddlewareCollector::class);

    expect(inventoryOf(FeatureCollector::class)['feature:App\Features\Forecast']->signature['returns'])->toBe('bool')
        ->and(inventoryOf(EnumCollector::class)['enum:App\Enums\AccessTokenType']->signature)
        ->toBe(['backing' => 'string', 'cases' => ['Api' => 'api', 'Mcp' => 'mcp']])
        ->and($middleware['middleware:alias:admin']->signature['class'])->toBe(EnsureUserIsAdmin::class)
        ->and($middleware['middleware:alias:admin']->source)->toStartWith('bootstrap/app.php:')
        ->and($middleware['middleware:group:api-v1']->signature['middleware'])->toContain('throttle:api-v1');
});

test('form requests list their rule keys, read from code or by calling rules()', function () {
    $requests = inventoryOf(FormRequestCollector::class);

    expect($requests['form-request:App\Http\Requests\Ai\AcceptRuleSuggestionsRequest']->signature['rules'])
        ->toContain('suggestions', 'suggestions.*.ids')
        // Built by a helper: only calling rules() sees these keys.
        ->and($requests['form-request:App\Http\Requests\Api\V1\StoreLabelRequest']->signature['rules'])->not->toBeEmpty()
        ->and($requests)->not->toHaveKey('form-request:App\Http\Requests\Settings\StoreAccessTokenRequest');
});

test('api resources list their top-level fields', function () {
    expect(inventoryOf(ApiResourceCollector::class)['api-resource:App\Http\Resources\V1\AccountBalanceResource']->signature['fields'])
        ->toContain('id', 'account_id', 'balance', 'balance_date');
});

test('inertia pages list the props passed to them', function () {
    $page = inventoryOf(InertiaPageCollector::class)['inertia:Accounts/Index'];

    expect($page->signature['props'])->toContain('accounts', 'archivedAccounts')
        ->and($page->signature['dynamic'])->toBeFalse()
        ->and($page->source)->toStartWith('app/Http/Controllers/AccountController.php:');
});

test('config keys read with a literal key are listed once', function () {
    $config = inventoryOf(ConfigKeyCollector::class);

    expect($config)->toHaveKey('config:achievements.fallback_currency')
        ->and($config['config:achievements.fallback_currency']->signature['files'])->toBeGreaterThanOrEqual(1);
});
