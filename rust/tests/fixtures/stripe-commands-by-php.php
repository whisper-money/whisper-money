<?php

/*
 * What PHP's Stripe commands (`stripe:ensure-launch-coupons`, `stripe:sync-prices`,
 * `stripe:subscription-stats`), `email:test` and `stats:subscription-funnel` ask, print, send, post
 * and leave behind, for `stripe_commands_parity.rs`.
 *
 * Stripe holds a random part of the coupons and prices the app needs, some with other terms, and
 * may refuse any request; its subscriptions come over several pages, in any interval, quantity and
 * currency. `email:test` writes to nobody's address, a reader's in any language, or to none at
 * all. The funnel looks at random signups around the edges of its
 * window, their subscriptions around the end of theirs and of their trials, with the AI answering,
 * failing or saying nothing.
 *
 * Recorded per step: what was there before it, every request to Stripe, the AI and Discord, the
 * exit code, the output, the emails and the rows left. No provider is reached.
 *
 * Regenerate from the repository root, against a migrated scratch database (pass a number of steps
 * for more than the 250 kept):
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/stripe-commands-by-php.php \
 *         > rust/tests/fixtures/stripe-commands-by-php.json
 */

use App\Mail\BankingConnectionActionRequiredEmail;
use App\Mail\Drip\BankReconnectEmail;
use App\Models\Account;
use App\Models\FailedInvoice;
use App\Models\Space;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Http\Client\Factory;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;
use Stripe\ApiRequestor;
use Stripe\HttpClient\ClientInterface;
use Stripe\Util\Util;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'logging.default' => 'null',
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
    'app.demo.email' => 'demo@whisper.money',
    'cache.default' => 'array',
    'cashier.secret' => 'sk_test_cross_check',
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai_reports.provider' => 'gemini',
    'ai_reports.model' => 'gemini-flash-latest',
    'ai_reports.timeout' => 30,
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
mt_srand(20261225);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

/** Stripe, answering what `$answer` makes of each request, and recording both. */
$stripe = new class implements ClientInterface
{
    /** @var list<array<string, mixed>> */
    public array $sent = [];

    public Closure $answer;

    public function request($method, $absUrl, $headers, $params, $hasFile, $apiMode = 'v1', $maxNetworkRetries = null)
    {
        $named = [];
        foreach ($headers as $header) {
            [$name, $value] = explode(': ', $header, 2);
            $named[strtolower($name)] = $value;
        }
        $flat = collect(Util::flattenParams($params))->mapWithKeys(fn (array $pair): array => [
            $pair[0] => is_bool($pair[1]) ? var_export($pair[1], true) : (string) $pair[1],
        ])->sortKeys()->all();
        $path = parse_url($absUrl, PHP_URL_PATH);
        [$status, $json] = ($this->answer)(strtoupper($method), $path, $flat);
        $this->sent[] = [
            'method' => strtoupper($method),
            'path' => $path,
            'params' => (object) $flat,
            'authorization' => $named['authorization'],
            'version' => $named['stripe-version'],
            'retries' => $maxNetworkRetries ?? 0,
            'answer' => ['status' => $status, 'json' => $json],
        ];

        return [json_encode($json), $status, []];
    }
};
ApiRequestor::setHttpClient($stripe);

$tables = ['users', 'user_settings', 'subscriptions', 'spaces', 'space_user', 'banks', 'accounts', 'categories', 'transactions', 'failed_invoices'];
$snapshot = function () use ($tables): array {
    $pdo = DB::getPdo();
    $sql = ['SET FOREIGN_KEY_CHECKS=0'];
    foreach ($tables as $table) {
        $rows = DB::table($table)->get();
        if ($rows->isEmpty()) {
            continue;
        }
        $generated = DB::table('information_schema.columns')->where('table_schema', DB::getDatabaseName())->where('table_name', $table)
            ->where('extra', 'like', '%GENERATED%')->pluck('COLUMN_NAME')->all();
        $columns = array_values(array_diff(array_keys((array) $rows->first()), $generated));
        $tuples = $rows->map(fn (object $row): string => '('.implode(', ', array_map(
            fn (string $column): string => $row->{$column} === null ? 'NULL' : $pdo->quote((string) $row->{$column}),
            $columns,
        )).')');
        $sql[] = 'INSERT INTO `'.$table.'` (`'.implode('`, `', $columns).'`) VALUES '.$tuples->implode(', ');
    }

    return [...$sql, 'SET FOREIGN_KEY_CHECKS=1'];
};

