<?php

/*
 * The mails a bank connection's sync sends, as PHP renders them (subject, HTML with the theme
 * inlined, and the text part) in every language, for `banking_mails_render_as_php_renders_them` in
 * `rust/tests/banking_mails.rs`: the connection expired, an API key was refused, and the daily
 * digest over one bank (one transaction, so the singular) and several (sorted, one of them unnamed).
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/banking-mails-by-php.php > rust/tests/fixtures/banking-mails-by-php.json
 */

use App\Mail\BankingConnectionAuthFailedEmail;
use App\Mail\BankingConnectionExpiredEmail;
use App\Mail\BankTransactionsSyncedEmail;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');

$markdown = app(Markdown::class);
$connectionId = '01a2a000-0000-7000-8000-000000000001';
$render = function (Mailable $mail, string $view) use ($markdown): array {
    $data = $mail->content()->with;

    return [
        'subject' => $mail->envelope()->subject,
        'html' => (string) $markdown->render($view, $data),
        'text' => (string) $markdown->renderText($view, $data),
    ];
};
$cases = [];

foreach (['en', 'es', 'fr'] as $locale) {
    app()->setLocale($locale);
    $user = new User(['name' => 'Ana <López>', 'email' => 'ana@example.com', 'locale' => $locale]);
    $connection = new BankingConnection(['aspsp_name' => 'Banco & Uno']);
    $connection->id = $connectionId;

    $cases[] = ['mail' => 'expired', 'locale' => $locale, ...$render(new BankingConnectionExpiredEmail($user, $connection), 'mail.banking-connection-expired')];
    $cases[] = ['mail' => 'auth_failed', 'locale' => $locale, ...$render(new BankingConnectionAuthFailedEmail($user, $connection), 'mail.banking-connection-auth-failed')];
    foreach ([['Banco & Uno' => 1], ['BBVA' => 3, 'N26' => 1, 'Unknown Bank' => 2]] as $perBank) {
        $cases[] = [
            'mail' => 'digest', 'locale' => $locale, 'per_bank' => $perBank,
            ...$render(new BankTransactionsSyncedEmail($user, array_sum($perBank), $perBank), 'mail.bank-transactions-synced'),
        ];
    }
}

echo json_encode(['user_name' => 'Ana <López>', 'connection_id' => $connectionId, 'bank' => 'Banco & Uno', 'cases' => $cases], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
