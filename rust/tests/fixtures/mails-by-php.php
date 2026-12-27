<?php

/*
 * Markdown mails as PHP renders them (HTML with the theme inlined, and the text part), over random
 * names, links and languages, for `mails_render_as_php_renders_them` in `rust/tests/mail.rs`.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/mails-by-php.php > rust/tests/fixtures/mails-by-php.json
 */

use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Notifications\Messages\MailMessage;
use Illuminate\Support\Carbon;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
Carbon::setTestNow('2026-06-01 12:00:00');

mt_srand(20261211);
$pick = fn (array $from) => $from[mt_rand(0, count($from) - 1)];
$names = ['Ana', 'José Ñúñez', 'O\'Brien & Sons', 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李', 'a&amp;b'];
$url = fn () => 'https://app.test/'.$pick(['onboarding/import-link', 'reset-password', 'verify-email']).'/'
    .sprintf('%08x', mt_rand()).'?email='.urlencode($pick($names).'@example.com').'&expires='.mt_rand(1, 9_999_999_999).'&signature='.sprintf('%08x%08x', mt_rand(), mt_rand());

$markdown = app(Markdown::class);
$cases = [];

foreach (range(1, 12) as $index) {
    $locale = $pick(['en', 'es']);
    app()->setLocale($locale);
    $name = $pick($names);
    $link = $url();

    [$view, $data, $input] = match ($index % 3) {
        0 => ['mail.onboarding-import-link', ['userName' => $name, 'url' => $link, 'days' => 7], ['name' => $name, 'url' => $link]],
        1 => ['mail.verify-email', ['userName' => $name, 'verificationUrl' => $link], ['name' => $name, 'url' => $link]],
        2 => (function () use ($link) {
            $minutes = mt_rand(1, 240);
            $message = (new MailMessage)
                ->line(__('You are receiving this email because we received a password reset request for your account.'))
                ->action(__('Reset Password'), $link)
                ->line(__('This password reset link will expire in :count minutes.', ['count' => $minutes]))
                ->line(__('If you did not request a password reset, no further action is required.'));

            return ['notifications::email', $message->data(), ['url' => $link, 'minutes' => $minutes]];
        })(),
    };

    $cases[] = [
        'view' => $view,
        'locale' => $locale,
        'input' => $input,
        'html' => (string) $markdown->render($view, $data),
        'text' => (string) $markdown->renderText($view, $data),
    ];
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
