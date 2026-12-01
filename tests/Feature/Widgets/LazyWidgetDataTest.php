<?php

use App\Enums\ApiCredential;
use App\Models\Account;
use App\Models\ApiRequest;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\Transaction;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\WidgetPreviewPayload;

/**
 * A widget of $user's whose card reads the dashboard's range and whose
 * detail view loads the user's transactions on demand.
 */
function lazyRowsWidget(User $user): WidgetDefinition
{
    return WidgetDefinition::factory()->for($user)->reading([
        'accounts' => ['endpoint' => 'GET /accounts'],
        'rows' => ['endpoint' => 'GET /transactions', 'params' => ['from' => '{{range.from}}', 'to' => '{{range.to}}'], 'paginate' => 'all', 'lazy' => true],
    ])->create();
}

/**
 * One transaction of $user's on each of $dates.
 *
 * @return list<Transaction>
 */
function transactionsOn(User $user, string ...$dates): array
{
    $account = Account::factory()->create(['user_id' => $user->id]);

    return array_map(fn (string $date): Transaction => Transaction::factory()->create([
        'user_id' => $user->id,
        'account_id' => $account->id,
        'transaction_date' => $date,
    ]), $dates);
}

function lazyOwner(array $attributes = []): User
{
    return User::factory()->onboarded()->create($attributes);
}

/**
 * The route of $widget's lazy call $key, with $params JSON-encoded as the page sends them.
 *
 * @param  array<string, mixed>|null  $params
 * @param  array<string, mixed>  $query
 */
function lazyRoute(WidgetDefinition $widget, string $key, ?array $params = null, array $query = []): string
{
    return route('widgets.data.lazy', [
        'widget' => $widget,
        'key' => $key,
        ...($params === null ? [] : ['params' => json_encode($params)]),
        ...$query,
    ]);
}

describe('the data read with the dashboard', function () {
    it('leaves the lazy calls out, for one widget and for the whole dashboard', function () {
        $user = lazyOwner();
        $widget = lazyRowsWidget($user);
        $dashboard = Dashboard::factory()->for($user)->create();
        DashboardWidget::factory()->for($dashboard)->create(['system_widget' => null, 'widget_definition_id' => $widget->id, 'width' => '1/2', 'height' => 'm']);

        $this->actingAs($user)->getJson(route('widgets.data', $widget))
            ->assertOk()
            ->assertJsonPath('data.accounts.status', 200)
            ->assertJsonMissingPath('data.rows');
        $this->actingAs($user)->getJson(route('dashboards.widgets.data', $dashboard))
            ->assertOk()
            ->assertJsonPath("widgets.{$widget->id}.data.accounts.status", 200)
            ->assertJsonMissingPath("widgets.{$widget->id}.data.rows");

        expect(ApiRequest::query()->pluck('endpoint')->all())->toBe(['api.v1.accounts.index', 'api.v1.accounts.index']);
    });

    it('answers an empty object for a widget whose every call is lazy', function () {
        $user = lazyOwner();
        $widget = WidgetDefinition::factory()->for($user)->reading([
            'rows' => ['endpoint' => 'GET /transactions', 'lazy' => true],
        ])->create();

        $this->actingAs($user)->getJson(route('widgets.data', $widget))
            ->assertOk()
            ->assertExactJson(['revision' => 1, 'data' => []]);

        expect(ApiRequest::query()->count())->toBe(0);
    });
});

