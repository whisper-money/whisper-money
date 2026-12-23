<?php

/*
 * What PHP's bank commands make of random data, for `console_commands/banks.rs`:
 *
 * - `cancel` and `disconnect`: `banking:cancel-free-enablebanking` and `banking:disconnect` over one to
 *   three users (free, subscribed, paused, deleted, suppressed) with connections of any provider and
 *   status, some sharing a session, some deleted, created either side of the six-hour cutoff, and
 *   accounts with movements and balances. Enable Banking answers a revocation with a success, an
 *   error or a timeout.
 * - `logos`: `banks:check-logos` over banks whose logo is a local file (there or not), an invalid URL, one we don't keep
 *   or a remote one, each server answering HEAD and GET its own way, with zero to two admins.
 * - `institutions`: `banks:sync-institutions --force` over random catalogues (repeated names, the test
 *   bank, no name, no logo), with the file it writes. The refusal to write depends on the committed
 *   catalogue, so its test builds its own data.
 * - `urls` and `sorted`: `FILTER_VALIDATE_URL` and the natural, case-insensitive sort on their own.
 *
 * Recorded per command: the exit code, the output, the requests (and who `banks:check-logos` says it is,
 * since a server that refuses the client loses its bank the logo), the rows left (`state_sql`, which the
 * test runs too) and the mails. Every outbound request is answered by the fake.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/bank-commands-by-php.php \
 *         > rust/tests/fixtures/bank-commands-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Enums\SuppressionReason;
use App\Mail\BrokenBankLogosReportEmail;
use App\Mail\EnableBankingConnectionsCancelledEmail;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Bank;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\Transaction;
use App\Models\User;
use App\Support\Marketing\MarketingContent;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request as ClientRequest;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Storage;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261223);
Carbon::setTestNow('2026-11-30 18:00:00');
Mail::fake();

$key = openssl_pkey_new(['private_key_bits' => 2048, 'private_key_type' => OPENSSL_KEYTYPE_RSA]);
openssl_pkey_export($key, $pem);
$keyPath = 'storage/framework/enable-banking-'.getmypid().'.pem';
file_put_contents(base_path($keyPath), $pem);
config([
    'subscriptions.enabled' => true,
    'services.enablebanking.app_id' => 'test-app-id',
    'services.enablebanking.private_key_path' => $keyPath,
]);

/** The replies by "METHOD url"; anything else is a 404. */
$replies = [];
$sent = [];
$userAgent = null;
Http::swap(new HttpFactory(app('events')));
Http::fake(function (ClientRequest $request) use (&$replies, &$sent, &$userAgent) {
    $userAgent = $request->header('User-Agent')[0] ?? null;
    $asked = $request->method().' '.$request->url();
    $sent[] = $asked;
    $reply = $replies[$asked] ?? ['status' => 404, 'type' => null, 'body' => ''];

    return $reply === 'timeout'
        ? Http::failedConnection()
        : Http::response($reply['body'], $reply['status'], $reply['type'] === null ? [] : ['Content-Type' => $reply['type']]);
});

/** Runs a command: its exit code, its output, what it asked for. */
$run = function (string $command, array $arguments) use (&$sent): array {
    $sent = [];
    $exit = Artisan::call($command, $arguments);

    return ['exit' => $exit, 'output' => Artisan::output(), 'sent' => $sent];
};

const CONNECTIONS_SQL = <<<'SQL'
    SELECT CONCAT_WS('|', 'connection', id, status, IFNULL(session_id, '-'), IFNULL(deleted_at, '-')) AS line FROM banking_connections
    UNION ALL SELECT CONCAT_WS('|', 'account', id, IFNULL(banking_connection_id, '-'), IFNULL(external_account_id, '-'), IFNULL(deleted_at, '-')) FROM accounts
    UNION ALL SELECT CONCAT_WS('|', 'transaction', id, IFNULL(deleted_at, '-')) FROM transactions
    UNION ALL SELECT CONCAT_WS('|', 'balance', id) FROM account_balances
    ORDER BY line
    SQL;
const LOGOS_SQL = "SELECT CONCAT_WS('|', id, IFNULL(logo, '-')) AS line FROM banks ORDER BY line";
$state = fn (string $sql): array => array_column(DB::select($sql), 'line');

