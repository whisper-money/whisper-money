<?php

/*
 * What PHP's `stats:daily-report` asks Stripe, prints and posts, for `console_commands/daily_stats.rs`.
 *
 * Each case picks a random moment, many of them around midnight in Madrid and the days its clocks
 * change, and users who signed up around the ends of yesterday there, some of them deleted. Stripe
 * has random subscriptions, active and on trial, over one to three pages: any interval, quantity and
 * currency (with no decimals or many too), prices without an amount or not recurring. It may also
 * refuse, on any page. Then the command runs with or without --no-discord and a webhook, with
 * Discord taking the post or refusing it.
 *
 * Recorded per case: the moment, the signups, the options, every request Stripe got with its answer,
 * the exit code, the output and the request Discord got. No provider is reached: a stand-in replaces
 * the SDK's HTTP client.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/daily-stats-by-php.php \
 *         > rust/tests/fixtures/daily-stats-by-php.json
 */

use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Http\Client\Factory;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Stripe\ApiRequestor;
use Stripe\HttpClient\ClientInterface;
use Stripe\Util\Util;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261224);
config(['cashier.secret' => 'sk_test_cross_check']);

$pick = fn (array $values): mixed => $values[array_rand($values)];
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
        $flat = collect(Util::flattenParams($params))->mapWithKeys(fn (array $pair): array => [$pair[0] => (string) $pair[1]])->sortKeys()->all();
        $answer = ($this->answer)($flat);
        $this->sent[] = [
            'method' => strtoupper($method),
            'path' => parse_url($absUrl, PHP_URL_PATH),
            'params' => (object) $flat,
            'authorization' => $named['authorization'],
            'version' => $named['stripe-version'],
            'retries' => $maxNetworkRetries ?? 0,
            'answer' => $answer,
        ];

        return [json_encode($answer['json']), $answer['status'], []];
    }
};
ApiRequestor::setHttpClient($stripe);

$counter = 0;
$subscription = function (array $currencies) use ($pick, $maybe, &$counter): array {
    $item = fn (): array => [
        'id' => 'si_'.(++$counter), 'object' => 'subscription_item',
        ...($maybe(90) ? ['quantity' => $pick([1, 1, 1, 2, 3, 7, 0])] : []),
        'price' => [
            'id' => 'price_1', 'object' => 'price',
            'unit_amount' => $pick([null, 0, 399, 499, 900, 1000, 3999, 8999, mt_rand(1, 5000000)]),
            'recurring' => $maybe(6) ? null : ['interval' => $pick(['day', 'week', 'month', 'month', 'year', 'year', 'decade']), 'interval_count' => $pick([1, 1, 1, 2, 3, 6, 0])],
        ],
    ];

    return [
        'id' => 'sub_'.(++$counter), 'object' => 'subscription', 'currency' => $pick($currencies),
        'items' => ['object' => 'list', 'data' => array_map($item, range(1, $pick([1, 1, 1, 2, 3])))],
    ];
};

$cases = [];
foreach (range(1, 160) as $number) {
    DB::beginTransaction();
    DB::table('users')->delete();

    // The days Madrid's clocks change, and the ones either side.
    $day = $maybe(40)
        ? Carbon::parse($pick(['2026-03-29', '2026-10-25', '2027-03-28']), 'Europe/Madrid')->addDays(mt_rand(-1, 2))
        : Carbon::create(2026, 1, 1, 0, 0, 0, 'Europe/Madrid')->addDays(mt_rand(0, 730));
    $now = $day->copy()->addMinutes($maybe(50) ? $pick([0, 1, 30, 60, 90, 119, 120, 150, 180, 1439]) : mt_rand(0, 1439))->utc();
    Carbon::setTestNow($now);

    $edges = [$day->copy()->startOfDay(), $day->copy()->subDay()->startOfDay()];
    $signups = [];
    for ($user = mt_rand(0, 9); $user > 0; $user--) {
        $at = $maybe(60)
            ? $pick($edges)->copy()->utc()->addSeconds($pick([-3600, -1, 0, 0, 1, 3600]))
            : $now->copy()->subMinutes(mt_rand(0, 5760));
        $signups[] = ['at' => $at->utc()->toDateTimeString(), 'deleted' => $maybe(15)];
    }
    foreach ($signups as $signup) {
        $user = User::factory()->create(['created_at' => $signup['at']]);
        if ($signup['deleted']) {
            $user->delete();
        }
    }

    $currencies = $pick([['eur'], ['eur'], ['eur', 'usd'], ['USD', 'eur', 'gbp', 'cop'], ['jpy', 'brl', 'mxn', 'kwd', 'clp']]);
    $refuses = $maybe(12);
    $pages = ['active' => $pick([0, 1, 1, 2, 3]), 'trialing' => $pick([0, 0, 1, 2])];
    $stripe->sent = [];
    $stripe->answer = function (array $params) use (&$pages, $refuses, $maybe, $pick, $subscription, $currencies): array {
        if ($refuses && $maybe(50)) {
            return ['status' => $pick([400, 401, 403, 429, 500]), 'json' => ['error' => ['type' => 'api_error', 'code' => 'refused', 'message' => $pick(['Invalid API Key provided: sk_test_***', 'Refused <by> Stripe'])]]];
        }
        $left = max(0, $pages[$params['status']]--);

        return ['status' => 200, 'json' => [
            'object' => 'list', 'url' => '/v1/subscriptions', 'has_more' => $left > 1,
            'data' => $left === 0 ? [] : array_map(fn (): array => $subscription($currencies), range(1, mt_rand(1, 4))),
        ]];
    };

    $enabled = $maybe(95);
    $webhook = $pick(['https://discord.test/hook', 'https://discord.test/hook', 'https://discord.test/hook', null]);
    $noDiscord = $maybe(30);
    $discordStatus = $pick([204, 204, 204, 400]);
    config(['subscriptions.enabled' => $enabled, 'services.discord.webhook_url' => $webhook]);

    // The command is built once, with the webhook of that moment: build it again.
    app(Kernel::class)->setArtisan(null);
    Http::fake(['discord.test/*' => Http::response('', $discordStatus)]);
    $exit = Artisan::call('stats:daily-report', $noDiscord ? ['--no-discord' => true] : []);
    $cases[] = [
        'now' => $now->toDateTimeString(),
        'signups' => $signups,
        'enabled' => $enabled,
        'webhook' => $webhook,
        'no_discord' => $noDiscord,
        'discord_status' => $discordStatus,
        'stripe' => $stripe->sent,
        'exit' => $exit,
        'output' => Artisan::output(),
        'sent' => Http::recorded()->map(fn (array $pair): array => [
            'url' => $pair[0]->url(),
            'body' => json_decode($pair[0]->body(), true),
        ])->values()->all(),
    ];
    DB::rollBack();
    Http::swap(new Factory);
}

echo json_encode($cases, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)."\n";
