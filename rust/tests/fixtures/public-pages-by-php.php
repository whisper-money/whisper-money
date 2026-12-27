<?php

/*
 * What PHP answers on the public pages, for `public_pages_parity.rs`.
 *
 * Each case makes random banks (public, a user's own or deleted; with a logo, an empty one or none;
 * one case has more than the 300 the landing page shows) with random accounts, some deleted, some
 * connected in Spain or elsewhere through a connection that may be deleted. Then the landing page is
 * opened by a guest in a random language (the browser's, or `?lang=`) and by a signed-in user, with
 * sign-ups open or closed. The other public Inertia pages don't depend on the rows: they are opened
 * once in each language. Recorded per visit: the headers for search engines and the props, the
 * landing page's own over the random rows, and every one the pages opened once were given except
 * `translations`, the whole language file.
 * The HTML the browser gets is recorded once per appearance. Regenerate from the repository root,
 * against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/public-pages-by-php.php \
 *         > rust/tests/fixtures/public-pages-by-php.json
 */

use App\Models\User;
use App\Support\Marketing\ComparisonPages;
use App\Support\Marketing\IntegrationsPage;
use App\Support\Marketing\MarketingContent;
use Illuminate\Contracts\Console\Kernel as ConsoleKernel;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Foundation\Vite;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\HtmlString;
use Illuminate\Support\Str;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(ConsoleKernel::class)->bootstrap();

const CASES = 40;
const ROOT = 'http://localhost';
const OWN_PROPS = ['canRegister', 'popularBanks', 'comparisonLinks', 'integrationsLink', 'language'];

mt_srand(20261223);
config(['logging.default' => 'null', 'cache.default' => 'array', 'session.driver' => 'array', 'inertia.ssr.enabled' => false, 'app.url' => ROOT, 'app.name' => 'Laravel', 'boost.browser_logs_watcher' => false]);
// The tags of a Vite build depend on the machine: the page's HTML is recorded without them.
app()->instance(Vite::class, new class extends Vite
{
    public function __invoke($entrypoints, $buildDirectory = null): HtmlString
    {
        return new HtmlString('');
    }

    public function reactRefresh(): HtmlString
    {
        return new HtmlString('');
    }
});

$pick = fn (array $items): mixed => $items[mt_rand(0, count($items) - 1)];
$chance = fn (float $probability): bool => mt_rand() / mt_getrandmax() < $probability;
$kernel = app(Kernel::class);

$respond = function (string $uri, array $headers = [], array $cookies = [], ?User $user = null) use ($kernel) {
    // Each visit is a new visitor's: nothing of the one before it, its language above all.
    app('auth')->forgetGuards();
    app('session')->forgetDrivers();
    app()->forgetInstance('session.store');
    app()->setLocale('en');
    $request = Request::create(ROOT.$uri, 'GET', [], [], []);
    $request->headers->remove('Accept-Language');
    foreach ($headers as $name => $value) {
        $request->headers->set($name, $value);
    }
    foreach ($cookies as $name => $value) {
        $request->cookies->set($name, $value);
    }
    if ($user !== null) {
        app('auth')->guard('web')->setUser($user);
    }
    $response = $kernel->handle($request);
    if ($response->getStatusCode() !== 200) {
        fwrite(STDERR, "{$uri}: {$response->getStatusCode()}\n");
    }

    return $response;
};

$visit = function (string $uri, ?string $language, ?User $user = null, bool $canRegister = true, bool $whole = false) use ($respond): array {
    config(['auth.registration_enabled' => $canRegister]);
    $response = $respond($uri, array_filter(['X-Inertia' => 'true', 'Accept-Language' => $language]), [], $user);
    // As objects, so an empty one isn't recorded as a list.
    $page = json_decode($response->getContent(), flags: JSON_THROW_ON_ERROR);
    $props = (array) $page->props;
    $props = $whole ? $props : array_intersect_key($props, array_flip(OWN_PROPS));
    unset($props['translations']);

    return [
        'uri' => $uri,
        'language' => $language,
        'user' => $user?->id,
        'can_register' => $canRegister,
        'component' => $page->component,
        'robots' => $response->headers->get('X-Robots-Tag'),
        'link' => $response->headers->get('Link'),
        'props' => $props,
    ];
};

