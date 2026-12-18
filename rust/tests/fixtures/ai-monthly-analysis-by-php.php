<?php

/*
 * What PHP's `AnalysisWriter::write()` makes of random readers, for `monthly_analysis_parity.rs`.
 * No provider is reached: `Http::fake()` plays Gemini (through laravel/ai), giving each request the
 * case's next scripted answer, and every request with its answer is recorded so Rust can be given
 * the same answer for the same bytes.
 *
 * Each group runs with its own configuration (attempts, length bound, timeout, model, kill switch).
 * Each reader has a language, a region (or none, so the language's fallback), a currency and
 * sometimes no AI consent; their summary is the factory's full payload, randomly reshaped: sections
 * dropped, figures replaced by zero, negatives, huge integers, floats, numeric strings, booleans or
 * nulls, lists emptied, turned into empty objects or into objects keyed "0", "1"…, and currencies
 * of every scale (the ones the app accepts), lowercase or absent. Some summaries already carry an analysis. The
 * model's answers: plain, fenced in backticks, padded, multi-paragraph, wide (CJK) or longer than
 * the bound, empty, and failures (overloaded, rate-limited, out of quota, unreachable, rejected,
 * unauthorized, a failed interaction, an error body), up to the group's attempts. Recorded per case:
 * what `write()` returned or threw, and what the summary row holds afterwards.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-monthly-analysis-by-php.php \
 *         > rust/tests/fixtures/ai-monthly-analysis-by-php.json
 */

use App\Models\MonthlySummary;
use App\Models\User;
use App\Services\MonthlySummary\AnalysisWriter;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Http\Client\ConnectionException;
use Illuminate\Http\Client\Request as HttpRequest;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Sleep;
use Laravel\Ai\Exceptions\FailoverableException;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261218);
Carbon::setTestNow('2026-12-05 10:00:00');
Sleep::fake();
config([
    'logging.default' => 'null',
    'subscriptions.enabled' => false,
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_monthly_summary.provider' => 'gemini',
]);
Http::preventStrayRequests();

$groups = [
    ['enabled' => true, 'attempts' => 3, 'max_length' => 900, 'timeout' => 30, 'model' => 'gemini-flash-latest', 'readers' => 45],
    ['enabled' => true, 'attempts' => 1, 'max_length' => 120, 'timeout' => 10, 'model' => 'gemini-2.5-pro', 'readers' => 30],
    ['enabled' => true, 'attempts' => 2, 'max_length' => 25, 'timeout' => 45, 'model' => 'gemini-flash-latest', 'readers' => 30],
    ['enabled' => false, 'attempts' => 3, 'max_length' => 900, 'timeout' => 30, 'model' => 'gemini-flash-latest', 'readers' => 6],
];

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;

$regions = [null, null, 'es-ES', 'es-MX', 'es-AR', 'es-CO', 'en-US', 'en-GB', 'en-IN', 'fr-FR', 'fr-CA', 'de-DE', 'de-CH', 'pt-BR', 'ja-JP', 'ar-SA', 'zh-CN', 'sv-SE'];
$currencies = ['EUR', 'EUR', 'USD', 'GBP', 'MXN', 'JPY', 'COP', 'KWD', 'CLP', 'eur', 'usd'];
$oddFigures = [0, -12345, 7, 123456789012, 12.5, -0.04, 99.999, 2.0, -100.0, 1.0E15, '123', 'n/a', null, true, false];

/** A figure replaced, a list emptied or reshaped, a section dropped. */
$reshape = function (mixed $value, int $depth) use (&$reshape, $chance, $pick, $oddFigures): mixed {
    if (is_int($value) || is_float($value)) {
        return $chance(0.25) ? $pick($oddFigures) : $value;
    }
    if (! is_array($value)) {
        return $value;
    }
    if (array_is_list($value) && $value !== []) {
        if ($chance(0.08)) {
            return [];
        }
        if ($chance(0.06)) {
            return new stdClass;
        }
        $value = array_slice($value, 0, mt_rand(1, count($value)));
        $value = array_map(fn ($item) => $reshape($item, $depth + 1), $value);

        return $chance(0.08) ? (object) array_combine(array_map('strval', array_keys($value)), $value) : $value;
    }
    foreach ($value as $key => $item) {
        if ($depth === 0 && in_array($key, ['period', 'currency'], true)) {
            continue;
        }
        if ($chance($depth === 0 ? 0.12 : 0.05)) {
            unset($value[$key]);

            continue;
        }
        $value[$key] = $reshape($item, $depth + 1);
    }

    return $value;
};

