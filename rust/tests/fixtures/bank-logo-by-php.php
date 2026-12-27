<?php

/*
 * What PHP's `banks:set-logo` makes of random pictures, for `console_commands/bank_logo.rs`: PNG
 * (true colour or palette, opaque or see-through), JPEG (some turned by their EXIF data), GIF, WebP
 * and BMP, square or not, smaller and larger than a stored logo; then what isn't a picture, servers
 * that fail or can't be reached, and banks that don't exist or were deleted.
 *
 * Recorded per case: the exit code, the output, the bank's logo and the PNG stored.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/bank-logo-by-php.php \
 *         > rust/tests/fixtures/bank-logo-by-php.json
 */

use App\Models\Bank;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Http\Client\ConnectionException;
use Illuminate\Http\Client\Factory;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Storage;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261223);

$draw = function (int $width, int $height, bool $clear, bool $palette): GdImage {
    $picture = $palette ? imagecreate($width, $height) : imagecreatetruecolor($width, $height);
    $colour = fn (int $alpha = 0): int => imagecolorallocatealpha($picture, mt_rand(0, 255), mt_rand(0, 255), mt_rand(0, 255), $alpha);
    if (! $palette) {
        imagealphablending($picture, false);
        imagesavealpha($picture, true);
    }
    $background = $colour($clear ? 127 : 0);
    imagefilledrectangle($picture, 0, 0, $width - 1, $height - 1, $background);
    if ($palette && $clear) {
        imagecolortransparent($picture, $background);
    }
    foreach (range(1, 5) as $ignored) {
        $shape = mt_rand(0, 1) === 1 ? 'imagefilledellipse' : 'imagefilledrectangle';
        $shape($picture, mt_rand(0, $width), mt_rand(0, $height), mt_rand(1, $width), mt_rand(1, $height), $colour($clear && ! $palette ? mt_rand(0, 100) : 0));
    }

    return $picture;
};

$encode = function (GdImage $picture, string $format): string {
    ob_start();
    match ($format) {
        'png' => imagepng($picture),
        'jpeg' => imagejpeg($picture, null, 90),
        'gif' => imagegif($picture),
        'webp' => imagewebp($picture, null, IMG_WEBP_LOSSLESS),
        'bmp' => imagebmp($picture),
    };

    return (string) ob_get_clean();
};

$turned = function (string $jpeg, int $orientation): string {
    $exif = "Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".pack('n', $orientation)."\0\0\0\0\0\0";

    return substr($jpeg, 0, 2)."\xFF\xE1".pack('n', strlen($exif) + 2).$exif.substr($jpeg, 2);
};

$url = 'https://logos.test/logo';
$requests = [];
foreach (range(1, 60) as $number) {
    $format = ['png', 'jpeg', 'gif', 'webp', 'bmp'][$number % 5];
    $palette = $format === 'gif' || ($format === 'png' && mt_rand(0, 2) === 0);
    $clear = in_array($format, ['png', 'gif', 'webp'], true) && mt_rand(0, 2) > 0;
    $width = [1, 16, 100, 249, 250, 251, 300, 333, mt_rand(2, 420)][mt_rand(0, 8)];
    // BMP isn't compressed: small ones keep the fixture small.
    $width = $format === 'bmp' ? min($width, 40) : $width;
    $height = mt_rand(1, 8) === 1 ? $width + mt_rand(1, 40) : $width;
    $body = $encode($draw($width, $height, $clear, $palette), $format);
    if ($format === 'jpeg' && $number % 2 === 0) {
        $body = $turned($body, mt_rand(1, 8));
    }
    $requests[] = ['kind' => $format, 'status' => 200, 'type' => ["image/{$format}", 'IMAGE/PNG', 'image/png; charset=binary'][mt_rand(0, 2)], 'body' => $body];
}
$png = $encode($draw(20, 20, false, false), 'png');
foreach ([[200, 'text/html', '<html></html>'], [200, null, $png], [200, 'application/octet-stream', $png], [200, 'image/png', 'not-an-image'], [200, 'image/png', ''], [200, 'image/svg+xml', '<svg xmlns="http://www.w3.org/2000/svg"/>'], [200, 'image/png', substr($png, 0, 30)], [404, 'image/png', $png], [500, null, ''], [204, 'image/png', '']] as [$status, $type, $body]) {
    $requests[] = ['kind' => 'refused', 'status' => $status, 'type' => $type, 'body' => $body];
}
$good = ['status' => 200, 'type' => 'image/png', 'body' => $png];
$requests[] = ['kind' => 'unreachable', ...$good];
$requests[] = ['kind' => 'unknown bank', ...$good, 'bank' => 'non-existent-uuid'];
$requests[] = ['kind' => 'missing bank', ...$good, 'bank' => '019b0000-0000-7000-8000-000000000000'];
$requests[] = ['kind' => 'deleted bank', ...$good];

$cases = [];
foreach ($requests as $number => $request) {
    DB::beginTransaction();
    Storage::fake('public');
    $bank = Bank::factory()->create(['id' => sprintf('019b1111-0000-7000-8000-%012d', $number), 'name' => 'Banco "Ñ" & <b>Hijos</b>', 'logo' => null]);
    if ($request['kind'] === 'deleted bank') {
        $bank->delete();
    }
    Http::swap(new Factory);
    Http::fake(fn () => $request['kind'] === 'unreachable'
        ? throw new ConnectionException('unreachable')
        : Http::response($request['body'], $request['status'], array_filter(['Content-Type' => $request['type']])));

    $argument = $request['bank'] ?? $bank->id;
    $exit = Artisan::call('banks:set-logo', ['bank' => $argument, 'url' => $url]);
    $stored = Storage::disk('public')->get("banks/logos/{$bank->id}.png");
    $cases[] = [
        'kind' => $request['kind'],
        'bank' => ['id' => $bank->id, 'name' => $bank->name, 'deleted' => $request['kind'] === 'deleted bank'],
        'argument' => $argument,
        'status' => $request['status'],
        'type' => $request['type'],
        'body' => base64_encode($request['body']),
        'exit' => $exit,
        'output' => Artisan::output(),
        'logo' => DB::table('banks')->where('id', $bank->id)->value('logo'),
        'stored' => $stored === null ? null : base64_encode($stored),
    ];
    DB::rollBack();
}

echo json_encode(['url' => $url, 'cases' => $cases], JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), "\n";
