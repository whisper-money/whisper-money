<?php

/*
 * What PHP's connection management makes of random users, for `open_banking_connections_parity.rs`:
 * the connections page, a sync on demand, disconnecting, the account mapping screen and its choices,
 * the manage page with its refresh, linking one bank account and unlinking one, called through the
 * HTTP kernel in random sequences with Enable Banking answering from canned replies. Recorded per
 * step: the response (status, JSON, redirect and flash, or the page's own props), what was sent to the
 * provider (method and URL), the rows it left when the step changed them and the sync jobs it queued.
 *
 * No provider is reached: every outbound request is answered by the fake, and a stray one fails.
 * Each user, onboarded or not, on a plan or not, has connections in every status and through a few
 * providers (some deleted, some sharing a session, some backing off, some awaiting a mapping with
 * accounts with and without uids), accounts synced by them or not (of every type, some deleted,
 * some someone else's) with movements and balances, and maybe someone else's connection. The
 * provider answers well, with errors (401, 403, 429, 5xx), by timing out, or with payloads it
 * shouldn't send (not JSON, wrong shapes, missing keys).
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/open-banking-connections-by-php.php \
 *         > rust/tests/fixtures/open-banking-connections-by-php.json
 */

use App\Enums\AccountType;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\Transaction;
use App\Models\User;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Foundation\Testing\Concerns\InteractsWithContainer;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Http\Request;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Str;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261219);
Carbon::setTestNow('2026-12-01 10:20:00');
Queue::fake();
// The pages render without a frontend build.
$withoutVite = new class
{
    use InteractsWithContainer {
        withoutVite as public;
    }

    public $app;
};
$withoutVite->app = app();
$withoutVite->withoutVite();

$key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($key, $pem);
$keyPath = 'storage/framework/enable-banking-'.getmypid().'.pem';
file_put_contents(base_path($keyPath), $pem);
config([
    'app.debug' => false,
    'cache.default' => 'array',
    'services.enablebanking.enabled' => true,
    'services.enablebanking.app_id' => 'test-app-id',
    'services.enablebanking.private_key_path' => $keyPath,
    'services.enablebanking.redirect_url' => 'https://example.com/callback',
]);

$banks = [['Test Bank', 'ES', 'https://enablebanking.com/brands/ES/Test%20Bank/'], ['Revolut', 'ES', null], ['Caixa Geral', 'PT', 'https://cdn.example.com/cgd.png']];
$uids = ['uid-a', 'uid-b', 'uid-c', 'uid-d', 'uid-e'];

/** The provider's canned replies for one step, consumed in order; a request past them is a 404. */
$answers = [];
/** What the step sent to the provider. */
$sent = [];
// The shared scenarios fake every request with a 404 first: start over with these replies only.
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$answers, &$sent) {
    $sent[] = ['method' => $request->method(), 'url' => $request->url()];
    $answer = array_shift($answers) ?? ['kind' => 'status', 'status' => 404, 'json' => []];

    return match ($answer['kind']) {
        'timeout' => Http::failedConnection(),
        'raw' => Http::response($answer['body'], $answer['status']),
        default => Http::response($answer['json'], $answer['status']),
    };
});

/** An account as a bank lists it: uid, IBAN, names and currency, each maybe missing. */
$bankAccount = function (array $ibans) use ($pick, $maybe, $uids): array {
    $account = [];
    if ($maybe(85)) {
        $account['uid'] = $pick($uids);
    }
    if ($maybe(75)) {
        $account['account_id'] = ['iban' => $maybe(70) ? $pick($ibans) : 'ES'.mt_rand(1000, 9999)];
    }
    if ($maybe(60)) {
        $account['name'] = $pick(['MAIN ACCOUNT', 'cuenta nómina', 'Ahorro', '', 'Carte Visa']);
    }
    if ($maybe(50)) {
        $account['product'] = $pick(['CUENTA ONLINE', 'Savings', 'cuenta corriente']);
    }
    if ($maybe(85)) {
        $account['currency'] = $pick(['EUR', 'USD', 'GBP', 'XXX', '']);
    }

    return $account;
};

