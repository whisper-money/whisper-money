<?php

use App\Enums\WidgetOrigin;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Services\Widgets\InvalidWidget;
use App\Services\Widgets\WidgetDefinitionService;
use App\Services\Widgets\WidgetStateSchema;

/**
 * The rent widget of the plan: the rent the user expects each month and the
 * months they marked as not expected.
 */
function rentWidget(?User $user = null): WidgetDefinition
{
    return WidgetDefinition::factory()->for($user ?? User::factory()->onboarded()->create())->declaringState([
        'expectedRent' => ['type' => 'record', 'of' => 'number', 'default' => []],
        'skippedMonths' => ['type' => 'array', 'of' => 'string', 'default' => []],
        'note' => ['type' => 'string'],
    ])->create();
}

describe('writing it from the dashboard', function () {
    it('keeps the value the owner writes, with when', function () {
        $this->freezeTime();
        $widget = rentWidget();

        $this->actingAs($widget->user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => 'skippedMonths', 'value' => ['2026-08']])
            ->assertOk()
            ->assertExactJson(['key' => 'skippedMonths', 'value' => ['2026-08'], 'updated_at' => now()->toIso8601String()]);

        expect($widget->fresh())
            ->state->toBe(['skippedMonths' => ['value' => ['2026-08'], 'updated_at' => now()->toIso8601String()]])
            ->revision->toBe(1);
    });

    it('leaves the other keys as they are: the last write of each key wins', function () {
        $widget = rentWidget();
        $owner = $widget->user;

        $this->actingAs($owner)->patchJson(route('widgets.state.update', $widget), ['key' => 'note', 'value' => 'first'])->assertOk();
        $this->actingAs($owner)->patchJson(route('widgets.state.update', $widget), ['key' => 'expectedRent', 'value' => ['2026-11' => 950]])->assertOk();
        $this->actingAs($owner)->patchJson(route('widgets.state.update', $widget), ['key' => 'note', 'value' => 'second'])->assertOk();

        expect($widget->fresh()->stateValues())->toEqual([
            'expectedRent' => (object) ['2026-11' => 950],
            'skippedMonths' => [],
            'note' => 'second',
        ]);
    });

    it('answers an empty record as an object', function () {
        $widget = rentWidget();

        $response = $this->actingAs($widget->user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => 'expectedRent', 'value' => (object) []])
            ->assertOk();

        expect($response->getContent())->toContain('"value":{}');
    });

    it('keeps text as it was typed: empty, spaced, or the word null', function (string $key, mixed $value) {
        $widget = rentWidget();

        $this->actingAs($widget->user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => $key, 'value' => $value])
            ->assertOk()
            ->assertJsonPath('value', $value);

        expect($widget->fresh()->stateValues()[$key])->toBe($value);
    })->with([
        'empty string' => ['note', ''],
        'spaces kept' => ['note', '  rent  '],
        'the word null' => ['note', 'null'],
        'a blank entry' => ['skippedMonths', ['2026-08', '']],
    ]);

    it('refuses a key the manifest does not declare, or a value of another type', function (string $key, mixed $value) {
        $widget = rentWidget();

        $this->actingAs($widget->user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => $key, 'value' => $value])
            ->assertUnprocessable()
            ->assertJsonValidationErrors('value');

        expect($widget->fresh()->state)->toBeNull();
    })->with([
        'undeclared key' => ['rent', 950],
        'number for a string' => ['note', 5],
        'list of numbers for strings' => ['skippedMonths', [1, 2]],
        'record for a list' => ['skippedMonths', ['a' => 'b']],
        'nested record' => ['expectedRent', ['2026-11' => ['amount' => 950]]],
        'null' => ['note', null],
    ]);

    it('refuses a value that would take the state past its size', function () {
        $widget = rentWidget();

        $this->actingAs($widget->user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => 'note', 'value' => str_repeat('x', WidgetStateSchema::MaxBytes)])
            ->assertUnprocessable()
            ->assertJsonValidationErrors('value');
    });

    it('does not let another user read or write it', function () {
        $widget = rentWidget();

        $this->actingAs(User::factory()->onboarded()->create())
            ->patchJson(route('widgets.state.update', $widget), ['key' => 'note', 'value' => 'mine'])
            ->assertNotFound();

        expect($widget->fresh()->state)->toBeNull();
    });

    it('keeps the shared accounts and the free plan from writing it', function (string $email, ?bool $subscribed, int $status) {
        config(['subscriptions.enabled' => true, 'app.demo.email' => 'demo@example.test']);
        $factory = User::factory()->onboarded();
        $user = ($subscribed ? $factory->subscribed() : $factory)->create(['email' => $email, 'paywall_seen_at' => now()]);
        $widget = rentWidget($user);

        $this->actingAs($user)
            ->patchJson(route('widgets.state.update', $widget), ['key' => 'note', 'value' => 'x'])
            ->assertStatus($status);

        expect($widget->fresh()->state)->toBeNull();
    })->with([
        'demo account' => ['demo@example.test', true, 403],
        'free plan' => ['free@example.test', false, 403],
    ]);
});