/** The connections' world: its rows as inserts, and the ids of its connections. */
$seedConnections = function (int $number) use ($pick, $maybe, $insert): array {
    foreach (['account_balances', 'transactions', 'accounts', 'banking_connections'] as $table) {
        DB::table($table)->delete();
    }
    $users = $connections = $accounts = [];
    foreach (range(1, $pick([1, 2, 2, 3])) as $index) {
        $user = User::factory()->onboarded()->create([
            'email' => "bank{$number}-{$index}@example.com", 'locale' => $pick([null, 'en', 'es', 'fr']),
        ]);
        $plan = $pick(['none', 'none', 'none', 'active', 'canceled', 'paused', 'pause_ahead']);
        if ($plan !== 'none') {
            $user->subscriptions()->create([
                'type' => 'default', 'stripe_id' => 'sub_'.mt_rand(), 'stripe_price' => 'price_test',
                'stripe_status' => $plan === 'canceled' ? 'canceled' : 'active',
                'ends_at' => $plan === 'canceled' ? now()->subDay() : null,
                'pause_starts_at' => match ($plan) {
                    'paused' => now()->subDay(), 'pause_ahead' => now()->addDay(), default => null,
                },
                'pause_resumes_at' => in_array($plan, ['paused', 'pause_ahead'], true) ? now()->addMonth() : null,
            ]);
        }
        $users[] = $user;
    }
    foreach (range(1, mt_rand(1, 6)) as $index) {
        $user = $pick($users);
        $connection = BankingConnection::factory()->create([
            'user_id' => $user->id,
            'space_id' => $user->activeSpace()->id,
            'provider' => $maybe(80) ? BankingProvider::EnableBanking : $pick(BankingProvider::cases()),
            'status' => $pick([...BankingConnectionStatus::cases(), ...array_fill(0, 6, BankingConnectionStatus::Active)]),
            'session_id' => $pick([null, '', 'shared', 'shared', "own-{$index}", "own-{$index}"]),
            'aspsp_name' => $pick(['Banco & Uno', 'BBVA', 'N26']),
            'created_at' => $pick([now()->subDay(), now()->subHours(7), now()->subHours(6), now()->subHours(6)->subSecond(), now()->subHours(6)->addSecond(), now()->subHour()]),
            'deleted_at' => $maybe(8) ? now()->subDay() : null,
        ]);
        $connections[] = $connection;
        foreach (range(1, $pick([1, 1, 2])) as $ignored) {
            $account = Account::factory()->create([
                'user_id' => $user->id, 'space_id' => $user->activeSpace()->id,
                'banking_connection_id' => $connection->id, 'external_account_id' => 'ext-'.mt_rand(),
                'deleted_at' => $maybe(12) ? now()->subDays(2) : null,
            ]);
            Transaction::factory()->count($pick([0, 1, 2]))->create([
                'user_id' => $user->id, 'space_id' => $user->activeSpace()->id, 'account_id' => $account->id,
                'category_id' => null, 'deleted_at' => $maybe(20) ? now()->subDays(3) : null,
            ]);
            if ($maybe(60)) {
                AccountBalance::factory()->create(['account_id' => $account->id]);
            }
            $accounts[] = $account;
        }
    }
    $suppressed = [];
    foreach ($users as $user) {
        if ($maybe(12)) {
            $user->delete();
        } elseif ($maybe(12)) {
            SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => SuppressionReason::Bounce, 'suppressed_at' => now()]);
            $suppressed[] = $user->email;
        }
    }
    $userIds = array_column($users, 'id');
    $accountIds = array_column($accounts, 'id');

    return [
        array_column($connections, 'id'),
        array_values(array_filter([
            $insert('users', 'id', $userIds),
            $insert('spaces', 'id', array_map(fn (User $user): string => $user->activeSpace()->id, $users)),
            $insert('space_user', 'user_id', $userIds),
            $insert('subscriptions', 'user_id', $userIds),
            $insert('suppressed_email_addresses', 'email', $suppressed),
            $insert('banks', 'id', array_filter(array_column($accounts, 'bank_id'))),
            $insert('banking_connections', 'user_id', $userIds),
            $insert('accounts', 'id', $accountIds),
            $insert('transactions', 'account_id', $accountIds),
            $insert('account_balances', 'account_id', $accountIds),
        ])),
    ];
};

/** How the provider takes each session's revocation. */
$revocations = function () use ($pick): array {
    $replies = [];
    foreach (['shared', ...array_map(fn (int $index): string => "own-{$index}", range(1, 6))] as $session) {
        $replies["DELETE https://api.enablebanking.com/sessions/{$session}"] = $pick([
            ['status' => 200, 'type' => 'application/json', 'body' => '{"message":"OK"}'],
            ['status' => 200, 'type' => 'application/json', 'body' => '{"message":"OK"}'],
            ['status' => 401, 'type' => 'application/json', 'body' => '{"error":"EXPIRED_SESSION"}'],
            ['status' => 500, 'type' => null, 'body' => ''],
            'timeout',
        ]);
    }

    return $replies;
};