describe('loading a lazy call', function () {
    it('reads it with the manifest\'s params and the dashboard\'s range', function () {
        $user = lazyOwner();
        [$october] = transactionsOn($user, '2026-10-10', '2026-11-10');

        $this->actingAs($user)
            ->getJson(lazyRoute(lazyRowsWidget($user), 'rows', query: ['range' => ['from' => '2026-10-01', 'to' => '2026-10-31']]))
            ->assertOk()
            ->assertJsonPath('revision', 1)
            ->assertJsonPath('key', 'rows')
            ->assertJsonPath('status', 200)
            ->assertJsonCount(1, 'body.data')
            ->assertJsonPath('body.data.0.id', $october->id)
            ->assertJsonPath('body.truncated', false);
    });

    it('reads it with the params the widget passes over the manifest\'s', function () {
        $this->travelTo('2026-11-20 12:00:00');
        $user = lazyOwner();
        [$june, , $november] = transactionsOn($user, '2026-06-10', '2025-06-10', '2026-11-10');
        $widget = lazyRowsWidget($user);

        $this->actingAs($user)
            ->getJson(lazyRoute($widget, 'rows', ['from' => '2026-01-01']))
            ->assertOk()
            ->assertJsonPath('status', 200)
            ->assertJsonCount(2, 'body.data')
            ->assertJsonPath('body.data.0.id', $november->id)
            ->assertJsonPath('body.data.1.id', $june->id);
    });

    it('fills the dashboard variables in the params it passes', function () {
        $user = lazyOwner();
        [, $november] = transactionsOn($user, '2026-10-10', '2026-11-10');

        $this->actingAs($user)
            ->getJson(lazyRoute(lazyRowsWidget($user), 'rows', ['from' => '{{range.to}}', 'to' => '2026-12-31'], ['range' => ['from' => '2026-10-01', 'to' => '2026-11-01']]))
            ->assertOk()
            ->assertJsonCount(1, 'body.data')
            ->assertJsonPath('body.data.0.id', $november->id);
    });

    it('answers the endpoint\'s own refusal of a param value as the API would', function () {
        $user = lazyOwner();

        $this->actingAs($user)
            ->getJson(lazyRoute(lazyRowsWidget($user), 'rows', ['from' => 'not a date']))
            ->assertOk()
            ->assertJsonPath('status', 422)
            ->assertJsonStructure(['body' => ['message', 'errors' => ['from']]]);
    });

    it('refuses a param the endpoint does not take, or of the wrong kind', function (array $params, string $field, string $message) {
        $user = lazyOwner();

        $this->actingAs($user)
            ->getJson(lazyRoute(lazyRowsWidget($user), 'rows', $params))
            ->assertUnprocessable()
            ->assertJsonValidationErrors([$field => $message]);

        expect(ApiRequest::query()->count())->toBe(0);
    })->with([
        'unknown' => [['endpoint' => 'GET /spaces'], 'data.rows.params.endpoint', 'GET /transactions has no parameter "endpoint".'],
        'unknown variable' => [['from' => '{{today}}'], 'data.rows.params.from', '{{today}} is not a dashboard variable.'],
        'a list for a value' => [['from' => ['2026-01-01']], 'data.rows.params.from', 'The from parameter must be a string, a number or a boolean.'],
        'a cursor on a whole list' => [['limit' => 5], 'data.rows.params.limit', 'paginate "all" reads the whole list, so it takes no limit.'],
    ]);

    it('refuses params that are not a JSON object', function (string $params) {
        $user = lazyOwner();

        $this->actingAs($user)
            ->getJson(route('widgets.data.lazy', ['widget' => lazyRowsWidget($user), 'key' => 'rows', 'params' => $params]))
            ->assertUnprocessable()
            ->assertJsonValidationErrors('params');
    })->with(['not json' => '{from', 'a list' => '["2026-01-01"]', 'a string' => '"x"']);

    it('only loads the calls the manifest marks lazy', function (string $key) {
        $user = lazyOwner();

        $this->actingAs($user)
            ->getJson(lazyRoute(lazyRowsWidget($user), $key))
            ->assertUnprocessable()
            ->assertJsonValidationErrors(['key' => "The widget's manifest declares no lazy data call named \"{$key}\"."]);
    })->with(['a call read with the dashboard' => 'accounts', 'an undeclared one' => 'spaces']);

    it('records the call in api_requests as a dashboard one and counts it against the gateway limit', function () {
        config(['widgets.gateway.calls_per_minute' => 1]);
        $user = lazyOwner();
        $widget = lazyRowsWidget($user);

        $this->actingAs($user)->getJson(lazyRoute($widget, 'rows'))->assertOk()->assertJsonPath('status', 200);
        $this->actingAs($user)->getJson(lazyRoute($widget, 'rows'))->assertOk()->assertJsonPath('status', 429);

        expect(ApiRequest::query()->get(['user_id', 'method', 'endpoint', 'credential', 'status'])->toArray())->toBe([
            ['user_id' => $user->id, 'method' => 'GET', 'endpoint' => 'api.v1.transactions.index', 'credential' => ApiCredential::Dashboard->value, 'status' => 200],
            ['user_id' => $user->id, 'method' => 'GET', 'endpoint' => 'api.v1.transactions.index', 'credential' => ApiCredential::Dashboard->value, 'status' => 429],
        ]);
    });

    it('reads only the user\'s own rows, whatever ids the widget passes', function () {
        $user = lazyOwner();
        $other = lazyOwner();
        [$theirs] = transactionsOn($other, '2026-10-10');
        $widget = WidgetDefinition::factory()->for($user)->reading([
            'balances' => ['endpoint' => 'GET /accounts/{account}/balances', 'params' => ['account' => Account::factory()->create(['user_id' => $user->id])->id], 'lazy' => true],
        ])->create();

        $this->actingAs($user)
            ->getJson(lazyRoute($widget, 'balances', ['account' => $theirs->account_id]))
            ->assertOk()
            ->assertJsonPath('status', 404);
    });

    it('does not exist for another user', function () {
        $this->actingAs(lazyOwner())
            ->getJson(lazyRoute(lazyRowsWidget(lazyOwner()), 'rows'))
            ->assertNotFound();
    });

    it('follows the policy of the rest of the widget data on the free plan and the demo account', function (string $email, bool $subscribed, int $status) {
        config(['subscriptions.enabled' => true, 'app.demo.email' => 'demo@example.test']);
        $factory = User::factory()->onboarded();
        $user = ($subscribed ? $factory->subscribed() : $factory)->create(['email' => $email, 'paywall_seen_at' => now()]);
        $widget = lazyRowsWidget($user);

        $this->actingAs($user)->getJson(route('widgets.data', $widget))->assertStatus($status);
        $this->actingAs($user)->getJson(lazyRoute($widget, 'rows'))->assertStatus($status);
    })->with([
        'demo account' => ['demo@example.test', true, 200],
        'free plan' => ['free@example.test', false, 403],
    ]);
});

describe('the MCP preview', function () {
    it('hands the lazy calls read with the manifest\'s params apart, and flags a refused one', function () {
        $user = lazyOwner();
        $widget = WidgetDefinition::factory()->for($user)->reading([
            'accounts' => ['endpoint' => 'GET /accounts'],
            'rows' => ['endpoint' => 'GET /transactions', 'lazy' => true],
            'broken' => ['endpoint' => 'GET /analytics/aggregate', 'params' => ['group_by' => ['nonsense']], 'lazy' => true],
        ])->create();

        $payload = app(WidgetPreviewPayload::class)->for($user, $widget);

        expect($payload['data'])->toHaveKeys(['accounts'])->not->toHaveKeys(['rows', 'broken'])
            ->and((array) $payload['lazy_data'])->toHaveKeys(['rows'])->not->toHaveKeys(['accounts', 'broken'])
            ->and($payload['failures'])->toHaveCount(1)
            ->and($payload['failures'][0])->toMatchArray(['key' => 'broken', 'status' => 422, 'lazy' => true])
            ->and($payload['lazy_data_too_large'])->toBeFalse();
    });
});