/** A reply of the provider to `$op`: what it should answer, an error, a timeout, or nonsense. */
$answer = function (string $op, array $ibans) use ($pick, $maybe, $bankAccount, $uids): array {
    if ($maybe(25)) {
        return $pick([
            ['kind' => 'status', 'status' => 401, 'json' => ['error' => 'EXPIRED_SESSION']],
            ['kind' => 'status', 'status' => 403, 'json' => ['detail' => ['error_name' => 'PsuActionRequiredException']]],
            ['kind' => 'status', 'status' => 429, 'json' => ['message' => 'Too many requests']],
            ['kind' => 'status', 'status' => 500, 'json' => ['message' => 'Internal error']],
            ['kind' => 'status', 'status' => 503, 'json' => []],
            ['kind' => 'timeout'],
        ]);
    }
    if ($maybe(8)) {
        return $pick([
            ['kind' => 'raw', 'status' => 200, 'body' => '<html>maintenance</html>'],
            ['kind' => 'raw', 'status' => 200, 'body' => '"text"'],
            ['kind' => 'status', 'status' => 200, 'json' => []],
        ]);
    }

    return match ($op) {
        'session' => ['kind' => 'status', 'status' => 200, 'json' => array_filter([
            'status' => 'AUTHORIZED',
            'accounts' => $maybe(90) ? array_map(fn (): string => $pick($uids), range(1, $pick([0, 1, 2, 3, 4]))) : null,
            'accounts_data' => $maybe(30) ? array_map(fn (): array => array_filter(['uid' => $maybe(85) ? $pick($uids) : null]), range(1, $pick([0, 1, 2, 3]))) : null,
        ], fn (mixed $value): bool => $value !== null)],
        'account' => ['kind' => 'status', 'status' => 200, 'json' => array_diff_key($bankAccount($ibans), $maybe(8) ? ['currency' => true] : [])],
        default => ['kind' => 'status', 'status' => 200, 'json' => []],
    };
};

$kernel = app(Kernel::class);
/** The page props each screen is about, not the ones every page shares. */
$ownProps = ['connections', 'connection', 'bankAccounts', 'existingAccounts', 'unmappableAccountNames', 'syncedAccounts', 'availableAccounts', 'discoveredAccounts'];
/** One call through the HTTP kernel, as `$user`: what the browser would see of it. */
$call = function (User $user, string $method, string $uri, ?array $body = null) use ($kernel, $ownProps): array {
    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($user);
    app('auth')->shouldUse('web');
    $request = Request::create($uri, $method, [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
        'HTTP_REFERER' => 'http://localhost/came-from',
    ], $body === null ? null : json_encode($body));
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    $content = (string) $response->getContent();
    $seen = ['status' => $response->getStatusCode()];
    if ($response->isRedirect()) {
        $seen['location'] = $response->headers->get('Location');
        $session = $request->hasSession() ? $request->session() : null;
        $seen['flash'] = ['success' => $session?->get('success'), 'error' => $session?->get('error')];
    } elseif (preg_match('#<script data-page="app" type="application/json">(.*?)</script>#s', $content, $match)) {
        $page = json_decode(html_entity_decode($match[1]), true);
        $props = array_intersect_key($page['props'], array_flip($ownProps));
        // The scheduler reads the wall clock, not the frozen one: its next run is only checked to
        // be the next six-hour mark from now.
        foreach ($props['connections'] ?? [] as $index => $connection) {
            $at = Carbon::parse($connection['next_sync_attempt_at']);
            if ($at->timestamp % 21600 === 0 && $at->timestamp > time() && $at->timestamp <= time() + 21600) {
                $props['connections'][$index]['next_sync_attempt_at'] = 'the next scheduled run';
            }
        }
        $seen['page'] = ['component' => $page['component'], 'props' => $props];
    } elseif ($response->getStatusCode() < 500) {
        $seen['json'] = json_decode($content, true);
    }

    return $seen;
};

