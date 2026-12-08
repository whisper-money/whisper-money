<?php

use App\Enums\IntegrationRequestStatus;
use App\Http\Controllers\AdminController;
use App\Models\IntegrationRequest;
use App\Models\Newsletter;
use App\Models\User;
use Illuminate\Support\Facades\Artisan;
use Illuminate\Support\Facades\DB;
use Symfony\Component\Console\Output\BufferedOutput;

const ADMIN_EMAIL = 'admin@whisper.test';

beforeEach(function () {
    config(['app.admin_email' => ADMIN_EMAIL]);
});

function admin(): User
{
    return User::factory()->create(['email' => ADMIN_EMAIL]);
}

test('guests are sent to the login page', function () {
    $this->get('/admin')->assertRedirect();
});

test('a signed-in user who is not the admin gets a 404, not a 403', function () {
    $this->actingAs(User::factory()->create())
        ->get('/admin')
        ->assertNotFound();
});

test('the admin account gets the page', function () {
    $this->actingAs(admin())
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page->component('admin/index')
            ->missing('commands')
            ->missing('result'));
});

test('the commands page lists the curated commands for the admin', function () {
    $this->actingAs(admin())
        ->get(route('admin.commands.index'))
        ->assertOk()
        ->assertInertia(fn ($page) => $page->component('admin/commands')
            ->where('commands.Diagnostics.banking:health', true)
            ->where('commands.Maintenance.demo:reset', false)
            ->where('result', null));
});

test('the commands page is a 404 for anyone but the admin', function () {
    $this->actingAs(User::factory()->create())
        ->get(route('admin.commands.index'))
        ->assertNotFound();
});

test('every admin page counts the integration requests waiting for review', function (string $route) {
    IntegrationRequest::factory()->count(2)->create(['status' => IntegrationRequestStatus::Pending]);
    IntegrationRequest::factory()->create(['status' => IntegrationRequestStatus::Approved]);

    $this->actingAs(admin())
        ->get(route($route))
        ->assertOk()
        ->assertInertia(fn ($page) => $page->where('pendingIntegrationRequestCount', 2));
})->with([
    'admin.index',
    'admin.commands.index',
    'admin.users.index',
    'admin.integration-requests.index',
    'admin.newsletters.index',
    'admin.newsletters.create',
]);

test('pages outside admin do not count integration requests', function () {
    DB::enableQueryLog();

    $this->actingAs(admin())
        ->get('/settings/appearance')
        ->assertOk()
        ->assertInertia(fn ($page) => $page->missing('pendingIntegrationRequestCount'));

    $queries = collect(DB::getQueryLog())->pluck('query');

    expect($queries->filter(fn (string $query): bool => str_contains($query, 'integration_requests')))->toBeEmpty();
});

test('nobody is an admin while ADMIN_EMAIL is unset', function (?string $adminEmail) {
    config(['app.admin_email' => $adminEmail]);

    // Including a user whose own email is empty: it must not match an empty
    // config and let the gate open for everyone.
    $user = User::factory()->create();
    $user->forceFill(['email' => ''])->save();

    expect($user->isAdmin())->toBeFalse();

    $this->actingAs($user)->get('/admin')->assertNotFound();
})->with([null, '']);

test('ADMIN_EMAIL can list several admins, comma-separated', function () {
    config(['app.admin_email' => ' first@whisper.test , Second@Whisper.test,,']);

    $first = User::factory()->create(['email' => 'first@whisper.test']);
    $second = User::factory()->create(['email' => 'second@whisper.test']);
    $other = User::factory()->create(['email' => 'other@whisper.test']);

    expect($first->isAdmin())->toBeTrue()
        ->and($second->isAdmin())->toBeTrue()
        ->and($other->isAdmin())->toBeFalse()
        ->and(User::adminEmails())->toBe(['first@whisper.test', 'second@whisper.test']);

    $this->actingAs($second)->get('/admin')->assertOk();
    $this->actingAs($other)->get('/admin')->assertNotFound();
});

test('the page lists the five newest users and how many there are', function () {
    $admin = admin();
    $newest = User::factory()->create(['created_at' => now()->addMinute()]);
    User::factory()->count(12)->create(['created_at' => now()->subDay()]);

    $this->actingAs($admin)
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->has('latestUsers', 5)
            ->where('latestUsers.0.id', $newest->id)
            ->where('userCount', 14)
            ->missing('users')
        );
});

test('the page counts sign-ups in the last seven days against the seven before', function () {
    $this->travelTo('2026-11-27 12:00:00');
    $admin = admin();
    User::factory()->count(3)->create(['created_at' => '2026-11-24 09:00:00']);
    User::factory()->create(['created_at' => '2026-11-20 12:00:01']);
    User::factory()->count(2)->create(['created_at' => '2026-11-15 09:00:00']);
    // Exactly fourteen days ago is still the previous week; before that, neither.
    User::factory()->create(['created_at' => '2026-11-13 12:00:00']);
    User::factory()->create(['created_at' => '2026-11-01 09:00:00']);

    $this->actingAs($admin)
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            // The admin signed up just now: one of the five this week.
            ->where('recentSignups.current', 5)
            ->where('recentSignups.previous', 3)
            ->where('userCount', 9)
        );
});

