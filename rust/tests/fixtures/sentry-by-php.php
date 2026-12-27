<?php

/*
 * What PHP sends to Sentry, for `error_tracking.rs`: the envelopes of errors in requests, commands and the
 * jobs that set a scope of their own, and of log lines.
 *
 * Sentry is on with a made-up DSN, as in production, and a transport that only records: nothing
 * leaves the process.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing CACHE_STORE=array BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/sentry-by-php.php \
 *         > rust/tests/fixtures/sentry-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\ImportStatus;
use App\Exceptions\Banking\ExpiredBankingSessionException;
use App\Exceptions\Banking\InaccessibleBankAccountException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Exceptions\Banking\WrongTransactionsPeriodException;
use App\Jobs\CategorizeImportedTransactionsJob;
use App\Jobs\ProcessFullImportJob;
use App\Jobs\SyncBankingConnectionJob;
use App\Jobs\UndoImportJob;
use App\Models\BankingConnection;
use App\Models\Import;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Contracts\Debug\ExceptionHandler;
use Illuminate\Contracts\Http\Kernel as HttpKernel;
use Illuminate\Foundation\Bootstrap\LoadConfiguration;
use Illuminate\Foundation\Bootstrap\RegisterProviders;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Http\Request;
use Illuminate\Queue\Events\JobProcessing;
use Illuminate\Queue\Jobs\SyncJob;
use Illuminate\Queue\MaxAttemptsExceededException;
use Illuminate\Support\Arr;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Route;
use League\OAuth2\Server\Exception\OAuthServerException;
use Sentry\ClientBuilder;
use Sentry\Event;
use Sentry\Laravel\Http\LaravelRequestFetcher;
use Sentry\Laravel\Integration;
use Sentry\Options;
use Sentry\SentrySdk;
use Sentry\Serializer\PayloadSerializer;
use Sentry\State\Scope;
use Sentry\Transport\Result;
use Sentry\Transport\ResultStatus;
use Sentry\Transport\TransportInterface;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';

$transport = new class implements TransportInterface
{
    /** @var list<array<string, mixed>> */
    public array $items = [];

    public function send(Event $event): Result
    {
        [, $header, $payload] = explode("\n", (new PayloadSerializer(new Options))->serialize($event));
        $payload = json_decode($payload, true);
        array_push($this->items, ...match (json_decode($header, true)['type']) {
            'event' => [['event' => $this->event($payload)]],
            'log' => array_map(fn (array $log): array => ['log' => $this->log($log)], $payload['items']),
        });

        return new Result(ResultStatus::success(), $event);
    }

    /** What the port sends too: not PHP's stack, modules, breadcrumbs, flags nor trace. */
    private function event(array $event): array
    {
        return [
            'environment' => $event['environment'],
            'release' => $event['release'],
            'transaction' => $event['transaction'] ?? null,
            'user' => isset($event['user']) ? array_filter($event['user']) : null,
            'tags' => $event['tags'] ?? null,
            'contexts' => Arr::except($event['contexts'], ['os', 'runtime', 'trace', 'flags']) ?: null,
            'request' => isset($event['request'])
                ? [...$event['request'], 'headers' => array_map(fn (array $values): string => implode(', ', $values), Arr::except($event['request']['headers'], ['content-length']))]
                : null,
            'exceptions' => array_column($event['exception']['values'], 'value'),
        ];
    }

    private function log(array $log): array
    {
        $own = ['sentry.environment', 'server.address', 'sentry.trace.parent_span_id', 'sentry.release', 'sentry.sdk.name', 'sentry.sdk.version', 'sentry.origin', 'userId'];

        return [
            'level' => $log['level'],
            'body' => $log['body'],
            'attributes' => array_map(fn (array $attribute): mixed => $attribute['value'], Arr::except($log['attributes'], $own)) ?: null,
        ];
    }

    public function close(?int $timeout = null): Result
    {
        return new Result(ResultStatus::success());
    }

    /** @return list<array<string, mixed>> */
    public function take(): array
    {
        return tap($this->items, fn () => $this->items = []);
    }
};

$app->afterBootstrapping(LoadConfiguration::class, fn () => config([
    'sentry.dsn' => 'http://public@sentry.invalid/1',
    'sentry.release' => 'whisper-money@cross-check',
    'sentry.environment' => 'production',
    'sentry.enable_logs' => true,
    'subscriptions.enabled' => false,
    'logging.default' => 'sentry_logs',
    'logging.channels.sentry_logs.level' => 'info',
]));
$app->afterBootstrapping(RegisterProviders::class, fn () => $app->extend(
    ClientBuilder::class,
    fn (ClientBuilder $builder) => $builder->setTransport($transport),
));
$app->make(Kernel::class)->bootstrap();

$boom = fn () => throw new RuntimeException('the probe broke', 7, new LogicException('its cause'));
Route::middleware('web')->match(['get', 'post'], 'sentry-probe/{probe}', $boom);
Route::middleware('web')->get('sentry-missing/{probe}', fn () => abort(404));
Route::middleware('web')->get('sentry-unavailable/{probe}', fn () => abort(503, 'down for a while'));
Route::middleware('web')->get('sentry-logs/{probe}', function (): string {
    Log::info('an info line', ['connection_id' => 'abc', 'count' => 3]);
    Log::warning('a warning line');
    Log::error('an error line', ['ratio' => 0.5, 'done' => true]);
    Log::debug('a debug line');

    return 'logged';
});
Route::middleware('api-v1')->get('api/v1/sentry-probe/{probe}', $boom);