$markdown = app(Markdown::class);
// The broken bank connection emails of `email:test` aren't in Rust yet: they come with the port of those mails.
$bankMails = [BankingConnectionActionRequiredEmail::class, BankReconnectEmail::class];
$bankLines = '/^.*Sent: Bank.*\n/mu';
// The fake keeps the mailable; what is sent renders in its own language, or the app's.
$mails = fn (): array => Mail::sent(Mailable::class)->reject(fn (Mailable $mail): bool => in_array($mail::class, $bankMails, true))->map(fn (Mailable $mail): array => $mail->withLocale($mail->locale ?? 'en', function () use ($mail, $markdown): array {
    $envelope = $mail->envelope();

    return [
        'class' => $mail::class,
        'to' => [$mail->to[0]['address'], $mail->to[0]['name'] ?? null],
        'from' => [$envelope->from->address, $envelope->from->name],
        'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $envelope->replyTo),
        'subject' => $envelope->subject,
        'headers' => method_exists($mail, 'headers') ? $mail->headers()->text : [],
        'html' => (string) $mail->render(),
        'text' => (string) $markdown->renderText($mail->content()->markdown, $mail->buildViewData()),
    ];
}))->values()->all();

$refused = fn (): array => [$pick([400, 401, 402, 403, 429, 500]), ['error' => ['type' => 'api_error', 'code' => 'refused', 'message' => $pick(['Invalid API Key provided: sk_test_***', 'Refused <by> Stripe'])]]];
$missing = fn (string $what): array => [404, ['error' => ['type' => 'invalid_request_error', 'code' => 'resource_missing', 'message' => "No such {$what}"]]];
$list = fn (string $path, array $data, bool $more = false): array => [200, ['object' => 'list', 'url' => $path, 'has_more' => $more, 'data' => $data]];

