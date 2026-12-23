<?php

/*
 * What PHP makes of the request values the app's settings are read against, for
 * `request_settings_parity.rs`: the language and the format locale (`format_locales.*`) a random
 * `Accept-Language` header and stored language give, the `SignupPlan` a random `?plan=` names and
 * the admins a random `ADMIN_EMAIL` lists. Regenerate from the repository root:
 *
 *     APP_ENV=testing php rust/tests/fixtures/request-settings-by-php.php \
 *         > rust/tests/fixtures/request-settings-by-php.json
 */

use App\Enums\Locale;
use App\Enums\SignupPlan;
use App\Models\User;
use App\Services\FormatLocaleOptions;
use Illuminate\Contracts\Console\Kernel;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261223);

$pick = fn (array $from): mixed => $from[mt_rand(0, count($from) - 1)];

$codes = config('format_locales.options');
$tags = [...$codes, 'es', 'fr', 'en', 'de', 'pt', 'zh', '*', 'es-xx', 'en-ZZ', 'fr-BE', 'x-klingon', 'i-default', ''];
$recase = function (string $tag) use ($pick): string {
    return match (mt_rand(0, 4)) {
        0 => strtolower($tag),
        1 => strtoupper($tag),
        2 => str_replace('-', '_', $tag),
        default => $tag,
    };
};
$quality = fn (): string => $pick(['', '', '', ';q=0.9', ';q=0.5', ';q=1', ';q=0', ';q=0.10', ';q=.8', ';q=abc', '; q=0.7', ';level=1']);
$header = function () use ($pick, $tags, $recase, $quality): ?string {
    if (mt_rand(0, 14) === 0) {
        return null;
    }
    $parts = [];
    for ($i = mt_rand(0, 5); $i > 0; $i--) {
        $parts[] = $recase($pick($tags)).$quality();
    }

    return implode($pick([',', ', ', ',,', ' , ']), $parts);
};
$languages = [null, 'en', 'es', 'fr', 'de', '', 'ES', 'es-MX', 'fr_CA', 'e', 'é', 'pt-BR'];

$locales = [];
foreach (['', 'es', 'fr', 'ES', 'es-MX', 'es,en', 'es;q=0.5', 'fr-CA,fr;q=0.9', 'en-US,es;q=0.9', 'esp', 'french', 'es-',
    'es-MX;q = 0.5, en-GB;q=0.4', 'es-MX;Q=0.1, en-GB;q=0.4', 'es-MX;q=, en-GB;q=0.4', 'es-MX;q, en-GB', 'es-MX;q=0.9, en-GB;q=0.5, es-MX;q=0.1',
    'es-MX;q=-1, en-GB;q=0', 'es-MX;q=1e-1, en-GB;q=0.05', 'es-MX;;q=0.2, en-GB;q=0.3', '  en-gb  ;  q=0.3 ,  es-mx ',
    ';es-MX', 'en-GB;q=0.5, ;es-MX;q=0.9', 'es-MX;q=-0, en-GB;q=0', '=es-MX, en-GB;q=0.5'] as $fixed) {
    $locales[] = ['header' => $fixed, 'language' => null];
}
for ($i = 0; $i < 300; $i++) {
    $locales[] = ['header' => $header(), 'language' => $pick($languages)];
}
$options = app(FormatLocaleOptions::class);
foreach ($locales as &$case) {
    $case['detected_language'] = Locale::detectFromHeader($case['header'])->value;
    $case['requested'] = $options->requestedInHeader($case['header']);
    $case['format_locale'] = $options->detectFromHeader($case['header'], $case['language']);
    $case['fallback'] = $options->fallbackFor($case['language']);
}
unset($case);

$plans = [];
foreach (['free', 'paid', 'Free', 'PAID', ' free', 'paid ', '', 'pro', 'freee', '0', 'null'] as $value) {
    $plans[] = ['value' => $value, 'plan' => SignupPlan::fromRequest($value)?->value];
}

$spaces = [' ', "\t", "\n", "\r", "\0", "\x0B", "\x0C", "\u{A0}", "\u{2003}", ''];
$names = ['Ana', 'ÁLVARO', 'İrem', 'ΣΟΦΙΑ', 'straße', 'JOSÉ', 'ǅemal', 'Admin', 'ops'];
$admins = [];
foreach (['0', '0, Ana@example.com', ' 0 ,,00'] as $value) {
    config(['app.admin_email' => $value]);
    $admins[] = ['value' => $value, 'emails' => User::adminEmails()];
}
for ($i = 0; $i < 120; $i++) {
    $emails = [];
    for ($j = mt_rand(0, 4); $j > 0; $j--) {
        $email = $pick($names).mt_rand(1, 9).'@'.$pick(['Whisper.Money', 'example.com', 'EXAMPLE.ES']);
        $emails[] = $pick($spaces).$email.$pick($spaces);
    }
    $value = implode($pick([',', ', ', ',,']), $emails);
    config(['app.admin_email' => $value]);
    $admins[] = ['value' => $value, 'emails' => User::adminEmails()];
}

echo json_encode(['locales' => $locales, 'plans' => $plans, 'admins' => $admins], JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), "\n";
