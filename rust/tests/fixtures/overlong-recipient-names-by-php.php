<?php

/*
 * Whether `DropOverlongRecipientNames` keeps the name of random recipients, most of them a few
 * characters away from the longest address SES takes, for `recipient_names_are_dropped_as_php_drops_them`
 * in `rust/tests/mail.rs`. Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/overlong-recipient-names-by-php.php > rust/tests/fixtures/overlong-recipient-names-by-php.json
 */

use App\Listeners\DropOverlongRecipientNames;
use Illuminate\Mail\Events\MessageSending;
use Symfony\Component\Mime\Address;
use Symfony\Component\Mime\Email;

require __DIR__.'/../../../vendor/autoload.php';

mt_srand(20261223);
$pick = fn (array $from) => $from[mt_rand(0, count($from) - 1)];

$words = [
    'latin' => ['José', 'Núñez', 'de', 'la', 'Peña', 'Zoë', 'María', 'Ana', 'O\'Brien', 'Smith-Jones'],
    'arabic' => ['عبد', 'الرحمن', 'محمد', 'بن', 'Ali'],
    'cjk' => ['李小龍', '東京', 'タロウ', 'Li', '😀'],
    'ascii' => ['Taylor', 'Jo', 'aaaaaaaa', 'B.', 'McDonald'],
    'specials' => ['Zoë', '"Z"', '(QA)', 'back\\slash', 'a,b', 'x@y', 'é=ñ?', '[ops];', 'Under_score'],
];

$kept = function (Address $address): bool {
    $message = (new Email)->to($address);
    (new DropOverlongRecipientNames)->handle(new MessageSending($message));

    return $message->getTo()[0]->getName() !== '';
};

$cases = [];

foreach (range(1, 60) as $index) {
    $alphabet = $words[$pick(array_keys($words))];
    $email = str_repeat('m', mt_rand(1, 40)).'@example.com';

    // Grows a name until PHP drops it, and records it on both sides of the limit.
    $name = $pick($alphabet);
    while ($kept(new Address($email, $name))) {
        $before = $name;
        $name .= $pick([' ', ' ', ' ', '  ', '']).$pick($alphabet);
    }
    $tail = mb_substr($name, mb_strlen($before));
    foreach (range(0, mb_strlen($tail)) as $length) {
        $candidate = $before.mb_substr($tail, 0, $length);
        $cases[] = ['name' => $candidate, 'email' => $email, 'kept' => $kept(new Address($email, $candidate))];
    }
}

echo json_encode($cases, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR), "\n";