/** What each command finds in Stripe, or in the database, and the options it is given. */
$kinds = [
    'stripe:ensure-launch-coupons' => function () use ($pick, $maybe, $stripe, $refused, $missing, $list): array {
        $terms = fn (int $percent, string $duration, ?int $months): array => [
            'percent_off' => $maybe(85) ? $percent : $pick([$percent + 0.5, 20, null]),
            'duration' => $maybe(93) ? $duration : $pick(['once', 'forever']),
            'duration_in_months' => $maybe(93) ? $months : $pick([null, 6]),
        ];
        $ids = ['subscriptions.retention_coupon.id' => $pick(['wm_retention_30_3m', 'wm_retention_30_3m', 'other id/ñ', '']), 'subscriptions.second_offer_coupon.id' => $pick(['wm_second_offer_30_3m', 'wm_second_offer_30_3m', 'wm_later', ''])];
        $held = [];
        $holds = $pick([0, 50, 80, 100]);
        foreach (['wm_founder_forever' => [100, 'forever', null], 'wm_earlybird_monthly' => [100, 'repeating', 2], 'wm_earlybird_yearly' => [25, 'once', null], ...array_fill_keys(array_filter($ids), [30, 'repeating', 3])] as $id => $coupon) {
            if ($maybe($holds)) {
                $held[$id] = $terms(...$coupon);
            }
        }
        $refuses = $maybe(25) ? 15 : 0;
        $priced = $maybe(93);
        $stripe->answer = fn (string $method, string $path, array $params): array => match (true) {
            $maybe($refuses) => $refused(),
            $path === '/v1/prices' => $list($path, $priced ? [['id' => 'price_'.$params['lookup_keys[0]'], 'object' => 'price']] : []),
            str_starts_with($path, '/v1/prices/') => [200, ['id' => basename($path), 'object' => 'price', 'product' => $pick(['prod_pro', 'prod_'.basename($path)])]],
            $method === 'POST' => [200, ['id' => $params['id'], 'object' => 'coupon']],
            isset($held[urldecode(basename($path))]) || str_contains($path, 'other') && isset($held['other id/ñ']) => [200, ['id' => 'held', 'object' => 'coupon', ...$held[urldecode(basename($path))] ?? $held['other id/ñ']]],
            default => $missing('coupon'),
        };

        return ['options' => $maybe(30) ? ['--dry-run' => true] : [], 'config' => $ids];
    },
    'stripe:sync-prices' => function () use ($pick, $maybe, $stripe, $refused, $list): array {
        $currency = $pick(['eur', 'eur', 'eur', 'usd', 'USD', 'jpy']);
        $amounts = ['whisper_pro_monthly_high' => 899, 'whisper_pro_yearly_high' => 5394, 'whisper_pro_latam_monthly' => 399, 'whisper_pro_latam_yearly' => 2388];
        $holds = $pick([0, 50, 80, 100]);
        $changes = $pick([0, 0, 30]);
        $refuses = $maybe(20) ? 12 : 0;
        $stripe->answer = function (string $method, string $path, array $params) use ($pick, $maybe, $refused, $list, $currency, $amounts, $holds, $changes, $refuses): array {
            if ($maybe($refuses)) {
                return $refused();
            }
            if ($method === 'POST') {
                return [200, ['id' => 'price_new_'.$params['lookup_key'], 'object' => 'price']];
            }
            $key = $params['lookup_keys[0]'];
            $price = [
                'id' => "price_{$key}", 'object' => 'price', 'lookup_key' => $key,
                'unit_amount' => $maybe($changes) ? $pick([999, null]) : $amounts[$key],
                'currency' => $maybe($changes) ? 'gbp' : strtolower($currency),
                'recurring' => $maybe($changes) ? $pick([null, ['interval' => 'week']]) : ['interval' => str_contains($key, 'yearly') ? 'year' : 'month'],
            ];

            return $list($path, $maybe($holds) ? [$price] : []);
        };

        return ['options' => $maybe(30) ? ['--dry-run' => true] : [], 'config' => ['cashier.currency' => $currency]];
    },
    'stripe:subscription-stats' => function () use ($pick, $maybe, $stripe, $refused, $list): array {
        $currencies = $pick([['eur'], ['eur', 'usd'], ['USD', 'eur', 'gbp', 'cop'], ['jpy', 'brl', 'mxn', 'kwd', 'clp']]);
        $pages = ['active' => $pick([0, 1, 1, 2, 3]), 'trialing' => $pick([0, 0, 1, 2])];
        $refuses = $maybe(15) ? 50 : 0;
        $number = 0;
        $subscription = function () use ($pick, $maybe, $currencies, &$number): array {
            $item = fn (): array => [
                'id' => 'si_'.(++$number), 'object' => 'subscription_item',
                ...($maybe(90) ? ['quantity' => $pick([1, 1, 2, 3, 0])] : []),
                'price' => [
                    'id' => 'price_1', 'object' => 'price',
                    'unit_amount' => $pick([null, 0, 399, 899, 5394, mt_rand(1, 5000000)]),
                    'recurring' => $maybe(6) ? null : ['interval' => $pick(['day', 'week', 'month', 'month', 'year', 'year']), 'interval_count' => $pick([1, 1, 1, 3, 0])],
                ],
            ];

            return ['id' => 'sub_'.(++$number), 'object' => 'subscription', 'currency' => $pick($currencies), 'items' => ['object' => 'list', 'data' => array_map($item, range(1, $pick([1, 1, 2])))]];
        };
        $stripe->answer = function (string $method, string $path, array $params) use ($maybe, $refused, $list, $refuses, $subscription, &$pages): array {
            if ($maybe($refuses)) {
                return $refused();
            }
            $left = max(0, $pages[$params['status']]--);

            return $list($path, $left === 0 ? [] : array_map(fn (): array => $subscription(), range(1, mt_rand(1, 4))), $left > 1);
        };

        return ['options' => [], 'config' => []];
    },
    'stats:subscription-funnel' => function () use ($pick, $maybe): array {
        $weeks = $pick([null, null, 1, 3, 9, 12, 14, 0, -2]);
        $span = ($weeks === null ? 26 : max(1, $weeks)) * 7;
        $specials = ['staff@whisper.test', 'demo@whisper.money'];
        $surge = $maybe(40) ? now()->subDays(mt_rand(0, $span)) : null;
        for ($count = $pick([0, 1, 4, 12, 20]); $count > 0; $count--) {
            // Around the edges of a week, and of the window.
            $signup = ($surge !== null && $maybe(60) ? $surge->copy() : now()->subDays($maybe(75) ? mt_rand((int) ($span / 3), $span) : mt_rand(0, $span + 9)));
            $signup = $maybe(25) ? $signup->startOfWeek()->addSeconds($pick([-1, 0, 1])) : $signup;
            $user = User::factory()->create([
                'email' => $maybe(10) && $specials !== [] ? array_shift($specials) : fake()->unique()->lexify('??????????').'@example.test',
                'created_at' => $signup,
                'deleted_at' => $maybe(5) ? now() : null,
            ]);
            for ($many = $pick([0, 1, 1, 1, 2]); $many > 0; $many--) {
                $at = $signup->copy()->addDays($pick([0, 1, 3, 20, 30, 31]))->addSeconds($pick([-1, 0, 0, 1]));
                $trialEnds = $maybe(75) ? $at->copy()->addDays($pick([7, 14])) : null;
                $user->subscriptions()->create([
                    'type' => $maybe(94) ? 'default' : 'other',
                    'stripe_id' => 'sub_'.fake()->unique()->lexify('????????????'),
                    'stripe_status' => $pick(['active', 'active', 'canceled', 'canceled', 'trialing', 'past_due']),
                    'stripe_price' => 'price_test',
                    'created_at' => $at,
                    'trial_ends_at' => $trialEnds,
                    'ends_at' => $maybe(70) ? ($trialEnds ?? $at)->copy()->addSeconds($pick([-86400, -1, 0, 1, 86400, 2592000])) : null,
                ]);
            }
        }

        return [
            'options' => array_filter(['--weeks' => $weeks, '--no-discord' => $maybe(35)], fn (mixed $value): bool => $value !== null && $value !== false),
            'config' => [
                'subscriptions.enabled' => $maybe(95),
                'services.discord.webhook_url' => $pick(['https://discord.test/hook', 'https://discord.test/hook', null]),
                'services.discord.ai_cohort_webhook_url' => $pick(['https://discord.test/cohort', null, '']),
                'ai_suggestions.report.excluded_emails' => $pick([[], ['staff@whisper.test']]),
            ],
            'baseline' => $pick([null, null, ['captured_at' => now()->subDays(7)->toIso8601String(), 'payload' => ['longest_trial_days' => 14, 'weeks' => [['week' => '2026-W09', 'paid_rate' => 0.25]]]], ['captured_at' => now()->startOfDay()->toIso8601String(), 'payload' => ['weeks' => []]]]),
            'answer' => $pick(['Los registros bajan.', "```\nSuben los pagos: 3 de 10.\n```", "Uno.\n\nDos, con `código`.", str_repeat('Las semanas orgánicas convierten mejor. ', 30), '  ', 503, 400]),
        ];
    },
    'email:test' => function () use ($pick): array {
        $email = $pick(['nobody@example.com', 'reader@example.com', 'reader@example.com', 'reader@example.com']);
        if ($email === 'reader@example.com') {
            $user = User::factory()->create([
                'name' => $pick(['José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>']), 'email' => $email,
                'locale' => $pick(['es', 'fr', null]), 'format_locale' => $pick([null, 'es-ES', 'de-DE']),
                'timezone' => $pick([null, 'Europe/Madrid', 'Pacific/Auckland']),
            ]);
            $account = Account::factory()->create(['user_id' => $user->id]);
            Transaction::withoutEvents(fn () => Transaction::factory()->count(3)->create(['user_id' => $user->id, 'account_id' => $account->id, 'category_id' => null, 'created_at' => now()->subDays(20)]));
        }

        return ['options' => ['email' => $email], 'config' => []];
    },
];

