<?php

namespace App\Services\Ai;

use App\Enums\RecurringChargeKind;
use App\Enums\RecurringChargeKindSource;
use App\Models\Category;
use App\Models\ForecastRecurringKind;
use App\Models\User;
use App\Services\Forecast\Data\RecurringCharge;
use App\Services\Forecast\RecurringCharges;
use App\Support\Money;
use Illuminate\Http\Client\Pool;
use Illuminate\Http\Client\Response;
use Illuminate\Support\Facades\Http;
use Throwable;

/**
 * Asks TypeSafe AI's Jev whether each recurring charge of a space is a
 * subscription or a fixed cost: one request per charge nobody classified
 * yet, sent concurrently. Jev sees the charge's name, amount, frequency and
 * category, never the transactions behind it.
 *
 * An answer is stored as the AI's (RecurringChargeKindSource::Ai); one below
 * `ai_categorization.recurring_kind_confidence`, or "unsure", is stored with
 * no kind, so the charge is not sent again and waits for the user. A
 * request that fails stores nothing, so the next visit tries it again. The
 * user's own choice is never overwritten.
 */
class RecurringChargeKindClassifier
{
    private const string UNSURE = 'unsure';

    public function __construct(
        private readonly JevClient $jev,
        private readonly RecurringCharges $charges,
    ) {}

    /**
     * @return int How many charges it classified.
     */
    public function classify(User $user, string $spaceId): int
    {
        $classified = ForecastRecurringKind::query()->where('user_id', $user->id)->forSpace($spaceId)->pluck('charge_key')->flip();
        $pending = array_values(array_filter(
            $this->charges->for($user, $spaceId),
            fn (RecurringCharge $charge): bool => ! $classified->has($charge->key),
        ));

        if ($pending === []) {
            return 0;
        }

        $categories = $this->categoryNames($pending);
        $responses = Http::pool(fn (Pool $pool): array => array_map(
            fn (RecurringCharge $charge) => $this->jev->request($pool)->post(JevClient::ENDPOINT, $this->body($charge, $categories[$charge->categoryId] ?? null)),
            $pending,
        ), max(1, (int) config('services.typesafe.concurrency')));

        $count = 0;

        foreach ($pending as $position => $charge) {
            $response = $responses[$position];

            if (! $response instanceof Response || $response->failed()) {
                if (! $this->jev->isTransient($response)) {
                    report($response instanceof Throwable ? $response : $response->toException());
                }

                continue;
            }

            $kind = $this->kindOf($response);
            ForecastRecurringKind::query()->firstOrCreate(
                ['user_id' => $user->id, 'space_id' => $spaceId, 'charge_key' => $charge->key],
                ['kind' => $kind, 'source' => RecurringChargeKindSource::Ai],
            );
            $count += $kind === null ? 0 : 1;
        }

        return $count;
    }

    /**
     * Each charge's category as "Parent › Child", by id.
     *
     * @param  list<RecurringCharge>  $charges
     * @return array<string, string>
     */
    private function categoryNames(array $charges): array
    {
        $ids = array_filter(array_unique(array_map(fn (RecurringCharge $charge): ?string => $charge->categoryId, $charges)));

        return Category::query()->whereKey($ids)->with('parent')->get()
            ->mapWithKeys(fn (Category $category): array => [$category->id => $category->parent === null ? $category->name : "{$category->parent->name} › {$category->name}"])
            ->all();
    }

    /**
     * @return array<string, mixed>
     */
    private function body(RecurringCharge $charge, ?string $category): array
    {
        return [
            'model' => $this->jev->model(),
            'state' => [
                'text' => $charge->name,
                'amount' => Money::toMajor($charge->amount, $charge->currencyCode),
                'currency' => $charge->currencyCode,
                'frequency' => $charge->frequency->value,
                'category' => $category,
            ],
            'questions' => [
                'kind' => [
                    'type' => 'choice',
                    'instructions' => 'This charge repeats in the bank account of a personal-finance app user. Is it a subscription or a fixed cost? Choose "unsure" if it cannot be told; do not guess.',
                    'criteria' => [
                        RecurringChargeKind::Subscription->value => 'A subscription: a service or membership the user signed up for and could cancel at will (streaming, music, software, apps, cloud storage, newspapers, gyms, clubs, boxes, donations).',
                        RecurringChargeKind::Fixed->value => 'A fixed cost: an obligation or essential bill the user lives with (rent, mortgage, loan or card repayments, insurance, utilities such as water, power or gas, phone and internet, taxes, school fees, community or condo fees).',
                        self::UNSURE => 'Cannot be told from the charge',
                    ],
                ],
            ],
        ];
    }

    private function kindOf(Response $response): ?RecurringChargeKind
    {
        $answer = $response->json('answers.kind');
        $confident = (float) ($answer['confidence'] ?? 0.0) >= (float) config('ai_categorization.recurring_kind_confidence');

        $kind = $confident ? RecurringChargeKind::tryFrom((string) ($answer['choice'] ?? self::UNSURE)) : null;

        return in_array($kind, RecurringChargeKind::aiChoices(), true) ? $kind : null;
    }
}
