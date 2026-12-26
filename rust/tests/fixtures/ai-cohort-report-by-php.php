<?php

/*
 * What PHP's `stats:ai-cohort-report` sends for random signups, for `ai_cohort_report_parity.rs`.
 * No provider and no Discord is reached: `Http::fake()` plays both, and every request is recorded
 * with Gemini's scripted answer, so Rust can be given the same answer and its requests compared
 * byte for byte (the prompt) or as JSON (the Discord post).
 *
 * Each group runs with its own configuration (eligibility threshold, excluded emails, default
 * weeks, webhooks, model, the subscriptions switch). Each case travels to a random time and makes
 * random users: signups inside and outside the window, transactions inside and outside their first
 * week (some deleted), users deleted, shared or excluded, last activity before and after day 14,
 * subscriptions of every status before and after days 14 and 30, and AI consents that set the
 * release anchor. It runs the command with a random `--weeks` and sometimes `--no-discord`, over no
 * baseline, one from an earlier day or one from the same day. The model answers plainly, with
 * backticks, at length, emptily, or fails (overloaded, rate-limited, unreachable, rejected).
 * Recorded per case: the users, the requests sent, the exit code and the baseline left behind.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/ai-cohort-report-by-php.php \
 *         > rust/tests/fixtures/ai-cohort-report-by-php.json
 */

use App\Models\Account;
use App\Models\AiConsent;
use App\Models\Transaction;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261218);
config([
    'logging.default' => 'null',
    'cache.default' => 'array',
    'app.demo.email' => 'demo@whisper.money',
    'app.press.email' => 'prensa@whisper.money',
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_reports.provider' => 'gemini',
]);
Http::preventStrayRequests();

$groups = [
    ['subscriptions' => true, 'threshold' => 3, 'excluded' => [], 'weeks' => 16, 'webhook' => 'https://discord.test/hook', 'cohort_webhook' => 'https://discord.test/cohort', 'model' => 'gemini-flash-latest', 'timeout' => 30, 'cases' => 40],
    ['subscriptions' => true, 'threshold' => 1, 'excluded' => ['staff@whisper.test', 'qa@whisper.test'], 'weeks' => 6, 'webhook' => 'https://discord.test/hook', 'cohort_webhook' => null, 'model' => 'gemini-2.5-pro', 'timeout' => 12, 'cases' => 30],
    ['subscriptions' => true, 'threshold' => 5, 'excluded' => [], 'weeks' => 3, 'webhook' => null, 'cohort_webhook' => null, 'model' => 'gemini-flash-latest', 'timeout' => 30, 'cases' => 10],
    ['subscriptions' => false, 'threshold' => 3, 'excluded' => [], 'weeks' => 16, 'webhook' => 'https://discord.test/hook', 'cohort_webhook' => null, 'model' => 'gemini-flash-latest', 'timeout' => 30, 'cases' => 4],
];

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;
$at = fn (CarbonImmutable $from, int $days): string => $from->addDays($days)->addSeconds(mt_rand(-40000, 40000))->format('Y-m-d H:i:s');

$texts = [
    'La retención se mantiene plana frente al mes anterior.',
    "```\nLos pagos suben: 3 de 10 frente a 1 de 8.\n```",
    "  Primer párrafo.\n\nSegundo, con `código`.  \n",
    str_repeat('Las cohortes orgánicas convierten mejor que las del pico. ', 30),
    '',
    '   ',
];
$failures = [
    [503, ['error' => ['message' => 'overloaded']]],
    [429, ['error' => ['message' => 'slow down']]],
    'connection',
    [400, ['error' => ['message' => 'bad']]],
];
$output = fn (string $text): array => [
    'id' => 'interaction',
    'status' => 'completed',
    'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
];

$answer = null;
Http::fake(function ($request) use (&$answer) {
    if (str_contains($request->url(), 'discord.test')) {
        return Http::response('', 204);
    }
    if ($answer === 'connection') {
        return Http::failedConnection('cURL error 28: Operation timed out after 30002 milliseconds with 0 bytes received');
    }

    return Http::response($answer[1], $answer[0]);
});