test('the page shows the scheduled newsletter that goes out first, in the admin\'s language', function () {
    $this->travelTo('2026-11-27 12:00:00');
    Newsletter::factory()->scheduled(now()->addDays(5))->create(['subject_es' => 'Más tarde', 'subject_en' => 'Later']);
    $first = Newsletter::factory()->scheduled(now()->addDays(2))->create(['subject_es' => 'Pronto', 'subject_en' => 'Soon']);
    Newsletter::factory()->create(['subject_en' => 'A draft']);
    Newsletter::factory()->sent()->create(['subject_en' => 'Already out']);

    $admin = admin();
    $admin->forceFill(['locale' => 'es'])->save();

    $this->actingAs($admin)
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('nextNewsletter.id', $first->id)
            ->where('nextNewsletter.subject', 'Pronto')
            ->where('nextNewsletter.scheduled_at', '2026-11-29T12:00:00+00:00')
            ->where('nextNewsletter.timezone', 'Europe/Madrid')
        );
});

test('the next newsletter is null when none is scheduled', function () {
    Newsletter::factory()->create();
    Newsletter::factory()->sent()->create();

    $this->actingAs(admin())
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page->where('nextNewsletter', null));
});

test('the page opens the chart on the month in progress', function () {
    $this->travelTo('2026-11-27 12:00:00');
    $admin = admin();
    User::factory()->count(2)->create(['created_at' => '2026-11-20 09:00:00']);

    $this->actingAs($admin)
        ->get('/admin')
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('signupChart.period_type', 'month')
            ->where('signupChart.period', '2026-11')
            ->has('signupChart.points', 30)
            ->where('signupChart.points.19.start', '2026-11-20')
            ->where('signupChart.points.19.signups', 2)
            // The admin's own request is today's activity.
            ->where('signupChart.points.26.signups', 1)
            ->where('signupChart.points.26.active_users', 1)
            ->where('signupChart.points.27.signups', null)
        );
});

test('the chart follows the period in the query, and drops one that does not parse', function (array $query, string $type, string $period) {
    $this->travelTo('2026-11-27 12:00:00');

    $this->actingAs(admin())
        ->get('/admin?'.http_build_query($query))
        ->assertOk()
        ->assertInertia(fn ($page) => $page
            ->where('signupChart.period_type', $type)
            ->where('signupChart.period', $period)
        );
})->with([
    'a past month' => [['period_type' => 'month', 'period' => '2026-03'], 'month', '2026-03'],
    'a quarter' => [['period_type' => 'quarter', 'period' => '2026-Q2'], 'quarter', '2026-Q2'],
    'a year' => [['period_type' => 'year', 'period' => '2025'], 'year', '2025'],
    'a month that does not exist' => [['period_type' => 'month', 'period' => '2026-13'], 'month', '2026-11'],
    'a period of the wrong type' => [['period_type' => 'quarter', 'period' => '2026-03'], 'quarter', '2026-Q4'],
    'an unknown period type' => [['period_type' => 'week', 'period' => '2026-03'], 'month', '2026-03'],
]);

test('a partial reload of the chart computes nothing else', function () {
    $admin = admin();
    DB::enableQueryLog();

    $this->actingAs($admin)
        ->get('/admin?period_type=year&period=2025', [
            'X-Inertia' => 'true',
            'X-Inertia-Partial-Component' => 'admin/index',
            'X-Inertia-Partial-Data' => 'signupChart',
        ])
        ->assertOk()
        ->assertJsonPath('props.signupChart.period', '2025')
        ->assertJsonMissingPath('props.latestUsers')
        ->assertJsonMissingPath('props.recentSignups')
        ->assertJsonMissingPath('props.nextNewsletter')
        ->assertJsonMissingPath('props.integrationRequests');

    $queries = collect(DB::getQueryLog())->pluck('query');

    expect($queries->filter(fn (string $query): bool => str_contains($query, 'integration_requests')))->toBeEmpty()
        ->and($queries->filter(fn (string $query): bool => str_contains($query, 'newsletters')))->toBeEmpty();
});

test('a command that is not on the curated list is rejected', function () {
    Artisan::partialMock()->shouldNotReceive('call');

    $this->actingAs(admin())
        ->post('/admin/run', ['command' => 'migrate:fresh'])
        ->assertInvalid('command');
});

test('arguments cannot smuggle in a second command', function () {
    Artisan::partialMock()->shouldNotReceive('call');

    $this->actingAs(admin())
        ->post('/admin/run', [
            'command' => 'banking:health',
            'arguments' => '; rm -rf $(pwd)',
        ])
        ->assertInvalid('arguments');
});

