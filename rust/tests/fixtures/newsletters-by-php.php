<?php

/*
 * Newsletters as PHP's `NewsletterMail` sends them, over random copies, for the `cross_check`
 * module of `newsletters.rs`. Each copy has a body of random Markdown blocks (headings, emphasis,
 * lists, links and images, tables, code, quotes, raw HTML, entities PHP decodes and some it doesn't, an unsafe link) with `{name}`
 * at the start of a line, inside a sentence or wrapped in emphasis; a reader whose name may carry
 * Markdown, HTML, punctuation or only whitespace (NEL included), or no reader at all (a test send); a tracked
 * recipient or none; a preheader or none (or one PHP reads as false); any sender and any language. Each case records what the
 * array mailer was handed: sender, reply-to, subject, the unsubscribe headers, both parts.
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     DB_DATABASE=<scratch> php rust/tests/fixtures/newsletters-by-php.php > rust/tests/fixtures/newsletters-by-php.json
 */

use App\Mail\NewsletterMail;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'app.name' => 'Whisper Money',
    'app.url' => 'https://app.test',
    'mail.newsletter_senders' => [
        'hi' => ['address' => 'hi@whisper.money', 'name' => 'Álvaro y Víctor'],
        'no_reply' => ['address' => 'no-reply@whisper.money', 'name' => 'Whisper Money', 'reply_to' => 'hi'],
        'victor' => ['address' => 'victor@whisper.money', 'name' => 'Víctor de Whisper Money'],
        'alvaro' => ['address' => 'alvaro@whisper.money', 'name' => 'Álvaro de Whisper Money'],
    ],
]);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
Carbon::setTestNow('2026-12-20 12:00:00');
mt_srand(20261221);
$pick = fn (array $from) => $from[array_rand($from)];
$maybe = fn (int $percent): bool => mt_rand(1, 100) <= $percent;

$placeholders = ['{name}', '**{name}**', '*{name}*', '_{name}_', '__{name}__', '***{name}***', '*_{name}_*'];
$blocks = [
    fn ($p) => "Hi {$p}, welcome back.",
    fn ($p) => "{$p}, look at this.",
    fn ($p) => "Thanks, {$p}.",
    fn ($p) => "Hola {$p},\nesto es nuevo.",
    fn ($p) => "# Big news for {$p}",
    fn ($p) => "## Budgets\n\nWe shipped **budgets** and _labels_ and `code`.",
    fn ($p) => "- one\n- two with [a link](https://whisper.money/a?b=1&c=2)\n- three",
    fn ($p) => "1. first\n2. second\n   - nested",
    fn ($p) => '![Budgets](https://whisper.money/budgets.png "A title")',
    fn ($p) => "| Plan | Price |\n|:-----|------:|\n| Pro | 4 € |\n| Free | 0 |",
    fn ($p) => "```\nlet x = 1 < 2;\n```",
    fn ($p) => "> A quote with **bold**\n> on two lines",
    fn ($p) => '<p style="color: red">Raw <b>HTML</b> block</p>',
    fn ($p) => 'Inline <span>html</span> & entities: &copy; &amp; &#169; &nbsp;done',
    fn ($p) => '[Click me](javascript:alert(1)) and <https://whisper.money>',
    fn ($p) => "Line one  \nline two after a hard break",
    fn ($p) => 'Ünïcödé — “quotes” and ‘single’ … 100 % ¿Qué?',
    fn ($p) => "***\n\nAfter a rule, {$p} *again*",
    fn ($p) => 'Escaped \\*stars\\* and \\{name\\} and 5 * 3',
    fn ($p) => "A [reference link][ref].\n\n[ref]: https://whisper.money/ref",
    fn ($p) => 'More entities: &hearts; &AMP; &apos; &#+42; &#x2a; &#1; &amp it',
];
$names = [
    'Ana', 'José Ñúñez', "O'Brien & Sons", 'Zoë "Z" <b>bold</b>', 'Ünal *star* _under_', 'Li 李',
    '<script>x</script> *[click](https://evil.test)*', "  Tom\t\n Jerry  ", '   ', '', "a\u{00A0}b", '#hash `tick` ~tilde~',
    "\u{85}Nel\u{85}Line\u{85}", "\u{85}",
];

$cases = [];
foreach (range(1, 160) as $index) {
    $parts = [];
    foreach (range(1, mt_rand(1, 4)) as $_) {
        $parts[] = $pick($blocks)($pick($placeholders));
    }
    $locale = $pick(['es', 'en', 'fr']);
    $attributes = [
        'subject_es' => $pick(['Novedades, {name}', 'Para ti {name}!', 'Sin nombre']),
        'subject_en' => $pick(['News for you, {name}', '{name}, read this', 'No name']),
        'preheader_es' => $maybe(70) ? $pick(['Psst {name}', 'Lo nuevo & <mejor>', '', '0', '{name}']) : null,
        'preheader_en' => $maybe(70) ? $pick(['Psst {name}', 'What\'s new & <better>', '', '0', '{name}']) : null,
        'body_es' => implode("\n\n", $parts),
        'body_en' => implode("\n\n", array_reverse($parts)),
        'sender' => $pick(['hi', 'no_reply', 'victor', 'alvaro', 'gone']),
    ];
    $newsletter = (new Newsletter)->forceFill([...$attributes, 'id' => sprintf('00000000-0000-4000-8000-%012d', $index)]);
    $user = $maybe(80)
        ? (new User)->forceFill(['id' => sprintf('11111111-0000-4000-8000-%012d', $index), 'name' => $pick($names), 'email' => "reader{$index}@example.com"])
        : null;
    $recipient = $user && $maybe(60)
        ? (new NewsletterRecipient)->forceFill(['id' => sprintf('22222222-0000-4000-8000-%012d', $index)])
        : null;

    Mail::mailer('array')->to("reader{$index}@example.com")->send(new NewsletterMail($newsletter, $locale, $user, $recipient));
    $sent = collect(Mail::mailer('array')->getSymfonyTransport()->messages())->last()->getOriginalMessage();
    $headers = $sent->getHeaders();

    $cases[] = [
        'newsletter' => $attributes,
        'locale' => $locale,
        'user' => $user ? ['id' => $user->id, 'name' => $user->name] : null,
        'recipient' => $recipient?->id,
        'from' => $sent->getFrom()[0]->toString(),
        'reply_to' => array_map(fn ($address) => $address->toString(), $sent->getReplyTo()),
        'subject' => $sent->getSubject(),
        'list_unsubscribe' => $headers->get('List-Unsubscribe')?->getBodyAsString(),
        'list_unsubscribe_post' => $headers->get('List-Unsubscribe-Post')?->getBodyAsString(),
        'html' => $sent->getHtmlBody(),
        'text' => $sent->getTextBody(),
    ];
}

echo json_encode($cases, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)."\n";
