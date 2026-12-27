<?php

/*
 * What PHP's `banking:notify-outage`, `banking:notify-connect-failure` and `banking:notify-users`
 * make of random users, for `console_commands/bank_notices.rs`: two to five users (some deleted, some
 * suppressed, in any language) with connections to a few banks sharing names, countries and letter
 * case, in every status, with or without a session, expired or not, out of retries or not, deleted
 * or not. Half the banks only ever failed their authorization. Each scenario runs one to four
 * commands in a row, so the ledger of one is what the next reads: a bank typed as stored, in another
 * case, in part, or wrongly, with random `--country`, `--since`, `--dry-run`, `--force` and
 * `--resend`, and the operator's answer when it asks.
 *
 * Recorded per command: the exit code, the output, the question asked, the mails queued and the
 * ledger. `mails` holds each mail as PHP renders it (subject, reply-to, HTML and text) per language.
 * A literal `<?php` in a notice is left out: libxml turns it into a comment, where Rust shows it as
 * text; neither runs it.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing BCRYPT_ROUNDS=4 DB_DATABASE=<scratch> php rust/tests/fixtures/bank-notices-by-php.php \
 *         > rust/tests/fixtures/bank-notices-by-php.json
 */

use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Enums\DripEmailType;
use App\Enums\SuppressionReason;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\BankConnectFailedEmail;
use App\Mail\BankNoticeEmail;
use App\Mail\BankOutageEmail;
use App\Models\BankingConnection;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use Carbon\Exceptions\InvalidFormatException;
use Illuminate\Console\OutputStyle;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Mail\Mailable;
use Illuminate\Mail\Markdown;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\URL;
use Symfony\Component\Console\Input\ArrayInput;
use Symfony\Component\Console\Output\BufferedOutput;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
Carbon::setTestNow('2026-12-01 10:20:00');
Mail::fake();

/** The notices an operator might write, by base name and locale. The test writes the same files. */
$notices = [
    'fine' => ['en' => "# Heads up about your bank\n\nHi :name, here is the *news*.\n", 'es' => "# Atención con tu banco\n\nHola :name, hay novedades.\n"],
    'english-only' => ['en' => "\n  # Only  English \r\n\r\nHi :name."],
    'no-english' => ['es' => "# Aviso\n\nHola :name."],
    'no-heading' => ['en' => "# Fine\n\nHi.", 'fr' => "Pas de titre.\n\n# Tard"],
    'empty-heading' => ['en' => "# \n\nHi."],
    'regional.v2' => ['en' => '# Regional', 'pt_BR' => '# Regional BR'],
];
$directory = 'storage/framework/testing/bank-notices';
File::deleteDirectory(base_path($directory));
File::ensureDirectoryExists(base_path($directory));
foreach ($notices as $name => $bodies) {
    foreach ($bodies as $locale => $body) {
        File::put(base_path("{$directory}/{$name}.{$locale}.md"), $body);
    }
}
chdir(base_path());

$commands = [
    'banking:notify-outage' => [BankOutageEmail::class, DripEmailType::BankOutage],
    'banking:notify-connect-failure' => [BankConnectFailedEmail::class, DripEmailType::BankConnectFailed],
    'banking:notify-users' => [BankNoticeEmail::class, DripEmailType::BankNotice],
];
$max = SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES;
$statuses = [...BankingConnectionStatus::cases(), ...array_fill(0, 5, BankingConnectionStatus::Active), BankingConnectionStatus::Error, BankingConnectionStatus::Error];

/** Runs a command, answering its question, if it asks one, with `$answer`. */
$run = function (string $command, array $arguments, bool $answer): array {
    $instance = app(Kernel::class)->all()[$command];
    $asked = null;
    $input = new ArrayInput($arguments);
    $output = new BufferedOutput;
    // The question goes to a style that records it, so the output is the command's own lines.
    app()->bind(OutputStyle::class, function ($app, array $parameters) use (&$asked, $answer) {
        return new class($parameters['input'], $parameters['output'], $asked, $answer) extends OutputStyle
        {
            public function __construct($input, $output, private &$asked, private bool $answer)
            {
                parent::__construct($input, $output);
            }

            public function confirm(string $question, bool $default = true): bool
            {
                $this->asked = $question;

                return $this->answer;
            }
        };
    });
    try {
        $exit = $instance->run($input, $output);
    } catch (InvalidFormatException) {
        return ['exit' => 1, 'output' => null, 'asked' => null];
    }

    return ['exit' => $exit, 'output' => $output->fetch(), 'asked' => $asked];
};