DB::beginTransaction();
$cases = [];

/** Starts each case with a hub of its own, as a new PHP process would. */
$record = function (string $name, Closure $act) use ($transport, &$cases): void {
    SentrySdk::getCurrentHub()->configureScope(fn (Scope $scope) => $scope->clear());
    Integration::setTransaction(null);
    app()->forgetInstance(LaravelRequestFetcher::CONTAINER_PSR7_INSTANCE_KEY);
    $transport->take();
    $act();
    Sentry\logger()->flush();
    $cases[$name] = $transport->take();
};

$users = [
    'guest' => null,
    'user' => User::factory()->onboarded()->create(['name' => 'Secret Name', 'email' => 'affected@example.com']),
];
$request = function (string $method, string $uri, ?User $user, array $body = [], array $server = [], ?string $content = null) use ($app): int {
    $app->forgetInstance('auth');
    Auth::clearResolvedInstances();
    $request = Request::create('http://localhost'.$uri, $method, $body, server: [
        'HTTP_USER_AGENT' => 'probe/1', 'HTTP_ACCEPT' => 'text/html', 'REMOTE_ADDR' => '203.0.113.9', ...$server,
    ], content: $content);
    $app->instance('request', $request);
    if ($user !== null) {
        auth()->guard('web')->setUser($user);
    }

    return $app->make(HttpKernel::class)->handle($request)->getStatusCode();
};

foreach ($users as $who => $user) {
    foreach (['sentry-probe', 'sentry-missing', 'sentry-unavailable', 'sentry-logs'] as $path) {
        $uri = "/{$path}/42?tab=all&token=secret";
        $record("GET {$path} {$who}", fn () => $request('GET', $uri, $user));
    }
}
$app->bind(PreventRequestForgery::class, fn () => new class
{
    public function handle($request, Closure $next)
    {
        return $next($request);
    }
});
$record('POST sentry-probe user', fn () => $request(
    'POST', '/sentry-probe/42', $users['user'], ['amount' => '1200', 'password' => 'hunter2'],
    ['HTTP_AUTHORIZATION' => 'Bearer secret', 'HTTP_COOKIE' => 'a=b', 'CONTENT_LENGTH' => 28],
));
$record('POST json sentry-probe guest', fn () => $request(
    'POST', '/sentry-probe/42', null, [], ['CONTENT_TYPE' => 'application/json', 'CONTENT_LENGTH' => 36], json_encode(['amount' => 1200, 'password' => 'hunter2']),
));

$token = $users['user']->createToken('probe', ['api:read'])->plainTextToken;
$record('GET api/v1/sentry-probe', fn () => $request(
    'GET', '/api/v1/sentry-probe/42', null, server: ['HTTP_AUTHORIZATION' => "Bearer {$token}", 'HTTP_ACCEPT' => 'application/json'],
));
$app->instance('request', Request::create('http://localhost'));

$connection = BankingConnection::factory()->awaitingMapping()->for($users['user'])->create(['provider' => 'binance', 'status' => BankingConnectionStatus::AwaitingMapping]);
$import = Import::factory()->for($users['user'])->create(['status' => ImportStatus::Completed]);

/** Runs the job as the worker does, then reports a failure in its scope. */
$queued = fn (object $job): SyncJob => new SyncJob($app, json_encode(['uuid' => 'probe', 'displayName' => $job::class, 'job' => 'Illuminate\Queue\CallQueuedHandler@call', 'data' => ['commandName' => $job::class, 'command' => serialize($job)]]), 'database', 'default');
$run = function (object $job) use ($app, $queued): void {
    event(new JobProcessing('database', $queued($job)));
    $app->call([$job, 'handle']);
    $app->make(ExceptionHandler::class)->report(new RuntimeException('the job broke'));
};
$jobs = [
    'SyncBankingConnectionJob' => new SyncBankingConnectionJob($connection),
    'ProcessFullImportJob' => new ProcessFullImportJob($import),
    'UndoImportJob' => new UndoImportJob($import),
    'CategorizeImportedTransactionsJob' => new CategorizeImportedTransactionsJob($import),
];
foreach ($jobs as $name => $job) {
    $record("job {$name}", function () use ($run, $job): void {
        try {
            $run($job);
        } catch (Throwable $error) {
            report($error);
        }
    });
}

Artisan::command('sentry:probe', $boom);
$record('command', function () use ($app): void {
    try {
        $app->make(Kernel::class)->call('sentry:probe');
    } catch (Throwable $error) {
        report($error);
    }
});
$record('OAuth client error', fn () => report(OAuthServerException::accessDenied()));
$record('OAuth server error', fn () => report(OAuthServerException::serverError('boom')));
$record('MaxAttemptsExceededException bank sync', fn () => report(MaxAttemptsExceededException::forJob($queued($jobs['SyncBankingConnectionJob']))));
$record('MaxAttemptsExceededException import', fn () => report(MaxAttemptsExceededException::forJob($queued($jobs['UndoImportJob']))));
foreach ([TransientBankingProviderException::class, ExpiredBankingSessionException::class, InaccessibleBankAccountException::class, WrongTransactionsPeriodException::class] as $expected) {
    $record(class_basename($expected), fn () => report(new $expected('the bank said no')));
}

DB::rollBack();

$ids = [$users['user']->id => '<user>', $connection->id => '<connection>', $import->id => '<import>'];
echo strtr(json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), $ids), "\n";