$languages = [null, 'es-ES,es;q=0.9', 'fr-FR', 'en-US,en;q=0.5', 'de', 'pt-BR,es;q=0.3'];
$cases = [];

for ($case = 0; $case < CASES; $case++) {
    DB::beginTransaction();
    foreach (['accounts', 'banking_connections', 'banks', 'users'] as $table) {
        DB::table($table)->delete();
    }
    Cache::flush();

    $user = User::factory()->create(['email' => "case{$case}@whisper.test", 'locale' => $pick(['es', 'en', null])]);
    $connections = [];
    foreach (['ES', 'FR', 'DE', 'ES'] as $index => $country) {
        $connections[] = [
            'id' => (string) Str::orderedUuid(),
            'user_id' => $user->id,
            'provider' => 'enablebanking',
            'aspsp_name' => 'Bank',
            'aspsp_country' => $country,
            'status' => 'active',
            'deleted_at' => $index === 3 ? '2026-01-01 00:00:00' : null,
        ];
    }
    $banks = [];
    $accounts = [];
    $count = $case === 0 ? 320 : mt_rand(0, 25);
    for ($index = 0; $index < $count; $index++) {
        $bank = [
            'id' => (string) Str::orderedUuid(),
            // The index keeps the names apart: PHP leaves equal ones in whatever order MySQL gives.
            'name' => $pick(['Ábaco', 'banco', 'Banco', 'Zeta "Q"', 'Ñandú', 'açores', '4 Bank', 'Ötzi']).' '.$index,
            'logo' => $case === 0 || $chance(0.75) ? "/images/banks/{$index}.png" : $pick([null, '']),
            'user_id' => $case !== 0 && $chance(0.12) ? $user->id : null,
            'deleted_at' => $case !== 0 && $chance(0.1) ? '2026-01-01 00:00:00' : null,
        ];
        $banks[] = $bank;
        for ($account = $chance(0.6) ? mt_rand(0, 3) : 0; $account > 0; $account--) {
            $accounts[] = [
                'id' => (string) Str::orderedUuid(),
                'user_id' => $user->id,
                'name' => 'Account',
                'bank_id' => $bank['id'],
                'currency_code' => 'EUR',
                'type' => 'checking',
                'banking_connection_id' => $chance(0.6) ? $pick($connections)['id'] : null,
                'deleted_at' => $chance(0.15) ? '2026-01-01 00:00:00' : null,
            ];
        }
    }
    foreach (['banking_connections' => $connections, 'banks' => $banks, 'accounts' => $accounts] as $table => $rows) {
        foreach (array_chunk($rows, 100) as $chunk) {
            DB::table($table)->insert($chunk);
        }
    }

    $canRegister = $chance(0.7);
    $guest = $visit('/'.$pick(['', '', '?lang=es', '?lang=en', '?lang=xx']), $pick($languages), null, $canRegister);
    $cases[] = [
        'user' => ['id' => $user->id, 'email' => $user->email, 'locale' => $user->locale],
        'rows' => ['banking_connections' => $connections, 'banks' => $banks, 'accounts' => $accounts],
        'visits' => [$guest, $visit('/', $pick($languages), $user, $canRegister)],
    ];
    DB::rollBack();
}

DB::table('banks')->delete();
Cache::flush();
$paths = ['/', '/design-system', '/privacy', '/terms'];
foreach (MarketingContent::LOCALES as $locale) {
    $paths[] = '/'.IntegrationsPage::path($locale);
    foreach (ComparisonPages::index($locale) as $page) {
        $paths[] = $page['path'];
    }
}
$pages = [];
foreach ($paths as $path) {
    foreach (['es', 'fr', 'en'] as $language) {
        $pages[] = $visit($path, $language, whole: true);
    }
}

$html = [];
foreach ([null, 'light', 'dark', 'system'] as $appearance) {
    foreach (['/', '/design-system'] as $path) {
        $html[] = [
            'uri' => $path,
            'appearance' => $appearance,
            // Without the page's data, which is the props above.
            'body' => preg_replace('~(<script[^>]*data-page[^>]*>).*?(</script>)~s', '$1$2', $respond($path, ['Accept-Language' => 'es'], $appearance === null ? [] : ['appearance' => $appearance])->getContent()),
        ];
    }
}

echo json_encode(['cases' => $cases, 'pages' => $pages, 'html' => $html], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