$cancel = [];
foreach (range(1, 100) as $number) {
    DB::beginTransaction();
    [, $sql] = $seedConnections($number);
    $replies = $revocations();
    $before = Mail::queued(EnableBankingConnectionsCancelledEmail::class)->count();
    $result = $run('banking:cancel-free-enablebanking', []);
    $cancel[] = [
        'sql' => $sql, 'replies' => $replies, ...$result, 'after' => $state(CONNECTIONS_SQL),
        'mails' => Mail::queued(EnableBankingConnectionsCancelledEmail::class)->slice($before)->values()
            ->map(fn (EnableBankingConnectionsCancelledEmail $mail): array => [$mail->to[0]['address'], $mail->user->id, $mail->removedConnectionsCount])->all(),
    ];
    DB::rollBack();
}

$disconnect = [];
foreach (range(1, 100) as $number) {
    DB::beginTransaction();
    [$ids, $sql] = $seedConnections(1000 + $number);
    $replies = $revocations();
    $asked = [];
    foreach (range(1, mt_rand(1, 4)) as $ignored) {
        $id = $pick($ids);
        $asked[] = $pick([$id, $id, $id, " {$id} ", strtoupper($id), '01a2a000-0000-7000-8000-000000000009', 'nope', '', '0', str_replace('-', '', $id)]);
    }
    if ($maybe(8)) {
        $asked = $pick([[''], ['', ' '], ['0']]);
    }
    if ($maybe(35)) {
        // The ordinary use: existing connections, each named once.
        $live = DB::table('banking_connections')->whereNull('deleted_at')->pluck('id')->shuffle()->all();
        $asked = array_slice($live, 0, mt_rand(1, 3)) ?: ['nope'];
    }
    $asked = implode(',', $asked);
    $delete = $maybe(40);
    $result = $run('banking:disconnect', ['ids' => $asked, ...($delete ? ['--delete-accounts' => true] : [])]);
    $disconnect[] = [
        'sql' => $sql, 'replies' => $replies, 'ids' => $asked, 'delete' => $delete, ...$result,
        'after' => $state(CONNECTIONS_SQL),
    ];
    DB::rollBack();
}

$logos = [];
// The uploads' URL as the Rust tests have it.
config(['filesystems.disks.public.url' => 'http://localhost/storage']);
Storage::forgetDisk('public');
foreach (range(1, 100) as $number) {
    DB::beginTransaction();
    DB::table('banks')->delete();
    $replies = $bankIds = [];
    foreach ($maybe(5) ? [] : range(1, mt_rand(1, 6)) as $index) {
        $logo = $pick([
            null,
            '/images/banks/logos/bbva.png', '/images/banks/logos/missing.png', '/images', '//images/banks/logos/bbva.png',
            'not a url', 'https://exa mple.com/a.png', '', 'images/banks/logos/bbva.png', 'https://bänk.test/a.png',
            '/images/banks/logos/../../favicon.ico', '/images/banks/logos/a\\b.png', 'https://bank.test/logo.png',
            'http://localhost/storage/banks/logos/uploaded.png', 'http://localhost/storage/banks/logos/%2e%2e/x.png',
            'http://localhost/storage/banks/logosx/a.png', 'http://localhost/storage/other/a.png',
            'http://enablebanking.com/a.png', 'https://enablebanking.com:443/a.png', 'https://u:p@enablebanking.com/a.png',
            'https://enablebanking.com/a/../b.png', 'https://enablebanking.com/a?x=../b', 'https://enablebanking.com/',
            'https://cdn.enablebanking.com/a.png', 'HTTPS://EnableBanking.com/Up.png', 'https://enablebanking.com/a%2E%2e/b.png',
            'https://storage.googleapis.com/other/a.png', 'https://storage.googleapis.com/gc-prd-institution_icons-production/a.png',
            'https://whisper.money/storage/banks/logos/a.png',
            ...array_fill(0, 24, "https://cdn-logos.gocardless.com/ais/bank-{$index}.png"),
        ]);
        $bankIds[] = Bank::factory()->create([
            'name' => $pick(['Banco & Uno', 'BBVA', 'Caixa *Geral*']), 'logo' => $logo,
            'deleted_at' => $maybe(8) ? now()->subDay() : null,
        ])->id;
        foreach (['HEAD', 'GET'] as $method) {
            $replies["{$method} https://cdn-logos.gocardless.com/ais/bank-{$index}.png"] = $maybe(8) ? 'timeout' : [
                'status' => $pick($method === 'HEAD' ? [200, 200, 200, 204, 302, 304, 403, 404, 405, 405, 500] : [200, 200, 200, 200, 404, 500]),
                'type' => $pick(['image/png', 'IMAGE/SVG+XML', 'application/octet-stream', 'binary; application/octet-stream', 'text/html', null, 'ximage/png']),
                'body' => '',
            ];
        }
    }
    $admins = $pick([null, '', 'admin@example.com', ' First@Example.com , second@example.com,,']);
    config(['app.admin_email' => $admins]);
    $sql = array_values(array_filter([$insert('banks', 'id', $bankIds)]));
    $before = Mail::sent(BrokenBankLogosReportEmail::class)->count();
    $result = $run('banks:check-logos', []);
    $logos[] = [
        'sql' => $sql, 'replies' => $replies, 'admins' => $admins, ...$result, 'after' => $state(LOGOS_SQL),
        'mails' => Mail::sent(BrokenBankLogosReportEmail::class)->slice($before)->values()
            ->map(fn (BrokenBankLogosReportEmail $mail): array => [array_column($mail->to, 'address'), $mail->updatedBanks])->all(),
    ];
    DB::rollBack();
}

