<?php

/*
 * The mails a bank connection's sync sends, as PHP renders them (subject, HTML with the theme
 * inlined, and the text part) in every language, for `banking_mails_render_as_php_renders_them` in
 * `rust/tests/banking_mails.rs`: the daily digest over one bank (one transaction, so the singular)
 * and several (sorted, one of them unnamed), the one asking the user to act on a bank and on an
 * API-key provider for every reason, the month-end notice for one and several closed
 * connections, and the admins' report of broken logos.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/banking-mails-by-php.php > rust/tests/fixtures/banking-mails-by-php.json
 */

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingProvider;
use App\Mail\BankingConnectionActionRequiredEmail;
use App\Mail\BankTransactionsSyncedEmail;
use App\Mail\BrokenBankLogosReportEmail;
use App\Mail\EnableBankingConnectionsCancelledEmail;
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
    foreach ([['Banco & Uno' => 1], ['BBVA' => 3, 'N26' => 1, 'Unknown Bank' => 2]] as $perBank) {
        $cases[] = [
            'mail' => 'digest', 'locale' => $locale, 'per_bank' => $perBank,
            ...$render(new BankTransactionsSyncedEmail($user, array_sum($perBank), $perBank), 'mail.bank-transactions-synced'),
        ];
    }
    foreach ([BankingProvider::EnableBanking, BankingProvider::Wise] as $provider) {
        $connection = (new BankingConnection)->forceFill(['id' => $connectionId, 'aspsp_name' => 'Banco & Uno', 'provider' => $provider]);
        foreach (BankingConnectionActionReason::cases() as $reason) {
            $cases[] = [
                'mail' => 'action_required', 'locale' => $locale, 'provider' => $provider->value, 'reason' => $reason->value, 'connection' => $connectionId,
                ...$render(new BankingConnectionActionRequiredEmail($user, $connection, $reason), 'mail.banking-connection-action-required'),
            ];
        }
    }
    foreach ([1, 3] as $count) {
        $cases[] = [
            'mail' => 'cancelled', 'locale' => $locale, 'count' => $count,
            ...$render(new EnableBankingConnectionsCancelledEmail($user, $count), 'mail.enable-banking-connections-cancelled'),
        ];
    }
}

app()->setLocale('en');
$cleared = [
    ['id' => $connectionId, 'name' => 'Banco & Uno', 'previous_logo' => 'https://logos.test/a_b.png?x=1&y=<2>'],
    ['id' => '01a2a000-0000-7000-8000-000000000002', 'name' => 'Caixa *Geral*', 'previous_logo' => '/images/banks/logos/missing.png'],
    ['id' => '01a2a000-0000-7000-8000-000000000003', 'name' => 'BBVA', 'previous_logo' => 'not a url'],
];
foreach ([1, 3] as $count) {
    $banks = array_slice($cleared, 0, $count);
    $cases[] = ['mail' => 'broken_logos', 'locale' => 'en', 'banks' => $banks, ...$render(new BrokenBankLogosReportEmail($banks), 'mail.broken-bank-logos-report')];
}

echo json_encode(['user_name' => 'Ana <López>', 'cases' => $cases], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
