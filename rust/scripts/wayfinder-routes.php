<?php

/*
 * Writes what the frontend knows each PHP route by, which the Rust `wayfinder:generate` reads, into
 * rust/resources/wayfinder/routes.txt, and the hash of every file PHP's makes of those routes, which
 * rust/tests/wayfinder.rs compares with Rust's, into rust/tests/fixtures/wayfinder-by-php.json.
 * It also copies Wayfinder's own helpers, rust/resources/wayfinder/index.ts. CI's `parity-schema` job
 * fails when rerunning it changes a file. Rerun after the PHP app's routes, the models bound to them
 * or Wayfinder change, with a migrated database (its column types tell the type of each model's key):
 *
 *     php rust/scripts/wayfinder-routes.php
 */

use App\Services\Parity\Inventory\Collectors\RouteCollector;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Routing\Route;
use Illuminate\Routing\RouteCollection;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Route as Router;
use Illuminate\Support\Facades\Schema;
use Laravel\Wayfinder\Parameter;
use Laravel\Wayfinder\Route as WayfinderRoute;
use Symfony\Component\Finder\SplFileInfo;

require __DIR__.'/../../vendor/autoload.php';
$app = require __DIR__.'/../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

// Without the tables Wayfinder guesses the types, and says nothing.
if (! Schema::hasTable('users')) {
    fwrite(STDERR, "Migrate the database first.\n");
    exit(1);
}

// Those of the parity inventory: not Boost's, Sanctum's nor the local disk's, which Rust lacks.
$ported = collect($app->make(RouteCollector::class)->collect())
    ->map(fn ($item): string => implode('|', $item->signature['methods']).' '.$item->signature['uri']);
$routes = collect(Router::getRoutes()->getRoutes())->filter(fn (Route $route): bool => $ported->contains(
    implode('|', array_diff($route->methods(), ['HEAD'])).' /'.ltrim($route->uri(), '/'),
));

$lines = $routes->map(function (Route $route): string {
    $wayfinder = new WayfinderRoute($route, collect(), null, null);
    $uri = '/'.ltrim($route->uri(), '/');

    /** @var Parameter $parameter */
    foreach ($wayfinder->parameters() as $parameter) {
        $type = $parameter->types === 'string' ? '' : ":{$parameter->types}";
        $binding = $parameter->key === null ? '' : ":{$parameter->key}{$type}";
        $uri = preg_replace('/\{'.$parameter->name.'(:\w+)?(\??)\}/', "{{$parameter->name}{$binding}$2}", $uri);
    }

    return implode(' ', [implode('|', $route->methods()), $uri, $wayfinder->name() ?? '-', ltrim($route->getActionName(), '\\')]);
});
file_put_contents(__DIR__.'/../resources/wayfinder/routes.txt', $lines->implode("\n")."\n");

Router::setRoutes($routes->reduce(function (RouteCollection $kept, Route $route): RouteCollection {
    $kept->add($route);

    return $kept;
}, new RouteCollection));
File::copy(base_path('vendor/laravel/wayfinder/resources/js/wayfinder.ts'), __DIR__.'/../resources/wayfinder/index.ts');

$directory = sys_get_temp_dir().'/wayfinder-by-php-'.getmypid();
Artisan::call('wayfinder:generate', ['--with-form' => true, '--path' => $directory]);

$hashes = collect(File::allFiles($directory))
    // The `@see` lines name PHP's files, and Rust's handlers in Rust.
    ->mapWithKeys(fn (SplFileInfo $file): array => [
        substr($file->getPathname(), strlen($directory) + 1) => hash('xxh128', preg_replace('/^\* @see .*\n/m', '', $file->getContents())),
    ])
    ->sortKeys();
file_put_contents(__DIR__.'/../tests/fixtures/wayfinder-by-php.json', json_encode($hashes, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES)."\n");
File::deleteDirectory($directory);