test('the arguments the curated commands actually need are accepted', function (string $command, string $arguments) {
    Artisan::partialMock()
        ->shouldReceive('call')
        ->once()
        ->with("{$command} {$arguments} --no-interaction", [], Mockery::type(BufferedOutput::class))
        ->andReturn(0);

    $this->actingAs(admin())
        ->post('/admin/run', ['command' => $command, 'arguments' => $arguments])
        ->assertValid();
})->with([
    // A bank name is two words and needs its quotes.
    ['banking:notify-outage', '"Banco Mediolanum" --country=ES --force'],
    ['banking:notify-users', '"Trade Republic" resources/notices/my-notice --dry-run'],
    // A feature is a class name and needs its backslashes; a rollout is a percentage.
    ['feature:enable', 'App\\Features\\SampleRolloutFeature 25%'],
    ['user:delete', 'someone@whisper.money'],
    // The admin page always runs with --no-interaction, so deleting a user needs --force.
    ['user:delete', 'someone@whisper.money --force'],
    ['stats:mcp-usage', '--days=7 --top=5'],
]);

test('a command that takes no arguments refuses them, so demo:reset cannot be aimed at a real account', function () {
    Artisan::partialMock()->shouldNotReceive('call');

    $this->actingAs(admin())
        ->post('/admin/run', [
            'command' => 'demo:reset',
            'arguments' => '--email=victim@whisper.test',
        ])
        ->assertInvalid('arguments');
});

test('a command that takes no arguments still runs when none are given', function () {
    Artisan::partialMock()
        ->shouldReceive('call')
        ->once()
        ->with('demo:reset --no-interaction', [], Mockery::type(BufferedOutput::class))
        ->andReturn(0);

    $this->actingAs(admin())
        ->post('/admin/run', ['command' => 'demo:reset', 'arguments' => ''])
        ->assertValid()
        ->assertRedirect();
});

test('an allowed command runs and its output and exit code come back', function () {
    Artisan::partialMock()
        ->shouldReceive('call')
        ->once()
        ->with('banking:health --history-days=3 --no-interaction', [], Mockery::type(BufferedOutput::class))
        ->andReturnUsing(function (string $command, array $parameters, BufferedOutput $output): int {
            $output->writeln('Every bank is fine.');

            return 0;
        });

    $this->actingAs(admin())
        ->post('/admin/run', [
            'command' => 'banking:health',
            'arguments' => '--history-days=3',
        ])
        ->assertRedirect()
        ->assertSessionHas('commandResult', fn (array $result) => $result['command'] === 'banking:health --history-days=3 --no-interaction'
            && $result['exit_code'] === 0
            && str_contains($result['output'], 'Every bank is fine.'));
});

test('a command that throws is reported as a failed run, keeping what it printed', function () {
    Artisan::partialMock()
        ->shouldReceive('call')
        ->once()
        ->andReturnUsing(function (string $command, array $parameters, BufferedOutput $output): int {
            $output->writeln('Halfway through…');

            throw new RuntimeException('The provider timed out');
        });

    $this->actingAs(admin())
        ->post('/admin/run', ['command' => 'resend:sync'])
        ->assertRedirect()
        ->assertSessionHas('commandResult', fn (array $result) => $result['exit_code'] === 1
            && str_contains($result['output'], 'Halfway through…')
            && str_contains($result['output'], 'The provider timed out'));
});

test('a run from the commands page goes back to it', function () {
    Artisan::partialMock()->shouldReceive('call')->once()->andReturn(0);

    $this->actingAs(admin())
        ->from(route('admin.commands.index'))
        ->post('/admin/run', ['command' => 'resend:sync'])
        ->assertRedirect(route('admin.commands.index'));
});

test('the result of a run is handed back to the commands page', function () {
    $this->actingAs(admin())
        ->withSession(['commandResult' => ['command' => 'resend:sync', 'exit_code' => 0, 'output' => 'Done.', 'duration_ms' => 12, 'ran_at' => now()->toIso8601String()]])
        ->get(route('admin.commands.index'))
        ->assertInertia(fn ($page) => $page->component('admin/commands')
            ->where('result.output', 'Done.'));
});

test('a run leaves the process execution limit where it found it', function () {
    // set_time_limit() is process-wide. Left raised, it follows the worker into
    // whatever test runs next and kills it there, which is how CI found this.
    $before = ini_get('max_execution_time');

    Artisan::partialMock()->shouldReceive('call')->once()->andReturn(0);

    $this->actingAs(admin())->post('/admin/run', ['command' => 'resend:sync']);

    expect(ini_get('max_execution_time'))->toBe($before);
});

test('every curated command exists in the artisan registry', function () {
    $registered = array_keys(Artisan::all());

    foreach (array_keys(AdminController::allowedCommands()) as $line) {
        expect($registered)->toContain(explode(' ', $line)[0]);
    }
});

test('a non-admin cannot run a command either', function () {
    Artisan::partialMock()->shouldNotReceive('call');

    $this->actingAs(User::factory()->create())
        ->post('/admin/run', ['command' => 'resend:sync'])
        ->assertNotFound();
});