$steps = [];
for ($index = 0; $index < (int) ($argv[1] ?? 250); $index++) {
    DB::beginTransaction();
    Cache::flush();
    fake()->unique(true);
    Carbon::setTestNow(Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28), mt_rand(0, 23), mt_rand(0, 59), mt_rand(0, 59)));
    $stripe->sent = [];
    $stripe->answer = fn (): array => [418, []];
    // The emails are long: a few are enough.
    $isEmail = $index % 40 === 5;
    $command = $isEmail ? 'email:test' : $pick(['stripe:ensure-launch-coupons', 'stripe:ensure-launch-coupons', 'stripe:sync-prices', 'stripe:sync-prices', 'stripe:subscription-stats', 'stats:subscription-funnel', 'stats:subscription-funnel', 'stats:subscription-funnel']);
    $setup = $kinds[$command]();
    if (! $isEmail && $maybe(3)) {
        [$command, $setup] = ['email:test', ['options' => ['email' => $pick(['nope', 'a@b', 'ana@exa mple.com', 'ñ@example.com'])], 'config' => []]];
    }
    $config = [
        'subscriptions.enabled' => true, 'cashier.currency' => 'eur',
        'subscriptions.retention_coupon.id' => 'wm_retention_30_3m', 'subscriptions.second_offer_coupon.id' => 'wm_second_offer_30_3m',
        'services.discord.webhook_url' => null, 'services.discord.ai_cohort_webhook_url' => null, 'ai_suggestions.report.excluded_emails' => [],
        ...$setup['config'],
    ];
    config($config);
    Cache::put('stripe_lookup_keys_by_price_id', ['price_old' => 'whisper_pro_monthly'], 3600);
    if (($setup['baseline'] ?? null) !== null) {
        Cache::put('report_summary_baseline:subscription-funnel', $setup['baseline'], 86400);
    }
    $rows = $snapshot();
    $known = User::withTrashed()->pluck('id')->all();

    $answer = $setup['answer'] ?? null;
    Http::swap(new Factory);
    Http::preventStrayRequests();
    Http::fake([
        'discord.test/*' => Http::response('', 204),
        'gemini.test/*' => is_int($answer)
            ? Http::response(['error' => ['message' => 'refused']], $answer)
            : Http::response(['id' => 'interaction', 'status' => 'completed', 'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $answer]]]]]),
    ]);
    Mail::fake();
    // The command is built once, with what it is given then: build it again.
    app(Kernel::class)->setArtisan(null);
    try {
        $exit = Artisan::call($command, $setup['options']);
        $threw = false;
    } catch (Throwable) {
        [$exit, $threw] = [1, true];
    }

    $steps[] = [
        'command' => $command,
        'options' => (object) $setup['options'],
        'config' => $config,
        'baseline' => $setup['baseline'] ?? null,
        'answer' => $answer,
        'now' => now()->toIso8601String(),
        'sql' => $rows,
        'exit' => $exit,
        'threw' => $threw,
        'output' => preg_replace($bankLines, '', Artisan::output()),
        'stripe' => $stripe->sent,
        'http' => Http::recorded()->map(fn (array $pair): array => ['url' => $pair[0]->url(), 'body' => $pair[0]->body()])->values()->all(),
        'mails' => $mails(),
        'made' => User::query()->whereNotIn('id', $known)->get()->map(fn (User $user): array => [
            ...array_intersect_key($user->getAttributes(), array_flip(['name', 'email', 'locale', 'format_locale', 'currency_code', 'timezone', 'email_verified_at', 'onboarded_at', 'price_arm'])),
            'spaces' => Space::query()->where('owner_id', $user->id)->count(),
            'id' => $user->id,
        ])->all(),
        'invoices_left' => FailedInvoice::query()->count(),
        'prices_cached' => Cache::has('stripe_lookup_keys_by_price_id'),
        'baseline_after' => Cache::get('report_summary_baseline:subscription-funnel'),
    ];
    DB::rollBack();
}

echo json_encode($steps, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION)."\n";