$logosUserAgent = $userAgent;

$names = ['BBVA', 'bbva', 'Banco 10', 'Banco 2', 'banco 02', 'Ábaco', 'Zürcher', 'Abanca', 'N26', 'N 26', 'Bank  A', 'Bank A', 'Mock ASPSP', 'Mock ASPSP 2', '', '0', '1.10', '1.9', '1.010', 'a0', 'a00', 'Caja/Rural', "L'Étoile"];
$institutions = [];
foreach (range(1, 30) as $number) {
    $catalogue = [];
    foreach (array_keys(MarketingContent::COUNTRIES) as $country) {
        $catalogue[$country] = array_map(fn (): array => [
            'name' => $pick($names), 'country' => $country,
            ...$pick([[], ['logo' => null], ['logo' => ''], ['logo' => "https://logos.test/é/{$country}.png"]]),
        ], $maybe(70) ? [] : range(1, mt_rand(1, 12)));
        $replies["GET https://api.enablebanking.com/aspsps?country={$country}&psu_type=personal"] = [
            'status' => 200, 'type' => 'application/json', 'body' => json_encode(['aspsps' => $catalogue[$country]]),
        ];
    }
    $path = $pick(['storage/framework/testing/bank-commands-parity.json', '/storage/framework/testing/bank-commands-parity.json']);
    $result = $run('banks:sync-institutions', ['--path' => $path, '--force' => true]);
    $institutions[] = ['catalogue' => $catalogue, 'path' => $path, ...$result, 'file' => file_get_contents(base_path($path))];
    unlink(base_path($path));
}

$parts = [
    ['http', 'https', 'HTTPS', 'ftp', 'mailto', 'file', 'news', 'x-y+z.1', 'ht_tp', '', 'data', '1a'],
    ['://', '://', '://', '://', '://', ':', ':/', ':///', '//', ''],
    ['', '', '', '', 'user@', 'user:pa%20ss@', 'us er@', 'u%zz@', ':@', 'a@b@', 'a[b@'],
    ['example.com', 'example.com', 'a-b.example', '-a.com', 'a-.com', 'a-', 'a-.', 'a_b.com', 'a..b', 'example.com.', '.com', '', 'localhost', '127.0.0.1', '[::1]', '[::zz]', '[::1', 'bänk.test', str_repeat('a', 63).'.com', str_repeat('a', 64).'.com', rtrim(str_repeat('abcdefghi.', 26), '.'), rtrim(str_repeat('abcdefghi.', 25), '.')],
    ['', '', '', ':80', ':', ':65535', ':65536', ':123456', ':8a', ':a', ':-1', ':+80', ':-0', ':080'],
    ['', '/', '/logo.png', '/a b', '/ñ', '?a=1', '#x', '/a:b@c?d#e', "/a\n", '/{}|\\^~[]`<>"'],
];
$urls = [];
foreach (range(1, 2000) as $ignored) {
    $url = implode('', array_map($pick, $parts));
    $urls[$url] = filter_var($url, FILTER_VALIDATE_URL) !== false;
}

$sorted = [];
$pieces = ['a', 'B', 'b', 'z', 'Z', '0', '00', '1', '2', '9', '10', '010', ' ', '  ', "\t", '.', '-', 'é', 'É', '_'];
foreach (range(1, 300) as $ignored) {
    $list = array_map(fn (): string => implode('', array_map(fn (): string => $pick($pieces), range(1, mt_rand(1, 6)))), range(1, mt_rand(2, 9)));
    $sorted[] = [$list, collect($list)->map(fn (string $name): array => ['name' => $name])->sortBy('name', SORT_NATURAL | SORT_FLAG_CASE)->pluck('name')->all()];
}

unlink(base_path($keyPath));

echo json_encode([
    'state_sql' => ['connections' => CONNECTIONS_SQL, 'logos' => LOGOS_SQL],
    'logos_user_agent' => $logosUserAgent,
    'cancel' => $cancel, 'disconnect' => $disconnect, 'logos' => $logos, 'institutions' => $institutions,
    'urls' => array_map(fn (string|int $url, bool $valid): array => [(string) $url, $valid], array_keys($urls), $urls),
    'sorted' => $sorted,
], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n";