$scenarios = [];
foreach (range(1, 260) as $number) {
    DB::beginTransaction();
    foreach (['banking_connections', 'user_mail_logs'] as $table) {
        DB::table($table)->delete();
    }
    $banks = [['Openbank', 'ES'], ['openbank', 'ES'], ['Openbank', 'DE'], ['Banco & Uno', 'ES'], ['Banco Mediolanum', 'IT'], ['Banco Mediolanum', 'ES']];
    $banks = array_map(fn (int $index): array => $banks[$index], (array) array_rand($banks, mt_rand(1, 3)));
    if ($maybe(25)) {
        $banks = $pick([[['Openbank', 'ES'], ['Openbank', 'DE']], [['Banco Mediolanum', 'IT'], ['Banco Mediolanum', 'ES']]]);
    }
    $broken = array_map(fn (): bool => $maybe(50), $banks);

    $users = [];
    foreach (range(1, mt_rand(2, 5)) as $index) {
        $user = User::factory()->onboarded()->create([
            'email' => "notice{$number}-{$pick(['a', 'B', 'c'])}{$index}@example.com", 'locale' => $pick([null, 'en', 'es', 'fr']),
        ]);
        foreach (range(1, $pick([1, 1, 2, 3])) as $ignored) {
            $which = $maybe(60) ? 0 : array_rand($banks);
            [$name, $country] = $banks[$which];
            $failed = $broken[$which] ? $maybe(92) : $maybe(10);
            BankingConnection::factory()->create([
                'user_id' => $user->id, 'space_id' => $user->activeSpace()->id,
                'aspsp_name' => $name, 'aspsp_country' => $country,
                'provider' => $maybe(94) ? BankingProvider::EnableBanking : BankingProvider::Wise,
                'status' => $failed ? BankingConnectionStatus::Pending : $pick($statuses),
                'session_id' => $failed ? ($maybe(97) ? null : 'session') : ($broken[$which] ? null : $pick(['session', 'session', null])),
                'consecutive_sync_failures' => $pick([0, 0, 0, $max - 1, $max]),
                'valid_until' => $pick([null, now()->addDay(), now()->addDay(), now()->addDay(), now(), now()->subDay()]),
                'created_at' => $pick([now()->subDay(), now()->subMonth(), now()->subMonth()->startOfDay(), now()->subYear()]),
                'deleted_at' => $failed || $maybe(10) ? now()->subHour() : null,
            ]);
        }
        $users[] = $user;
    }
    $suppressed = [];
    foreach ($users as $user) {
        if ($maybe(8)) {
            $user->delete();
        } elseif ($maybe(8)) {
            SuppressedEmailAddress::query()->create(['email' => $user->email, 'reason' => SuppressionReason::Bounce, 'suppressed_at' => now()]);
            $suppressed[] = $user->email;
        }
    }
    $userIds = array_column($users, 'id');
    $sql = array_values(array_filter([
        $insert('users', 'id', $userIds),
        $insert('spaces', 'id', array_map(fn (User $user): string => $user->activeSpace()->id, $users)),
        $insert('space_user', 'user_id', $userIds),
        $insert('suppressed_email_addresses', 'email', $suppressed),
        $insert('banking_connections', 'user_id', $userIds),
    ]));

    $steps = [];
    [$name, $country] = $maybe(60) ? $banks[0] : $pick($banks);
    $command = $pick(array_keys($commands));
    foreach (range(1, $pick([1, 2, 3, 4])) as $ignored) {
        if ($maybe(30)) {
            $command = $pick(array_keys($commands));
            [$name, $country] = $pick($banks);
        }
        [$mailable, $type] = $commands[$command];
        $arguments = ['aspsp' => $pick([...array_fill(0, 12, $name), strtoupper($name), substr($name, 0, 5), 'Nowhere', '%'])];
        if ($command === 'banking:notify-users') {
            $arguments['notice'] = $directory.'/'.$pick([...array_fill(0, 8, 'fine'), 'fine.en.md', 'fine.es.md', 'english-only', 'english-only', 'no-english', 'no-heading', 'empty-heading', 'regional.v2', 'regional.v2.pt_BR.md', 'missing']);
        }
        if ($maybe(45)) {
            $arguments['--country'] = $pick([...array_fill(0, 6, $country), strtolower($country), strtolower($country), 'FR', '']);
        }
        if ($command === 'banking:notify-connect-failure' && $maybe(35)) {
            $arguments['--since'] = $pick(['2026-11-01', '2026-11-01 10:20:00', '2026-11-02', 'last month', '-2 days', '2026-11-30T10:20:00+02:00', '', '0', 'not a date', '2027-01-01']);
        }
        foreach (['--dry-run' => 15, '--force' => 60, '--resend' => 25] as $option => $chance) {
            if ($maybe($chance)) {
                $arguments[$option] = true;
            }
        }
        $answer = $maybe(60);
        $before = Mail::queued($mailable)->count();
        $steps[] = [
            'command' => $command, 'arguments' => $arguments, 'answer' => $answer, ...$run($command, $arguments, $answer),
            'mails' => Mail::queued($mailable)->slice($before)->values()->map(fn (Mailable $mail): array => [
                $mail->to[0]['address'], $mail->queue, $mail->bankName ?? $mail->notices,
            ])->all(),
            'ledger' => DB::table('user_mail_logs')->orderBy('user_id')->orderBy('email_type')->orderBy('email_identifier')->get()
                ->map(fn (object $row): string => implode('|', [$row->user_id, $row->email_type, $row->email_identifier, $row->sent_at]))->all(),
        ];
        Carbon::setTestNow(now()->addMinutes(5));
    }
    Carbon::setTestNow('2026-12-01 10:20:00');
    $scenarios[] = ['sql' => $sql, 'steps' => $steps];
    DB::rollBack();
}
File::deleteDirectory(base_path($directory));

