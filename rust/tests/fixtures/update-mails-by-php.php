<?php

/*
 * The update emails (`App\Mail\UpdateEmail` over `resources/views/mail/updates`) as PHP renders
 * them: the subject, the HTML with the theme inlined and the text part, for every view in every
 * language, as a campaign (with the unsubscribe link) and as a notice (without), for
 * `update_mails_render_as_php_renders_them` in `rust/tests/update_mails.rs`. The view that reads
 * the reader's subscription is rendered once per state it tells apart. Regenerate from the
 * repository root:
 *
 *     php rust/tests/fixtures/update-mails-by-php.php > rust/tests/fixtures/update-mails-by-php.json
 */

use App\Mail\UpdateEmail;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Facades\URL;
use Laravel\Cashier\Subscription;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');

$markdown = app(Markdown::class);
$unsubscribeUrl = 'https://app.test/email/unsubscribe/marketing?user=u-1&signature=abc';
$name = 'Ana <López> & "Co"';
$views = array_map(fn (string $file) => basename($file, '.blade.php'), glob(__DIR__.'/../../../resources/views/mail/updates/*.blade.php'));
sort($views);

/** A reader whose `default` subscription is in `$state`: none, cancelled but running, or billed. */
$reader = function (string $locale, string $state) use ($name): User {
    $user = new User(['name' => $name, 'email' => 'ana@example.com', 'locale' => $locale]);
    $user->id = 'u-1';
    $subscriptions = collect();
    if ($state !== 'none') {
        $subscription = new Subscription(['type' => 'default', 'stripe_status' => 'active', 'stripe_id' => 'sub_1']);
        $subscription->ends_at = $state === 'grace' ? now()->addDays(10) : null;
        $subscriptions->push($subscription);
    }
    $user->setRelation('subscriptions', $subscriptions);

    return $user;
};

$cases = [];
foreach (['en', 'es', 'fr'] as $locale) {
    app()->setLocale($locale);
    foreach ($views as $view) {
        $states = $view === 'price-increase-extension-oct-2026' ? ['none', 'grace', 'billed'] : ['none'];
        foreach ($states as $state) {
            foreach ([true, false] as $marketing) {
                $mail = new UpdateEmail($reader($locale, $state), $view, '40% off Whisper Money until 1 December', $marketing);
                $data = ['user' => $mail->user, 'unsubscribeUrl' => $marketing ? $unsubscribeUrl : null];
                $cases[] = [
                    'view' => $view, 'locale' => $locale, 'state' => $state, 'marketing' => $marketing,
                    'subject' => $mail->envelope()->subject,
                    'html' => (string) $markdown->render("mail.updates.{$view}", $data),
                    'text' => (string) $markdown->renderText("mail.updates.{$view}", $data),
                ];
            }
        }
    }
}

echo json_encode(['user_name' => $name, 'unsubscribe_url' => $unsubscribeUrl, 'cases' => $cases], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