describe('the dashboard page', function () {
    it('hands every widget its state, defaults included, with the widget', function () {
        $widget = rentWidget();
        app(WidgetDefinitionService::class)->setState($widget, ['skippedMonths' => ['2026-08']]);
        $dashboard = $widget->user->dashboards()->create(['name' => 'Rent', 'position' => 1]);
        app(WidgetDefinitionService::class)->place($dashboard, $widget);

        $this->actingAs($widget->user)
            ->get(route('dashboard', ['dashboard' => $dashboard->id]))
            ->assertOk()
            ->assertInertia(fn ($page) => $page->loadDeferredProps(fn ($page) => $page
                ->where("userWidgets.{$widget->id}.state.skippedMonths", ['2026-08'])
                ->where("userWidgets.{$widget->id}.state.note", '')));
    });
});

describe('a new manifest', function () {
    it('keeps the values it still accepts and drops the rest', function () {
        $widget = rentWidget();
        $service = app(WidgetDefinitionService::class);
        $service->setState($widget, ['skippedMonths' => ['2026-08'], 'note' => 'hi', 'expectedRent' => ['2026-11' => 950]]);

        $manifest = [...$widget->manifest, 'state' => [
            'skippedMonths' => ['type' => 'array', 'of' => 'string'],
            // Retyped: the stored record is no longer a list of numbers.
            'expectedRent' => ['type' => 'array', 'of' => 'number'],
        ]];

        $updated = $service->update($widget, $manifest, 'export default function Widget() { return <div />; }', WidgetOrigin::Mcp);

        expect(array_keys($updated->state))->toBe(['skippedMonths'])
            ->and($updated->stateValues())->toEqual(['skippedMonths' => ['2026-08'], 'expectedRent' => []]);
    });

    it('drops the whole state of a manifest that declares none', function () {
        $widget = rentWidget();
        $service = app(WidgetDefinitionService::class);
        $service->setState($widget, ['note' => 'hi']);

        $manifest = $widget->manifest;
        unset($manifest['state']);

        expect($service->update($widget, $manifest, 'export default function Widget() { return <div />; }', WidgetOrigin::Mcp)->state)->toBeNull();
    });

    it('refuses state declarations the widget could not keep', function (array $state, string $path) {
        $manifest = [
            'name' => 'Rent',
            'size' => ['width' => '1/2', 'height' => 'm'],
            'data' => ['accounts' => ['endpoint' => 'GET /accounts']],
            'state' => $state,
        ];

        try {
            app(WidgetDefinitionService::class)->create(User::factory()->onboarded()->create(), $manifest, 'export default function Widget() { return <div />; }', WidgetOrigin::Mcp);
            $this->fail('The widget was saved.');
        } catch (InvalidWidget $exception) {
            expect(array_column($exception->errors, 'path'))->toContain($path);
        }
    })->with([
        'unknown type' => [['a' => ['type' => 'date']], 'manifest.state.a.type'],
        'array without of' => [['a' => ['type' => 'array']], 'manifest.state.a.of'],
        'of on a string' => [['a' => ['type' => 'string', 'of' => 'string']], 'manifest.state.a.of'],
        'nested of' => [['a' => ['type' => 'record', 'of' => 'array']], 'manifest.state.a.of'],
        'default of another type' => [['a' => ['type' => 'number', 'default' => '1']], 'manifest.state.a.default'],
        'not an identifier' => [['my-key' => ['type' => 'string']], 'manifest.state.my-key'],
        'unknown field' => [['a' => ['type' => 'string', 'min' => 1]], 'manifest.state.a'],
        'defaults too large' => [['a' => ['type' => 'string', 'default' => str_repeat('x', WidgetStateSchema::MaxBytes)]], 'manifest.state'],
    ]);

    it('gives every type a default when the manifest declares none', function () {
        $manifest = [
            'name' => 'Rent',
            'size' => ['width' => '1/2', 'height' => 'm'],
            'data' => ['accounts' => ['endpoint' => 'GET /accounts']],
            'state' => [
                'note' => ['type' => 'string'],
                'rent' => ['type' => 'number'],
                'paid' => ['type' => 'boolean'],
                'months' => ['type' => 'array', 'of' => 'string'],
                'byMonth' => ['type' => 'record', 'of' => 'number'],
            ],
        ];

        $widget = app(WidgetDefinitionService::class)->create(User::factory()->onboarded()->create(), $manifest, 'export default function Widget() { return <div />; }', WidgetOrigin::Mcp);

        expect($widget->stateValues())->toEqual(['note' => '', 'rent' => 0, 'paid' => false, 'months' => [], 'byMonth' => (object) []])
            ->and(json_encode($widget->stateValues()))->toContain('"byMonth":{}');
    });

    it('saves a manifest with state, keeping its declarations', function () {
        $manifest = [
            'name' => 'Rent',
            'size' => ['width' => '1/2', 'height' => 'm'],
            'data' => ['accounts' => ['endpoint' => 'GET /accounts']],
            'state' => ['skippedMonths' => ['type' => 'array', 'of' => 'string', 'default' => ['2026-01']]],
        ];

        $widget = app(WidgetDefinitionService::class)->create(User::factory()->onboarded()->create(), $manifest, 'export default function Widget() { return <div />; }', WidgetOrigin::Mcp);

        expect($widget->manifest['state'])->toBe($manifest['state'])
            ->and($widget->stateValues())->toBe(['skippedMonths' => ['2026-01']]);
    });
});
