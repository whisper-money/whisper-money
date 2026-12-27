<?php

/*
 * `mail.budget-notification` as PHP renders it (HTML with the theme inlined, and the text part),
 * over random budget states, names, descriptions, currencies and languages, for
 * `budget_mails_render_as_php_renders_them` in `rust/tests/budget_notifications.rs`.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/budget-mails-by-php.php > rust/tests/fixtures/budget-mails-by-php.json
 */

use App\Enums\BudgetNotificationType;
use App\Support\Money;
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
$pick = fn (array $from) => $from[mt_rand(0, count($from) - 1)];
$names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b', 'Pipe | split', 'Back\\slash'];
$descriptions = ['', 'Mercadona', 'AMZN Mktp ES*2K4', 'Rent | June', '<script>x</script>', 'Café "Le Coin"', '**bold** _it_', 'Tab	and  spaces'];

$markdown = app(Markdown::class);
$cases = [];

foreach (range(1, 60) as $index) {
    $locale = $pick(['en', 'es', 'fr']);
    app()->setLocale($locale);
    $type = BudgetNotificationType::cases()[$index % 3];
    $currency = $pick(['EUR', 'USD', 'GBP', 'JPY', 'BRL', 'COP', 'KWD', 'BTC', 'MXN']);
    $allocated = $pick([0, mt_rand(1, 999), mt_rand(1000, 50_000_000)]);
    $spent = $pick([0, mt_rand(-5000, 5000), mt_rand(0, 2 * max($allocated, 1)), $allocated]);
    $start = Carbon::create(2026, mt_rand(1, 12), mt_rand(1, 28));
    $end = $start->copy()->addDays(mt_rand(6, 120));
    $withTransaction = mt_rand(0, 3) > 0;
    $description = $pick($descriptions);
    $transactionAmount = mt_rand(-9_999_999, 9_999_999);
    $userName = $pick($names);
    $budgetName = $pick($names);
    $budgetId = sprintf('01%06x-0000-7000-8000-%012x', mt_rand(0, 0xFFFFFF), mt_rand());
    $remaining = $allocated - $spent;
    $hasLimit = $allocated > 0;

    $data = [
        'userName' => $userName,
        'budgetName' => $budgetName,
        'type' => $type,
        'transaction' => $withTransaction ? (object) ['description' => $description] : null,
        'periodStart' => $start,
        'periodEnd' => $end,
        'hasLimit' => $hasLimit,
        'allocatedFormatted' => Money::format($allocated, $currency),
        'spentFormatted' => Money::format($spent, $currency),
        'remainingFormatted' => Money::format(abs($remaining), $currency),
        'transactionAmountFormatted' => $withTransaction ? Money::format(abs($transactionAmount), $currency) : null,
        'isOverLimit' => $hasLimit && $spent >= $allocated,
        'budget' => $budgetId,
    ];

    $cases[] = [
        'locale' => $locale,
        'input' => [
            'type' => $type->value,
            'user_name' => $userName,
            'budget_name' => $budgetName,
            'budget_id' => $budgetId,
            'currency' => $currency,
            'allocated' => $allocated,
            'spent' => $spent,
            'period_start' => $start->toDateString(),
            'period_end' => $end->toDateString(),
            'transaction' => $withTransaction ? ['description' => $description, 'amount' => $transactionAmount] : null,
        ],
        'html' => (string) $markdown->render('mail.budget-notification', $data),
        'text' => (string) $markdown->renderText('mail.budget-notification', $data),
    ];
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