/** The labels rows the steps made get: an account by what it syncs and its name, a bank by name. */
$labels = function (array $userIds, array $known): array {
    $accounts = DB::table('accounts')->whereIn('user_id', $userIds)->whereNotIn('id', $known)->get()
        ->mapWithKeys(fn (object $row): array => [$row->id => 'new:'.$row->external_account_id.':'.$row->name]);
    $banks = DB::table('banks')->whereNotIn('id', $known)->get()->mapWithKeys(fn (object $row): array => [$row->id => 'bank:'.$row->name]);

    return [...$accounts->all(), ...$banks->all()];
};

/** `$value` with the new rows' ids as their labels, and lists of rows in one order whatever their keys. */
$normalized = function (mixed $value, array $labels) use (&$normalized): mixed {
    if (is_string($value)) {
        return $labels[$value] ?? $value;
    }
    if (! is_array($value)) {
        return $value;
    }
    $value = array_map(fn (mixed $item): mixed => $normalized($item, $labels), $value);
    if (array_is_list($value) && $value !== [] && is_array($value[0]) && array_key_exists('id', $value[0])) {
        usort($value, fn (array $a, array $b): int => strcmp((string) json_encode($a['id']), (string) json_encode($b['id'])));
    }

    return $value;
};

/** The rows of `$users` the steps read and write. */
$effects = function (array $userIds, array $labels): array {
    $connections = DB::table('banking_connections')->whereIn('user_id', $userIds)->orderBy('id')->get()->map(fn (object $row): array => [
        'id' => $row->id,
        'status' => $row->status,
        'session_id' => $row->session_id,
        'error_message' => $row->error_message,
        'consecutive_sync_failures' => (int) $row->consecutive_sync_failures,
        'broken_at' => $row->broken_at,
        'action_required_reason' => $row->action_required_reason,
        'rate_limited_until' => $row->rate_limited_until,
        'pending_accounts_data' => json_decode($row->pending_accounts_data ?? 'null', true),
        'deleted' => $row->deleted_at !== null,
    ])->all();
    $bankNames = DB::table('banks')->pluck('name', 'id');
    $accounts = DB::table('accounts')->whereIn('user_id', $userIds)->get()->map(fn (object $row): array => [
        'id' => $labels[$row->id] ?? $row->id,
        'banking_connection_id' => $row->banking_connection_id,
        'external_account_id' => $row->external_account_id,
        'name' => $row->name,
        'type' => $row->type,
        'currency_code' => $row->currency_code,
        'iban' => $row->iban,
        'bank' => $row->bank_id === null ? null : ($bankNames[$row->bank_id] ?? 'missing'),
        'linked_at' => $row->linked_at,
        'deleted' => $row->deleted_at !== null,
    ])->sort(fn (array $a, array $b): int => strcmp($a['id'], $b['id']))->values()->all();
    $movements = DB::table('transactions')->whereIn('user_id', $userIds)->orderBy('id')->get()
        ->map(fn (object $row): array => [$row->id, $row->deleted_at !== null])->all();
    $balances = DB::table('account_balances')->join('accounts', 'accounts.id', '=', 'account_balances.account_id')
        ->whereIn('accounts.user_id', $userIds)->orderBy('account_balances.id')->pluck('account_balances.id')->all();

    return [
        'connections' => $connections,
        'accounts' => $accounts,
        'transactions' => $movements,
        'balances' => $balances,
        'banks' => DB::table('banks')->whereNull('user_id')->get(['name', 'logo'])->map(fn (object $row): array => (array) $row)
            ->sort(fn (array $a, array $b): int => strcmp($a['name'], $b['name']))->values()->all(),
        'currency' => DB::table('users')->whereIn('id', $userIds)->orderBy('id')->pluck('currency_code')->all(),
    ];
};