$result = ['groups' => []];
foreach ($groups as $index => $group) {
    config([
        'subscriptions.enabled' => $group['subscriptions'],
        'ai_suggestions.eligibility_min_transactions' => $group['threshold'],
        'ai_suggestions.report.excluded_emails' => $group['excluded'],
        'ai_suggestions.report.weeks' => $group['weeks'],
        'services.discord.webhook_url' => $group['webhook'],
        'services.discord.ai_cohort_webhook_url' => $group['cohort_webhook'],
        'ai_reports.model' => $group['model'],
        'ai_reports.timeout' => $group['timeout'],
    ]);
    $cases = [];

    for ($number = 0; $number < $group['cases']; $number++) {
        DB::beginTransaction();
        Cache::flush();

        $now = CarbonImmutable::create(2026, mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59), 'UTC');
        Carbon::setTestNow($now);
        $weeks = $pick([null, null, 1, 4, 9, 20]);
        $span = ($weeks ?? $group['weeks']) * 7 + 21;

        $users = [];
        $specials = ['staff@whisper.test', 'qa@whisper.test', 'demo@whisper.money', 'prensa@whisper.money'];
        for ($count = mt_rand(0, 22), $made = 0; $made < $count; $made++) {
            $signup = $now->subDays(mt_rand(0, $span));
            $spec = [
                'email' => $chance(0.12) && $specials !== [] ? array_shift($specials) : Str::lower(Str::random(14)).'@example.test',
                'created_at' => $signup->format('Y-m-d H:i:s'),
                'last_active_at' => $chance(0.25) ? null : $at($signup, mt_rand(0, 40)),
                'deleted_at' => $chance(0.05) ? $now->format('Y-m-d H:i:s') : null,
                'transactions' => [],
                'subscriptions' => [],
                'consent_at' => $chance(0.2) ? $at($now, -mt_rand(0, $span + 30)) : null,
            ];
            for ($many = mt_rand(0, 7), $t = 0; $t < $many; $t++) {
                $spec['transactions'][] = [
                    'created_at' => $at($signup, $pick([0, 1, 2, 6, 7, 8, 12])),
                    'deleted' => $chance(0.1),
                ];
            }
            for ($many = $pick([0, 0, 0, 1, 1, 2]), $s = 0; $s < $many; $s++) {
                $spec['subscriptions'][] = [
                    'status' => $pick(['active', 'active', 'trialing', 'canceled', 'past_due', 'incomplete']),
                    'created_at' => $at($signup, $pick([-1, 2, 13, 15, 29, 31, 45])),
                ];
            }
            $users[] = $spec;

            $user = User::factory()->create(array_intersect_key($spec, array_flip(['email', 'created_at', 'last_active_at', 'deleted_at'])));
            $account = Account::factory()->for($user)->create();
            foreach ($spec['transactions'] as $transaction) {
                Transaction::factory()->for($user)->for($account)->create([
                    'created_at' => $transaction['created_at'],
                    'deleted_at' => $transaction['deleted'] ? $now : null,
                ]);
            }
            foreach ($spec['subscriptions'] as $subscription) {
                $user->subscriptions()->create([
                    'type' => 'default',
                    'stripe_id' => 'sub_'.Str::random(12),
                    'stripe_status' => $subscription['status'],
                    'stripe_price' => 'price_test',
                    'created_at' => $subscription['created_at'],
                ]);
            }
            if ($spec['consent_at'] !== null) {
                AiConsent::factory()->for($user)->create(['accepted_at' => $spec['consent_at']]);
            }
        }

        $baseline = $pick([
            null,
            null,
            ['captured_at' => $now->subDays(mt_rand(1, 40))->toIso8601String(), 'payload' => ['release_week' => '2026-W10', 'weeks' => [['week' => '2026-W09', 'eligible' => 4, 'retained_rate' => 0.25, 'paid_rate' => 1.0, 'nota' => 'ñ/ü']]]],
            ['captured_at' => $now->startOfDay()->addMinutes(5)->toIso8601String(), 'payload' => ['weeks' => []]],
        ]);
        if ($baseline !== null) {
            Cache::put('report_summary_baseline:ai-cohort-report', $baseline, now()->addDays(70));
        }

        $answer = $chance(0.75) ? [200, $output($pick($texts))] : $pick($failures);
        $noDiscord = $chance(0.2);
        $before = count(Http::recorded());

        $exit = Artisan::call('stats:ai-cohort-report', array_filter([
            '--weeks' => $weeks,
            '--no-discord' => $noDiscord,
        ], fn ($value) => $value !== null && $value !== false));

        $exchanges = Http::recorded()->slice($before)->values()->map(fn (array $pair): array => [
            'url' => $pair[0]->url(),
            'body' => $pair[0]->body(),
        ])->all();

        $cases[] = [
            'now' => $now->format('Y-m-d\TH:i:s\Z'),
            'weeks' => $weeks,
            'no_discord' => $noDiscord,
            'users' => $users,
            'baseline' => $baseline,
            'answer' => $answer === 'connection' ? 'connection' : ['status' => $answer[0], 'body' => json_encode($answer[1])],
            'exchanges' => $exchanges,
            'exit' => $exit,
            'baseline_after' => Cache::get('report_summary_baseline:ai-cohort-report'),
        ];

        DB::rollBack();
    }

    $result['groups'][] = [...array_diff_key($group, ['cases' => true]), 'cases' => $cases];
}

echo json_encode($result, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";
