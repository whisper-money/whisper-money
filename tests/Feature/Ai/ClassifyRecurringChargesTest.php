<?php

use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Jobs\ClassifyRecurringChargesJob;
use App\Models\ForecastRecurringKind;
use App\Models\User;
use App\Services\Ai\AiCategorizationGate;
use App\Services\Ai\RecurringChargeKindClassifier;
use App\Services\Forecast\RecurringCharges;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;

/**
 * The AI telling subscriptions from fixed costs among the recurring charges
 * recurringChargesHistory() books on 26 Nov 2026: Mapfre (quarterly
 * insurance), Basic Fit and Netflix (monthly).
 */
beforeEach(function () {
    $this->travelTo('2026-11-26 12:00:00');
    config()->set('services.typesafe.key', 'test-key');
    config()->set('ai_categorization.recurring_kind_confidence', 0.7);

    $this->user = aiEligibleUser();
    recurringChargesHistory($this->user);
    $this->spaceId = $this->user->activeSpace()->id;
});

/**
 * Jev's answer for each charge, by name: [choice, confidence], or a status
 * code for a failed request.
 *
 * @param  array<string, array{0: string, 1: float}|int>  $answers
 */
function fakeJevKinds(array $answers): void
{
    Http::fake(['api.typesafe.ai/*' => function (Request $request) use ($answers) {
        $answer = $answers[$request['state']['text']];

        return is_int($answer)
            ? Http::response([], $answer)
            : Http::response(['answers' => ['kind' => ['choice' => $answer[0], 'confidence' => $answer[1]]]]);
    }]);
}

/**
 * @return array<string, array{kind: ?string, source: string}>
 */
function storedKinds(User $user): array
{
    $names = collect(app(RecurringCharges::class)->for($user, $user->activeSpace()->id))->pluck('name', 'key');

    return ForecastRecurringKind::query()->where('user_id', $user->id)->get()
        ->mapWithKeys(fn (ForecastRecurringKind $kind): array => [$names[$kind->charge_key] => ['kind' => $kind->kind?->value, 'source' => $kind->source->value]])
        ->sortKeys()
        ->all();
}

it('stores what the AI says each charge is, leaving the ones it is not sure of unclassified', function () {
    fakeJevKinds([
        'Mapfre' => ['fixed', 0.92],
        'Netflix' => ['subscription', 0.97],
        'Basic Fit' => ['subscription', 0.55],
    ]);

    (new ClassifyRecurringChargesJob($this->user, $this->spaceId))->handle(app(AiCategorizationGate::class), app(RecurringChargeKindClassifier::class));

    expect(storedKinds($this->user))->toBe([
        'Basic Fit' => ['kind' => null, 'source' => 'ai'],
        'Mapfre' => ['kind' => 'fixed', 'source' => 'ai'],
        'Netflix' => ['kind' => 'subscription', 'source' => 'ai'],
    ]);

    Http::assertSent(fn (Request $request): bool => $request['state']['text'] === 'Mapfre'
        && $request['state']['category'] === 'Insurance'
        && $request['state']['frequency'] === 'quarterly'
        && array_keys($request['questions']['kind']['criteria']) === ['subscription', 'fixed', 'unsure']);
    Http::assertSent(fn (Request $request): bool => $request['state']['text'] === 'Netflix' && $request['state']['category'] === 'Leisure' && $request['state']['amount'] === 15.99);
});

it('never asks again about a charge the user or the AI already classified', function () {
    $netflix = collect(app(RecurringCharges::class)->for($this->user, $this->spaceId))->firstWhere('name', 'Netflix');
    ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $netflix->key, 'kind' => RecurringChargeKind::Fixed, 'source' => RecurringChargeKindSource::User]);
    fakeJevKinds(['Mapfre' => ['fixed', 0.9], 'Basic Fit' => ['unsure', 0.9]]);

    app(RecurringChargeKindClassifier::class)->classify($this->user, $this->spaceId);
    app(RecurringChargeKindClassifier::class)->classify($this->user, $this->spaceId);

    Http::assertSentCount(2);
    expect(storedKinds($this->user))->toBe([
        'Basic Fit' => ['kind' => null, 'source' => 'ai'],
        'Mapfre' => ['kind' => 'fixed', 'source' => 'ai'],
        'Netflix' => ['kind' => 'fixed', 'source' => 'user'],
    ]);
});

it('never stores a charge as not recurring, whatever the AI answers', function () {
    fakeJevKinds([
        'Mapfre' => ['not_recurring', 0.99],
        'Netflix' => ['subscription', 0.97],
        'Basic Fit' => ['fixed', 0.9],
    ]);

    app(RecurringChargeKindClassifier::class)->classify($this->user, $this->spaceId);

    expect(storedKinds($this->user)['Mapfre'])->toBe(['kind' => null, 'source' => 'ai']);
    Http::assertSent(fn (Request $request): bool => ! array_key_exists('not_recurring', $request['questions']['kind']['criteria']));
});

it('never overwrites a charge the user dismissed as not recurring', function () {
    $netflix = collect(app(RecurringCharges::class)->for($this->user, $this->spaceId))->firstWhere('name', 'Netflix');
    ForecastRecurringKind::query()->create(['user_id' => $this->user->id, 'charge_key' => $netflix->key, 'kind' => RecurringChargeKind::NotRecurring, 'source' => RecurringChargeKindSource::User]);
    fakeJevKinds(['Mapfre' => ['fixed', 0.9], 'Basic Fit' => ['subscription', 0.9]]);

    app(RecurringChargeKindClassifier::class)->classify($this->user, $this->spaceId);

    Http::assertSentCount(2);
    expect(storedKinds($this->user)['Netflix'])->toBe(['kind' => 'not_recurring', 'source' => 'user']);
});

it('stores nothing for a charge whose request failed, so the next visit tries it again', function () {
    fakeJevKinds(['Mapfre' => 422, 'Netflix' => ['subscription', 0.9], 'Basic Fit' => ['subscription', 0.9]]);

    app(RecurringChargeKindClassifier::class)->classify($this->user, $this->spaceId);

    expect(storedKinds($this->user))->toHaveKeys(['Netflix', 'Basic Fit'])->not->toHaveKey('Mapfre');
});

it('sends nothing for a user the AI may not work for', function () {
    config()->set('ai_categorization.enabled', false);
    Http::fake();

    (new ClassifyRecurringChargesJob($this->user, $this->spaceId))->handle(app(AiCategorizationGate::class), app(RecurringChargeKindClassifier::class));

    Http::assertNothingSent();
    expect(ForecastRecurringKind::query()->count())->toBe(0);
});

it('runs on the AI queue, once per user and space at a time', function () {
    $job = new ClassifyRecurringChargesJob($this->user, $this->spaceId);

    expect($job->viaQueue())->toBe(config('ai_categorization.queue'))
        ->and($job->uniqueId())->toBe("{$this->user->id}:{$this->spaceId}")
        ->and($job->tries)->toBe(1);
});