config(['app.name' => 'Whisper Money', 'app.url' => 'https://app.test']);
URL::forceRootUrl('https://app.test');
URL::forceScheme('https');
$markdown = app(Markdown::class);
$written = [
    'en' => "\n     # Heads up & <b>more</b>\n\nHi :name, this is **important**.\n\n{{ 40 + 2 }} @if(true) &amp; I <3 it\n\n- one\n- [two](https://example.com/?a=1&b=2)\n\n1. first\n\n> quoted\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n<div>raw <em>html</em></div>\n\nLine one  \nline two\n",
    'es' => (string) file_get_contents(base_path('resources/notices/trade-republic-descriptions.es.md')),
];
$mails = [];
foreach (['en', 'es', 'fr'] as $locale) {
    app()->setLocale($locale);
    $user = new User(['name' => 'Ana <López>', 'email' => 'ana@example.com', 'locale' => $locale]);
    foreach ([
        'outage' => [new BankOutageEmail($user, 'Banco & Uno'), 'mail.bank-outage'],
        'connect_failed' => [new BankConnectFailedEmail($user, 'Banco & Uno'), 'mail.bank-connect-failed'],
        'notice' => [new BankNoticeEmail($user, $written), 'mail.bank-notice'],
    ] as $kind => [$mail, $view]) {
        $data = $mail->content()->with;
        $mails[] = [
            'mail' => $kind, 'locale' => $locale, 'subject' => $mail->envelope()->subject,
            'reply_to' => array_map(fn ($address): array => [$address->address, $address->name], $mail->envelope()->replyTo),
            'html' => (string) $markdown->render($view, $data), 'text' => (string) $markdown->renderText($view, $data),
        ];
    }
}

echo json_encode([
    'directory' => $directory, 'notices' => $notices, 'scenarios' => $scenarios,
    'written' => $written, 'user_name' => 'Ana <López>', 'bank' => 'Banco & Uno', 'mails' => $mails,
], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n";
