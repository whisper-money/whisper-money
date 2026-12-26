<?php

use Dedoc\Scramble\Generator;
use Dedoc\Scramble\Scramble;
use Illuminate\Support\Str;

/**
 * The Rust app serves `GET /api/v1/openapi.json` from a copy of the spec Scramble generates here
 * (`rust/resources/api/openapi.json`), encoded as OpenApiController encodes it. The server and
 * OAuth URLs start with `{{APP_URL}}` instead of the app URL, for the Rust app to fill in.
 *
 * The spec is generated without Scramble's cache, against the migrated test database Scramble
 * reads column types from, as `scramble:cache` generates it on deploy after the migrations.
 * A change to the public API's documented shape has to reach that file too.
 */
test('the Rust app\'s OpenAPI spec is the one Scramble generates', function (): void {
    $path = dirname(__DIR__, 4).'/rust/resources/api/openapi.json';
    $appUrl = rtrim((string) config('app.url'), '/');
    $placeholder = fn (string $url): string => Str::replaceStart($appUrl, '{{APP_URL}}', $url);

    $spec = app(Generator::class)(Scramble::getGeneratorConfig(Scramble::DEFAULT_API));
    foreach ($spec['servers'] as $index => $server) {
        $spec['servers'][$index]['url'] = $placeholder($server['url']);
    }
    foreach ($spec['components']['securitySchemes']['oauth2']['flows'] as $name => $flow) {
        foreach (['authorizationUrl', 'tokenUrl', 'refreshUrl'] as $field) {
            if (isset($flow[$field])) {
                $spec['components']['securitySchemes']['oauth2']['flows'][$name][$field] = $placeholder($flow[$field]);
            }
        }
    }
    $expected = json_encode($spec, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);

    if (getenv('REFRESH_RUST_OPENAPI_SPEC') === '1') {
        file_put_contents($path, $expected);
    }

    expect(file_get_contents($path))->toBe(
        $expected,
        "rust/resources/api/openapi.json differs from the spec Scramble generates, so the Rust app would serve\n"
        ."an outdated /api/v1/openapi.json. Regenerate it and commit the file:\n"
        .'  REFRESH_RUST_OPENAPI_SPEC=1 php artisan test tests/Feature/Api/V1/OpenApiRustSpecTest.php',
    );
});
