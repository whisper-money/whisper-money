<?php

/*
 * What PHP's `ManifestValidator` says of random manifests, for `widget_manifests_parity.rs`: each
 * manifest with the errors `validate()` gives, the manifest it hands back, or the exception it
 * throws (a blank string where an array belongs passes the rules and breaks the checks after them).
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/widget-manifests-by-php.php > rust/tests/fixtures/widget-manifests-by-php.json
 */

use App\Services\Widgets\Gateway\ManifestValidator;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Validation\ValidationException;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261223);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

require __DIR__.'/random-widget-manifest.php';

$manifests = [];
foreach (range(1, 600) as $index) {
    $candidate = json_decode(json_encode($manifest("Widget {$index}")), true);
    try {
        $manifests[] = ['manifest' => $candidate, 'valid' => app(ManifestValidator::class)->validate($candidate)];
    } catch (ValidationException $exception) {
        $manifests[] = ['manifest' => $candidate, 'errors' => $exception->errors()];
    } catch (Throwable $exception) {
        $manifests[] = ['manifest' => $candidate, 'crash' => $exception->getMessage()];
    }
}

echo json_encode($manifests, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR), "\n";
