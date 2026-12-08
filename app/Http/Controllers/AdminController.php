<?php

namespace App\Http\Controllers;

use App\Enums\IntegrationRequestStatus;
use App\Enums\NewsletterStatus;
use App\Http\Requests\RunAdminCommandRequest;
use App\Http\Requests\SendNewsletterRequest;
use App\Models\Newsletter;
use App\Models\User;
use App\Services\Admin\SignupChart;
use App\Support\Admin\AdminIntegrationRequestRow;
use App\Support\Admin\AdminUserRow;
use App\Support\PeriodSelection;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Artisan;
use Inertia\Inertia;
use Inertia\Response;
use Symfony\Component\Console\Output\BufferedOutput;
use Throwable;

class AdminController extends Controller
{
    /**
     * The only commands /admin/commands will run, grouped the way the page lists them.
     * The key is the command line itself, so one that would otherwise post to
     * Discord is pinned here to its console-only form. The value says whether
     * the free-text arguments field may add anything to it: `false` is for the
     * commands whose options can do damage, and for the ones that take none.
     *
     * Keep this to commands that finish in seconds: the request waits for them.
     *
     * @var array<string, array<string, bool>>
     */
    private const COMMANDS = [
        'Diagnostics' => [
            'banking:health' => true,
            'banks:check-logos' => false,
            'stats:daily-report --no-discord' => false,
            'stats:ai-cohort-report --no-discord' => true,
            'stats:mcp-usage' => true,
            'stats:stuck-cohort-report --no-discord' => false,
            'stats:subscription-funnel --no-discord' => true,
        ],
        'Maintenance' => [
            'budgets:generate-periods' => false,
            'resend:sync' => false,
            // No arguments: `--email=` points the reseed at any account it
            // names and force-deletes that account's real data first.
            'demo:reset' => false,
            'email:monthly-summary-preview' => true,
        ],
        'Feature flags' => [
            'feature:enable' => true,
            'feature:disable' => true,
        ],
        'Bank notices' => [
            'banking:notify-connect-failure' => true,
            'banking:notify-outage' => true,
            'banking:notify-users' => true,
        ],
        'Users' => [
            'user:delete' => true,
            'ai:delete-consent' => true,
        ],
    ];

    /**
     * Seconds a run may take, raised for the request and put back afterwards.
     * A backstop, not a graceful one: PHP's timeout is fatal and uncatchable,
     * so an admin who trips it gets a dead request rather than the partial
     * output below. Keeping the curated list to commands that finish in
     * seconds is the real protection.
     */
    private const RUN_TIMEOUT_SECONDS = 60;

    /**
     * The newest sign-ups the page lists; the rest are on /admin/users.
     */
    private const LATEST_USERS = 5;

    /**
     * The most voted pending integration requests the page lists; the rest
     * are on /admin/integration-requests, and the page's count covers them all.
     */
    private const TOP_PENDING_INTEGRATION_REQUESTS = 5;

    /**
     * The days the sign-ups tile counts, compared with the same span before it.
     */
    private const SIGNUP_WINDOW_DAYS = 7;

    /**
     * Every allowed command line, mapped to whether it takes arguments.
     *
     * @return array<string, bool>
     */
    public static function allowedCommands(): array
    {
        return array_merge(...array_values(self::COMMANDS));
    }

    /**
     * Every query sits behind a closure: moving the chart to another period
     * reloads `signupChart` alone, and the rest is then not computed at all.
     */
    public function index(Request $request, SignupChart $signupChart): Response
    {
        return Inertia::render('admin/index', [
            'signupChart' => fn (): array => $signupChart->for(PeriodSelection::fromRequest($request)),
            'latestUsers' => fn (): array => User::query()
                ->latest()
                ->limit(self::LATEST_USERS)
                ->get()
                ->map(AdminUserRow::from(...))
                ->all(),
            'userCount' => fn (): int => User::query()->count(),
            'recentSignups' => fn (): array => $this->recentSignups(),
            'nextNewsletter' => fn (): ?array => $this->nextNewsletter($request),
            'integrationRequests' => fn (): array => $this->pendingIntegrationRequests(),
        ]);
    }