$texts = [
    'Your income held steady; spending fell 4.1%, mostly Restaurants.',
    "```\nYou earned the same and spent less: Housing rose 9.6%.\n```",
    "  Paragraph one.\n\nParagraph two: Groceries will repeat.\n\nParagraph three, `with code`.  \n",
    'Has gastado un 4,1 % menos que en noviembre: la diferencia viene de Restaurantes, no de ingresar más. '.str_repeat('Alimentación sube cada mes. ', 40),
    '你本月的支出减少了，住房费用上涨了。'.str_repeat('储蓄目标将在明年实现。', 12),
    'Tu as dépensé moins — 😀 « épargne » ; l’objectif arrive en mars.',
    '',
    '   ',
    '``',
    "\t\n",
];
$output = fn (string $text): array => [
    'id' => 'interaction',
    'status' => 'completed',
    'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
];
$failures = [
    [503, ['error' => ['message' => 'overloaded']]],
    [429, ['error' => ['message' => 'slow down']]],
    [429, ['error' => ['code' => 'insufficient_quota']]],
    'connection',
    [400, ['error' => ['message' => 'bad']]],
    [401, ['error' => ['message' => 'no']]],
    [500, ['error' => ['message' => 'internal']]],
    [200, ['status' => 'failed', 'errors' => [['code' => 'INTERNAL', 'message' => 'boom']]]],
    [200, ['error' => ['code' => 500, 'message' => 'Backend error']]],
];

/** The case's answers, one per attempt: failures until, maybe, one gets through. */
$script = function (int $attempts) use ($chance, $pick, $texts, $output, $failures): array {
    $answers = [];
    for ($attempt = 1; $attempt <= $attempts; $attempt++) {
        if ($chance(0.55)) {
            $answers[] = [200, $output($pick($texts))];

            break;
        }
        $answers[] = $pick($failures);
    }

    return $answers;
};

$queue = [];
Http::fake(function () use (&$queue) {
    $answer = array_shift($queue) ?? [418, []];
    if ($answer === 'connection') {
        return Http::failedConnection('cURL error 28: Operation timed out after 30002 milliseconds with 0 bytes received');
    }

    return Http::response($answer[1], $answer[0]);
});

$result = ['groups' => []];
foreach ($groups as $index => $group) {
    config([
        'ai_monthly_summary.enabled' => $group['enabled'],
        'ai_monthly_summary.attempts' => $group['attempts'],
        'ai_monthly_summary.max_length' => $group['max_length'],
        'ai_monthly_summary.timeout' => $group['timeout'],
        'ai_monthly_summary.model' => $group['model'],
    ]);
    $cases = [];

    for ($number = 0; $number < $group['readers']; $number++) {
        DB::beginTransaction();

        $currency = $pick($currencies);
        $reader = [
            'locale' => $pick(['es', 'es', 'en', 'en', 'fr']),
            'format_locale' => $pick($regions),
            'currency_code' => strtoupper($currency),
            'consents' => $chance(0.85),
        ];
        $user = User::factory()->onboarded()->create(array_intersect_key($reader, array_flip(['locale', 'format_locale', 'currency_code'])));
        if ($reader['consents']) {
            $user->recordAiConsent();
        }

        $payload = $reshape(MonthlySummary::factory()->make()->payload, 0);
        $payload['currency'] = $pick([$currency, $currency, $currency, null, strtolower($currency)]);
        if ($chance(0.05)) {
            unset($payload['currency']);
        }
        $period = sprintf('%04d-%02d', mt_rand(2024, 2026), mt_rand(1, 12));
        $existing = $chance(0.08) ? 'Written before: housing drove it.' : null;
        $summary = MonthlySummary::factory()->create([
            'user_id' => $user->id,
            'space_id' => $user->activeSpace()->id,
            'period' => $period,
            'payload' => $payload,
            'ai_analysis' => $existing,
        ]);

        $answers = $script($group['attempts']);
        $queue = $answers;
        $before = count(Http::recorded());

        try {
            $returned = app(AnalysisWriter::class)->write($summary->fresh(), $user->fresh());
            $outcome = ['returned' => $returned];
        } catch (ConnectionException|FailoverableException $error) {
            $outcome = ['thrown' => 'transient'];
        }

        $exchanges = Http::recorded()->slice($before)->values()->map(fn (array $pair, int $index): array => [
            'url' => $pair[0]->url(),
            'body' => $pair[0]->body(),
            'response' => $answers[$index] === 'connection'
                ? 'connection'
                : ['status' => $answers[$index][0], 'body' => json_encode($answers[$index][1])],
        ])->all();
        $stored = $summary->fresh();

        $cases[] = [
            'reader' => $reader,
            'period' => $period,
            'payload' => json_encode($payload),
            'existing' => $existing,
            'exchanges' => $exchanges,
            ...$outcome,
            'stored' => $stored->ai_analysis,
            'generated' => $stored->ai_generated_at !== null,
        ];

        DB::rollBack();
    }

    $result['groups'][] = [...array_diff_key($group, ['readers' => true]), 'cases' => $cases];
}

echo json_encode($result, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";