$allOps = ['index', 'sync', 'sync', 'destroy', 'destroy', 'map-show', 'map-show', 'map-store', 'map-store', 'manage', 'manage', 'map-one', 'map-one', 'unlink', 'unlink'];
$groups = [
    ['subscriptions' => false, 'users' => 110, 'ops' => $allOps],
    ['subscriptions' => true, 'users' => 40, 'ops' => $allOps],
    // What reaches the provider: a refresh of the manage page, adding an account and disconnecting.
    ['subscriptions' => false, 'users' => 70, 'ops' => ['manage', 'manage', 'map-one', 'map-one', 'destroy']],
];
$fixture = ['groups' => []];
$scenarioNumber = 0;
foreach ($groups as $group) {
    config(['subscriptions.enabled' => $group['subscriptions']]);
    $scenarios = [];

    for ($index = 0; $index < $group['users']; $index++) {
        $scenarioNumber++;
        DB::beginTransaction();
        DB::table('banks')->delete();
        $user = User::factory()->create([
            'onboarded_at' => $maybe(80) ? now() : null,
            'currency_code' => $pick(['EUR', 'USD', 'GBP']),
        ]);
        $other = User::factory()->create(['onboarded_at' => now()]);
        $spaceId = $user->activeSpace()->id;
        if ($maybe(50)) {
            $user->subscriptions()->create([
                'type' => 'default',
                'stripe_id' => 'sub_'.Str::random(10),
                'stripe_status' => $pick(['active', 'active', 'past_due', 'canceled']),
                'stripe_price' => 'price_test',
            ]);
        }

        $ibans = array_map(fn (int $n): string => 'ES00'.$scenarioNumber.'0'.$n, range(1, 4));
        $connectionIds = [];
        $accountIds = [];
        $bankIds = [];
        $transactionIds = [];
        $balanceIds = [];
        $owners = [$user, $user, $user, $maybe(40) ? $other : $user];
        $sessions = ["session-{$scenarioNumber}-1", "session-{$scenarioNumber}-2", "session-{$scenarioNumber}-3", "session-{$scenarioNumber}-4", "session-{$scenarioNumber}-5", null, '0'];
        $addAccount = function (User $owner, ?BankingConnection $connection) use (&$accountIds, &$bankIds, &$transactionIds, &$balanceIds, $pick, $maybe, $uids, $ibans): void {
            $account = Account::factory()->create([
                'user_id' => $owner->id,
                'space_id' => $owner->activeSpace()->id,
                'type' => $pick([AccountType::Checking, AccountType::Checking, AccountType::Savings, AccountType::CreditCard, AccountType::Investment, AccountType::RealEstate, AccountType::Loan]),
                'banking_connection_id' => $connection?->id,
                'external_account_id' => $connection !== null && $maybe(90) ? $pick([...$uids, '0']) : null,
                'iban' => $maybe(60) ? $pick($ibans) : null,
                'created_at' => now()->subMinutes(mt_rand(1, 500)),
                'deleted_at' => $maybe(8) ? now()->subDay() : null,
            ]);
            $accountIds[] = $account->id;
            $bankIds[] = $account->bank_id;
            foreach (range(1, $pick([0, 0, 1, 2])) as $count) {
                $transactionIds[] = Transaction::factory()->create([
                    'user_id' => $owner->id,
                    'space_id' => $owner->activeSpace()->id,
                    'account_id' => $account->id,
                    'category_id' => null,
                    'deleted_at' => $maybe(15) ? now()->subDay() : null,
                ])->id;
            }
            foreach (range(1, $pick([0, 1, 2])) as $count) {
                $balanceIds[] = AccountBalance::factory()->create(['account_id' => $account->id, 'balance_date' => now()->subDays($count)->toDateString()])->id;
            }
        };
        foreach (range(1, mt_rand(1, 4)) as $count) {
            $owner = $pick($owners);
            [$name, $country, $logo] = $pick($banks);
            $status = $pick([...BankingConnectionStatus::cases(), BankingConnectionStatus::Active, BankingConnectionStatus::Active, BankingConnectionStatus::Active, BankingConnectionStatus::AwaitingMapping, BankingConnectionStatus::AwaitingMapping]);
            $provider = $maybe(80) ? BankingProvider::EnableBanking : $pick([BankingProvider::Wise, BankingProvider::IndexaCapital, BankingProvider::Binance]);
            $pending = $status === BankingConnectionStatus::AwaitingMapping || $maybe(10)
                ? ($maybe(90) ? array_map(fn (): array => $bankAccount($ibans), range(1, $pick([0, 1, 2, 3]))) : $pick([[], ['uid' => 'odd']]))
                : null;
            $connection = BankingConnection::factory()->create([
                'user_id' => $owner->id,
                'space_id' => $owner->activeSpace()->id,
                'provider' => $provider,
                'session_id' => $provider === BankingProvider::EnableBanking ? $pick($sessions) : null,
                'aspsp_name' => $name,
                'aspsp_country' => $country,
                'aspsp_logo' => $maybe(70) ? $logo : null,
                'status' => $status,
                'valid_until' => $maybe(85) ? now()->addDays(mt_rand(-30, 90)) : null,
                'error_message' => $maybe(30) ? 'It broke' : null,
                'consecutive_sync_failures' => mt_rand(0, 3),
                'broken_at' => $maybe(40) ? now()->subDays(2) : null,
                'action_required_reason' => $maybe(40) ? $pick(BankingConnectionActionReason::cases()) : null,
                'rate_limited_until' => $maybe(30) ? now()->addMinutes(mt_rand(-120, 600)) : null,
                'pending_accounts_data' => $pending,
                'created_at' => now()->subHours(mt_rand(1, 900)),
                'deleted_at' => $maybe(7) ? now()->subDay() : null,
            ]);
            $connectionIds[] = $connection->id;
            foreach (range(1, $pick([0, 0, 1, 1, 2, 3])) as $accountCount) {
                $addAccount($owner, $connection);
            }
        }
        foreach (range(1, $pick([0, 1, 2, 3])) as $count) {
            $addAccount($maybe(85) ? $user : $other, null);
        }
        if ($maybe(30)) {
            $bankIds[] = Bank::factory()->create(['user_id' => null, 'name' => $pick($banks)[0], 'logo' => $maybe(50) ? null : 'https://old/logo.png'])->id;
        }

        $known = [...$connectionIds, ...$accountIds, ...array_values(array_filter($bankIds))];
        $sql = array_values(array_filter([
            $insert('users', 'id', [$user->id, $other->id]),
            $insert('spaces', 'id', [$spaceId, $other->activeSpace()->id]),
            $insert('space_user', 'user_id', [$user->id, $other->id]),
            $insert('subscriptions', 'user_id', [$user->id]),
            $insert('banks', 'id', array_values(array_filter($bankIds))),
            $insert('banking_connections', 'id', $connectionIds),
            $insert('accounts', 'id', $accountIds),
            $insert('transactions', 'id', $transactionIds),
            $insert('account_balances', 'id', $balanceIds),
        ]));

        $steps = [];
        $previous = null;
        foreach (range(1, mt_rand(2, 6)) as $count) {
            Cache::flush();
            $sent = [];
            $pushedBefore = count(Queue::pushed(SyncBankingConnectionJob::class));
            $op = $pick($group['ops']);
            $live = DB::table('banking_connections')->where('user_id', $user->id)->whereNull('deleted_at')->pluck('id')->all();
            $syncing = DB::table('banking_connections')->where('user_id', $user->id)->whereNull('deleted_at')
                ->where('provider', BankingProvider::EnableBanking->value)->where('status', BankingConnectionStatus::Active->value)->pluck('id')->all();
            $target = in_array($op, ['manage', 'destroy', 'map-one'], true) && $syncing !== [] && $maybe(70)
                ? $pick($syncing)
                : ($live !== [] && $maybe(75) ? $pick($live) : ($maybe(85) ? $pick($connectionIds) : $pick([(string) Str::uuid(), 'not-a-uuid'])));
            $connectionId = fn (): string => $target;
            // Only rows both apps share: a row a step made has another id in each.
            $linked = DB::table('accounts')->where('banking_connection_id', $target)->whereIn('id', $accountIds)->whereNull('deleted_at')->pluck('id')->all();
            $accountId = fn (): mixed => $linked !== [] && $maybe(50) ? $pick($linked) : ($maybe(85) && $accountIds !== [] ? $pick($accountIds) : $pick([(string) Str::uuid(), 'not-a-uuid', '', 5, null]));
            $uid = fn (): mixed => $maybe(90) ? $pick($uids) : $pick(['', 7, null, ['x'], str_repeat('u', 256)]);
            $answers = $planned = match ($op) {
                'destroy' => [$answer('revoke', $ibans)],
                'map-one' => [$answer('session', $ibans)],
                'manage' => [$answer('session', $ibans), ...array_map(fn (): array => $answer('account', $ibans), range(1, 5))],
                default => [],
            };
            [$method, $uri, $body] = match ($op) {
                'index' => ['GET', '/settings/connections', null],
                'sync' => ['POST', '/settings/connections/'.$connectionId().'/sync', null],
                'destroy' => ['DELETE', '/settings/connections/'.$connectionId(), $maybe(90) ? array_filter([
                    'delete_accounts' => $maybe(90) ? $pick([false, false, false, true, true, '1', 0, 'yes']) : null,
                    'confirmation' => $maybe(70) ? $pick(['delete all', 'delete all', 'delete all', 'DELETE ALL', '', 5]) : null,
                ], fn (mixed $value): bool => $value !== null) : []],
                'map-show' => ['GET', '/open-banking/connections/'.$connectionId().'/map-accounts', null],
                'map-store' => ['POST', '/open-banking/connections/'.$connectionId().'/map-accounts', $maybe(92) ? ['mappings' => $maybe(90)
                    ? array_map(fn (): array => array_filter([
                        'bank_account_uid' => $uid(),
                        'action' => $maybe(95) ? $pick(['create', 'create', 'link', 'link', 'skip', 'merge']) : null,
                        'existing_account_id' => $maybe(70) ? $accountId() : null,
                    ], fn (mixed $value): bool => $value !== null), range(1, $pick([1, 1, 2, 3])))
                    : $pick([[], 'all', null])] : []],
                'manage' => ['GET', '/open-banking/connections/'.$connectionId().'/accounts'.$pick(['', '?refresh=1', '?refresh=1', '?refresh=1', '?refresh=0', '?refresh=true']), null],
                'map-one' => ['POST', '/open-banking/connections/'.$connectionId().'/accounts/map', array_filter([
                    'bank_account_uid' => $uid(),
                    'action' => $maybe(95) ? $pick(['create', 'link', 'link', 'skip']) : null,
                    'existing_account_id' => $maybe(70) ? $accountId() : null,
                    'currency' => $maybe(40) ? $pick(['EUR', 'USD', 'XXX', 'EURO', '']) : null,
                    'name' => $maybe(40) ? $pick(['My account', '', str_repeat('x', 256)]) : null,
                    'iban' => $maybe(40) ? $pick(['ES7777', '', str_repeat('9', 35)]) : null,
                ], fn (mixed $value): bool => $value !== null)],
                'unlink' => ['POST', '/open-banking/connections/'.$connectionId().'/accounts/'.$accountId().'/unlink', null],
            };
            $response = $call($user, $method, $uri, $body);
            $labelled = $labels([$user->id, $other->id], $known);
            $steps[] = [
                'op' => $op,
                'method' => $method,
                'uri' => $uri,
                'body' => $body,
                'answers' => $planned,
                'response' => $normalized($response, $labelled),
                'sent' => $sent,
                'jobs' => array_map(fn (SyncBankingConnectionJob $job): array => [
                    $job->bankingConnection->id,
                    $job->trigger->value,
                    $job->fullSync,
                ], array_slice(Queue::pushed(SyncBankingConnectionJob::class)->all(), $pushedBefore)),
                // Only when the step changed them, to keep the fixture small: null is "as before".
                'effects' => ($now = $effects([$user->id, $other->id], $labelled)) === $previous ? null : ($previous = $now),
            ];
        }

        $scenarios[] = ['user' => $user->id, 'other' => $other->id, 'known' => $known, 'sql' => $sql, 'steps' => $steps];
        DB::rollBack();
    }

    $fixture['groups'][] = [...array_diff_key($group, ['users' => true, 'ops' => true]), 'scenarios' => $scenarios];
}

unlink(base_path($keyPath));
echo json_encode($fixture, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