    /**
     * The command runner, with the output of the last run: `run` redirects
     * back here and flashes it.
     */
    public function commands(): Response
    {
        return Inertia::render('admin/commands', [
            'commands' => self::COMMANDS,
            'result' => session('commandResult'),
        ]);
    }

    /**
     * Sign-ups in the last seven days, and in the seven before them.
     *
     * @return array{current: int, previous: int}
     */
    private function recentSignups(): array
    {
        $windowStart = now()->subDays(self::SIGNUP_WINDOW_DAYS);
        $previousStart = now()->subDays(self::SIGNUP_WINDOW_DAYS * 2);

        return [
            'current' => User::query()->where('created_at', '>=', $windowStart)->count(),
            'previous' => User::query()
                ->where('created_at', '>=', $previousStart)
                ->where('created_at', '<', $windowStart)
                ->count(),
        ];
    }

    /**
     * The scheduled newsletter that goes out first, in the admin's language,
     * or null when none is waiting.
     *
     * @return array{id: string, subject: string, scheduled_at: string, timezone: string}|null
     */
    private function nextNewsletter(Request $request): ?array
    {
        $newsletter = Newsletter::query()
            ->where('status', NewsletterStatus::Scheduled)
            ->whereNotNull('scheduled_at')
            ->orderBy('scheduled_at')
            ->first();

        if ($newsletter?->scheduled_at === null) {
            return null;
        }

        return [
            'id' => $newsletter->id,
            'subject' => $newsletter->subjectFor((string) $request->user()?->locale),
            'scheduled_at' => $newsletter->scheduled_at->toIso8601String(),
            'timezone' => SendNewsletterRequest::TIMEZONE,
        ];
    }

    /**
     * The most voted integration requests waiting for review; the rest are
     * on /admin/integration-requests.
     *
     * @return list<array<string, mixed>>
     */
    private function pendingIntegrationRequests(): array
    {
        return AdminIntegrationRequestRow::query()
            ->where('status', IntegrationRequestStatus::Pending)
            ->limit(self::TOP_PENDING_INTEGRATION_REQUESTS)
            ->get()
            ->map(AdminIntegrationRequestRow::from(...))
            ->all();
    }

    public function run(RunAdminCommandRequest $request): RedirectResponse
    {
        // `--no-interaction` on every run: nothing here can answer a prompt, so a
        // command that confirms takes its default instead of waiting on STDIN.
        // It is part of the line that runs, so it is part of the line we echo.
        $command = trim(implode(' ', array_filter([
            $request->validated('command'),
            $request->validated('arguments') ?? '',
            '--no-interaction',
        ])));
        $output = new BufferedOutput;
        $startedAt = microtime(true);

        // set_time_limit() is process-wide, not request-wide, so the budget has
        // to go back where it was: a worker that keeps the process alive (the
        // test runner, Octane) would otherwise inherit this one and die later,
        // somewhere unrelated.
        $previousLimit = (int) ini_get('max_execution_time');
        set_time_limit(self::RUN_TIMEOUT_SECONDS);

        try {
            $exitCode = Artisan::call($command, [], $output);
        } catch (Throwable $e) {
            // A throwing command still printed something up to that point, and
            // the reason it threw is the most useful line of all. Report it as a
            // failed run instead of losing both to a 500 page.
            $exitCode = 1;
            $output->writeln($e->getMessage());
        } finally {
            set_time_limit($previousLimit);
        }

        return back()->with('commandResult', [
            'command' => $command,
            'exit_code' => $exitCode,
            'output' => $output->fetch(),
            'duration_ms' => (int) round((microtime(true) - $startedAt) * 1000),
            'ran_at' => now()->toIso8601String(),
        ]);
    }
}
