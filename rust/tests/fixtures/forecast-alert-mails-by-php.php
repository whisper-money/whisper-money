<?php

/*
 * The forecast alert email as PHP renders it (subject, HTML with the theme inlined, and the text
 * part), over random months, distances, minimums and languages, for
 * `forecast_alert_emails_render_as_php_renders_them` in `rust/tests/forecast_alert_mail.rs`.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/forecast-alert-mails-by-php.php > rust/tests/fixtures/forecast-alert-mails-by-php.json
 */

use App\Mail\ForecastAlertEmail;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
Carbon::setTestNow('2026-06-01 12:00:00');

mt_srand(20261212);
$markdown = app(Markdown::class);
$cases = [];

foreach (range(0, 17) as $index) {
    // Every language, the three forms of the distance (this month, next month, further) and both
    // sentences, over random months.
    $locale = ['en', 'es', 'fr'][$index % 3];
    app()->setLocale($locale);
    $month = sprintf('%04d-%02d', mt_rand(2025, 2031), mt_rand(1, 12));
    $monthsAway = [0, 1, mt_rand(2, 13)][intdiv($index, 3) % 3];
    $belowMinimum = $index >= 9;
    $mail = new ForecastAlertEmail($month, $monthsAway, $belowMinimum, []);
    $data = $mail->content()->with;

    $cases[] = [
        'locale' => $locale,
        'month' => $month,
        'monthsAway' => $monthsAway,
        'belowMinimum' => $belowMinimum,
        'subject' => $mail->envelope()->subject,
        'html' => (string) $markdown->render('mail.forecast-alert', $data),
        'text' => (string) $markdown->renderText('mail.forecast-alert', $data),
    ];
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
