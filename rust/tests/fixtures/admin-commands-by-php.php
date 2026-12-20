<?php

/*
 * What PHP's `POST /admin/run` answers over random input, for `pages/admin/commands.rs`.
 *
 * Each case posts a random `command` (an allowed line, one that isn't, a blank, a number, a list
 * or nothing) and random `arguments` (the shapes the curated commands take, quotes, backslashes,
 * escapes, padding, characters a shell would act on, too long, a list or nothing) as JSON, so a
 * refusal comes back as the 422 with every field's messages. `Artisan::call()` is mocked: nothing
 * runs, and an accepted case records the line it would have run and the arguments Symfony's
 * `StringInput` splits it into. Recorded per case: the body, the status, the errors, the line and
 * its arguments.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/admin-commands-by-php.php \
 *         > rust/tests/fixtures/admin-commands-by-php.json
 */

use App\Http\Controllers\AdminController;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel as ConsoleKernel;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Symfony\Component\Console\Input\StringInput;
use Symfony\Component\Console\Output\BufferedOutput;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(ConsoleKernel::class)->bootstrap();

const ADMIN_EMAIL = 'admin@whisper.test';
const CASES = 400;

mt_srand(20261221);
config([
    'logging.default' => 'null',
    'cache.default' => 'array',
    'app.admin_email' => ADMIN_EMAIL,
]);

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;

$lines = array_keys(AdminController::allowedCommands());

/** Random arguments: mostly what the pattern allows, sometimes what it doesn't. */
$arguments = function () use ($pick, $chance): mixed {
    if ($chance(0.08)) {
        return $pick([null, '', '   ', ['--force'], 7, '0', ' 0 ', '00']);
    }
    $pieces = [
        '--force', '--dry-run', '--days=7', '--top=5', '--country=ES', 'someone@whisper.money',
        '"Banco Mediolanum"', "'Trade Republic'", 'App\\Features\\SampleRolloutFeature', '25%',
        'resources/notices/my-notice', '--name="a b"', '"a\\"b"', '"x\\ty"', '"\\x41\\101"', '"open',
        'a\\b"c d"', 'é', 'ñandú', '_', ',', ':', '+', '-', '=', '@', '.', '/',
    ];
    $bad = ['; rm -rf $(pwd)', '|', '&&', '`id`', '<', '>', '$HOME', '!', '#', '*', "\t", "a\nb", '(', '[x]'];
    $parts = [];
    for ($count = mt_rand(1, 5); $count > 0; $count--) {
        $parts[] = $chance(0.1) ? $pick($bad) : $pick($pieces);
    }
    $text = implode($pick([' ', ' ', '  ', '']), $parts);
    if ($chance(0.05)) {
        $text = str_repeat('a', mt_rand(195, 205));
    }

    return $pick(['', '', '', ' ', "\n"]).$text.$pick(['', '', ' ', "\t"]);
};

$cases = [];
for ($index = 0; $index < CASES; $index++) {
    DB::beginTransaction();
    DB::table('users')->delete();
    $admin = User::factory()->create(['email' => ADMIN_EMAIL]);

    $body = [];
    $command = $chance(0.85)
        ? $pick($lines)
        : $pick([null, '', 'migrate:fresh', 'banking:health --force', ' resend:sync ', 5, ['resend:sync']]);
    if ($command !== null || $chance(0.5)) {
        $body['command'] = $command;
    }
    if ($chance(0.75)) {
        $body['arguments'] = $arguments();
    }

    $ran = null;
    Artisan::partialMock()
        ->shouldReceive('call')
        ->andReturnUsing(function (string $line, array $parameters, BufferedOutput $output) use (&$ran): int {
            $ran = $line;

            return 0;
        });

    app('auth')->forgetGuards();
    app('auth')->guard('web')->setUser($admin);
    app('auth')->shouldUse('web');
    $request = Request::create('/admin/run', 'POST', [], [], [], [
        'CONTENT_TYPE' => 'application/json',
        'HTTP_ACCEPT' => 'application/json',
    ], json_encode($body));
    $kernel = app(Kernel::class);
    $response = $kernel->handle($request);
    $kernel->terminate($request, $response);
    Artisan::clearResolvedInstance(ConsoleKernel::class);
    Artisan::swap(app(ConsoleKernel::class));

    $tokenize = new ReflectionMethod(StringInput::class, 'tokenize');
    $cases[] = [
        'body' => $body,
        'status' => $response->getStatusCode(),
        'errors' => $response->getStatusCode() === 422 ? json_decode((string) $response->getContent(), true)['errors'] : null,
        'line' => $ran,
        'tokens' => $ran === null ? null : $tokenize->invoke(new StringInput(''), $ran),
    ];
    DB::rollBack();
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), "\n";
