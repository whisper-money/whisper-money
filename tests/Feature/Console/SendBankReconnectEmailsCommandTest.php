<?php

use App\Enums\BankingConnectionStatus;
use App\Enums\DripEmailType;
use App\Jobs\Drip\SendBankReconnectEmailJob;
use App\Jobs\SyncBankingConnectionJob;
use App\Mail\Drip\BankReconnectEmail;
use App\Models\BankingConnection;
use App\Models\User;
use App\Models\UserMailLog;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Support\Facades\Bus;
use Illuminate\Support\Facades\Mail;

beforeEach(fn () => $this->freezeTime());

/**
 * An expired Enable Banking connection that broke $daysAgo days ago.
 *
 * @param  array<string, mixed>  $attributes
 */
function brokenConnection(int $daysAgo = 3, array $attributes = []): BankingConnection
{
    return BankingConnection::factory()->expired()->create([
        'broken_at' => now()->subDays($daysAgo),
        ...$attributes,
    ]);
}

describe('broken_at', function () {
    it('is stamped when the connection stops working and kept while it stays broken', function () {
        $connection = BankingConnection::factory()->create();
        expect($connection->broken_at)->toBeNull();

        $connection->update(['status' => BankingConnectionStatus::Expired]);
        expect($connection->broken_at?->toDateTimeString())->toBe(now()->toDateTimeString());

        $this->travel(2)->days();
        $connection->update(['status' => BankingConnectionStatus::Error]);
        expect($connection->broken_at?->toDateTimeString())->toBe(now()->subDays(2)->toDateTimeString());
    });

    it('survives a reconnect the user started and abandoned at the bank', function () {
        $connection = brokenConnection(daysAgo: 5);

        $connection->update(['status' => BankingConnectionStatus::Pending]);
        $connection->update(['status' => BankingConnectionStatus::Expired]);

        expect($connection->broken_at->toDateString())->toBe(now()->subDays(5)->toDateString());
    });

    it('is cleared once the connection works again', function () {
        $connection = brokenConnection();

        $connection->update(['status' => BankingConnectionStatus::Active]);

        expect($connection->broken_at)->toBeNull();
    });
});

describe('email:bank-reconnect', function () {
    it('queues the reminder for each step once its day has come', function (int $daysAgo, int $step) {
        Bus::fake();

        $connection = brokenConnection($daysAgo);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertDispatched(
            SendBankReconnectEmailJob::class,
            fn (SendBankReconnectEmailJob $job): bool => $job->stepsByConnection === [$connection->id => $step]
                && $job->user->is($connection->user),
        );
    })->with([
        'three days in' => [3, 3],
        'a missed run, still inside the first window' => [9, 3],
        'ten days in' => [10, 10],
        'a missed run, still inside the second window' => [16, 10],
    ]);

    it('sends nothing before the first step or after the last window', function (int $daysAgo) {
        Bus::fake();

        brokenConnection($daysAgo);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    })->with([2, 17, 60]);

    it('keeps reminding about a connection whose reconnect was left at the bank', function () {
        Bus::fake();

        $connection = brokenConnection(daysAgo: 3);
        $connection->update(['status' => BankingConnectionStatus::Pending]);
        $this->travel(BankingConnection::ABANDONED_RECONNECT_GRACE_MINUTES)->minutes();

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertDispatched(
            SendBankReconnectEmailJob::class,
            fn (SendBankReconnectEmailJob $job): bool => $job->stepsByConnection === [$connection->id => 3],
        );
    });

    it('leaves alone an errored connection the scheduled sync is still retrying', function () {
        Bus::fake();

        BankingConnection::factory()->error()->create(['broken_at' => now()->subDays(3)]);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    });

    it('reminds about an errored connection that ran out of retries', function () {
        Bus::fake();

        BankingConnection::factory()->error()->create([
            'broken_at' => now()->subDays(3),
            'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES,
        ]);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertDispatchedTimes(SendBankReconnectEmailJob::class, 1);
    });

    it('leaves alone a bank the user already connected afresh', function () {
        Bus::fake();

        $connection = brokenConnection();
        BankingConnection::factory()->create([
            'user_id' => $connection->user_id,
            'aspsp_name' => $connection->aspsp_name,
        ]);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    });

    it('still reminds when the active connection is to a different bank', function () {
        Bus::fake();

        $connection = brokenConnection();
        BankingConnection::factory()->create([
            'user_id' => $connection->user_id,
            'aspsp_name' => 'Another Bank',
        ]);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertDispatchedTimes(SendBankReconnectEmailJob::class, 1);
    });

    it('leaves the shared demo account out of it', function () {
        Bus::fake();

        brokenConnection(attributes: [
            'user_id' => User::factory()->create(['email' => config('app.demo.email')])->id,
        ]);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    });

    it('does nothing when drip emails are disabled', function () {
        config(['mail.drip_emails_enabled' => false]);
        Bus::fake();

        brokenConnection();

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    });

    it('sends each step once however many days the command runs', function () {
        Mail::fake();

        $connection = brokenConnection(daysAgo: 3);

        foreach (range(1, 15) as $day) {
            $this->artisan('email:bank-reconnect')->assertSuccessful();
            $this->travel(1)->days();
        }

        Mail::assertQueuedCount(2);
        expect(UserMailLog::where('user_id', $connection->user_id)->pluck('email_identifier')->sort()->values()->all())
            ->toBe([
                $connection->id.':'.$connection->broken_at->toDateString().':10d',
                $connection->id.':'.$connection->broken_at->toDateString().':3d',
            ]);
    });
});

describe('SendBankReconnectEmailJob', function () {
    it('bundles every bank of a user due at the same step into one email', function () {
        Mail::fake();

        $first = brokenConnection(attributes: ['aspsp_name' => 'BBVA']);
        $second = brokenConnection(attributes: ['user_id' => $first->user_id, 'aspsp_name' => 'ING']);
        brokenConnection();

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Mail::assertQueuedCount(2);
        Mail::assertQueued(
            BankReconnectEmail::class,
            fn (BankReconnectEmail $mail): bool => $mail->user->is($first->user)
                && $mail->bankingConnections->modelKeys() === [$first->id, $second->id],
        );
        expect(UserMailLog::where('user_id', $first->user_id)->count())->toBe(2);
    });

    it('sends one email covering banks at different steps, worded as a follow-up', function () {
        Mail::fake();

        $recent = brokenConnection(daysAgo: 3, attributes: ['aspsp_name' => 'BBVA']);
        $older = brokenConnection(daysAgo: 10, attributes: ['user_id' => $recent->user_id, 'aspsp_name' => 'ING']);

        $this->artisan('email:bank-reconnect')->assertSuccessful();

        Mail::assertQueuedCount(1);
        Mail::assertQueued(
            BankReconnectEmail::class,
            fn (BankReconnectEmail $mail): bool => $mail->isFollowUp
                && $mail->bankingConnections->modelKeys() === [$recent->id, $older->id],
        );
        expect(UserMailLog::where('user_id', $recent->user_id)->pluck('email_identifier')->sort()->values()->all())->toBe([
            SendBankReconnectEmailJob::identifierFor($recent, 3),
            SendBankReconnectEmailJob::identifierFor($older, 10),
        ]);
    });

    it('leaves out a bank already reminded at this step and sends about the rest', function () {
        Mail::fake();

        $reminded = brokenConnection(attributes: ['aspsp_name' => 'BBVA']);
        $new = brokenConnection(attributes: ['user_id' => $reminded->user_id, 'aspsp_name' => 'ING']);
        (new SendBankReconnectEmailJob($reminded->user, [$reminded->id => 3]))->handle();

        (new SendBankReconnectEmailJob($reminded->user, [$reminded->id => 3, $new->id => 3]))->handle();

        Mail::assertQueuedCount(2);
        Mail::assertQueued(
            BankReconnectEmail::class,
            fn (BankReconnectEmail $mail): bool => $mail->bankingConnections->modelKeys() === [$new->id],
        );
    });

    it('sends the email and logs it keyed on the connection, the breakage and the step', function () {
        Mail::fake();

        $connection = brokenConnection();

        (new SendBankReconnectEmailJob($connection->user, [$connection->id => 3]))->handle();

        Mail::assertQueued(BankReconnectEmail::class);

        $log = UserMailLog::where('user_id', $connection->user_id)->sole();
        expect($log->email_type)->toBe(DripEmailType::BankReconnect)
            ->and($log->email_identifier)->toBe($connection->id.':'.$connection->broken_at->toDateString().':3d');
    });

    it('reminds again when the connection breaks a second time', function () {
        Mail::fake();

        $connection = brokenConnection();
        (new SendBankReconnectEmailJob($connection->user, [$connection->id => 3]))->handle();

        $connection->update(['status' => BankingConnectionStatus::Active, 'valid_until' => now()->addDays(90)]);
        $this->travel(100)->days();
        $connection->update(['status' => BankingConnectionStatus::Expired, 'valid_until' => now()]);
        $this->travel(3)->days();

        (new SendBankReconnectEmailJob($connection->user, [$connection->id => 3]))->handle();

        Mail::assertQueuedCount(2);
    });

    it('does not send once the user has reconnected', function () {
        Mail::fake();

        $connection = brokenConnection();
        $connection->update(['status' => BankingConnectionStatus::Active, 'valid_until' => now()->addDays(90)]);

        (new SendBankReconnectEmailJob($connection->user, [$connection->id => 3]))->handle();

        Mail::assertNothingQueued();
    });

    it('does not send once the user has disconnected the bank', function () {
        Mail::fake();

        $connection = brokenConnection();
        $connection->delete();

        (new SendBankReconnectEmailJob($connection->user, [$connection->id => 3]))->handle();

        Mail::assertNothingQueued();
    });

    it('only reaches users whose plan lets them reconnect', function (?string $stripeStatus, bool $sends) {
        config(['subscriptions.enabled' => true]);
        Mail::fake();

        $factory = User::factory();
        $user = ($stripeStatus === null ? $factory : $factory->subscribed($stripeStatus))->create();
        $connection = brokenConnection(attributes: ['user_id' => $user->id]);

        (new SendBankReconnectEmailJob($user, [$connection->id => 3]))->handle();

        $sends ? Mail::assertQueuedCount(1) : Mail::assertNothingQueued();
    })->with([
        'paying' => ['active', true],
        'on trial' => ['trialing', true],
        'free plan' => [null, false],
    ]);
});

describe('BankReconnectEmail', function () {
    it('links an Enable Banking connection straight to its reconnect flow', function () {
        $connection = brokenConnection();

        $html = (new BankReconnectEmail($connection->user, new Collection([$connection])))->render();

        expect($html)->toContain(route('open-banking.reconnect', $connection).'?utm_source=drip')
            ->and($html)->toContain('utm_campaign=bank-reconnect');
    });

    it('links an API-key provider to the connections page, where its credentials are updated', function () {
        $connection = BankingConnection::factory()->indexaCapital()->create([
            'status' => BankingConnectionStatus::Error,
            'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES,
        ]);

        $html = (new BankReconnectEmail($connection->user, new Collection([$connection])))->render();

        expect($html)->toContain(route('settings.connections.index').'?utm_source=drip')
            ->and($html)->not->toContain('/reconnect');
    });

    it('says the bank is still not syncing in the follow-up', function () {
        $connection = brokenConnection(attributes: ['aspsp_name' => 'BBVA']);

        $mail = new BankReconnectEmail($connection->user, new Collection([$connection]), isFollowUp: true);

        expect($mail->envelope()->subject)->toBe('BBVA is still not syncing')
            ->and($mail->render())->toContain('BBVA is still not syncing');
    });

    it('names every bank and gives each its own button when several broke', function () {
        $bank = brokenConnection(attributes: ['aspsp_name' => 'BBVA']);
        $broker = BankingConnection::factory()->indexaCapital()->create([
            'user_id' => $bank->user_id,
            'status' => BankingConnectionStatus::Error,
            'consecutive_sync_failures' => SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES,
        ]);

        $mail = new BankReconnectEmail($bank->user, new Collection([$bank, $broker]));
        $html = $mail->render();

        expect($mail->envelope()->subject)->toBe('Your banks have stopped syncing')
            ->and($html)->toContain('Reconnect BBVA')
            ->and($html)->toContain('Review Indexa Capital');
    });

    it('is written in the reader language', function () {
        $user = User::factory()->create(['locale' => 'es']);
        $connection = brokenConnection(attributes: ['user_id' => $user->id, 'aspsp_name' => 'BBVA']);

        app()->setLocale('es');
        $mail = new BankReconnectEmail($user, new Collection([$connection]));

        expect($mail->envelope()->subject)->toBe('BBVA ha dejado de sincronizarse')
            ->and($mail->render())->toContain('Reconectar BBVA');
    });
});

describe('email:bank-reconnect-backfill', function () {
    it('counts without sending on a dry run', function () {
        Bus::fake();

        brokenConnection(30);
        brokenConnection(45);
        brokenConnection(5);

        $this->artisan('email:bank-reconnect-backfill', ['--dry-run' => true])
            ->expectsOutputToContain('Broken for more than 10 days and not reconnected: 2 connection(s).')
            ->expectsOutputToContain('Would queue 2 email(s) covering 2 connection(s). Dry run: nothing was sent.')
            ->assertSuccessful();

        Bus::assertNotDispatched(SendBankReconnectEmailJob::class);
    });

    it('sends the last step to connections broken for longer than it, once', function () {
        Mail::fake();

        $old = brokenConnection(30);
        brokenConnection(5);

        $this->artisan('email:bank-reconnect-backfill')
            ->expectsOutputToContain('Queued 1 email(s) covering 1 connection(s).')
            ->assertSuccessful();
        $this->artisan('email:bank-reconnect-backfill')
            ->expectsOutputToContain('Queued 0 email(s) covering 0 connection(s).')
            ->assertSuccessful();

        Mail::assertQueuedCount(1);
        expect(UserMailLog::sole()->email_identifier)->toBe($old->id.':'.$old->broken_at->toDateString().':10d');
    });

    it('skips a connection the daily run already reminded at the last step', function () {
        Mail::fake();

        brokenConnection(12);
        $this->artisan('email:bank-reconnect')->assertSuccessful();

        $this->artisan('email:bank-reconnect-backfill')
            ->expectsOutputToContain('Queued 0 email(s) covering 0 connection(s).')
            ->assertSuccessful();

        Mail::assertQueuedCount(1);
    });
});

it('is part of email:test', function () {
    Mail::fake();

    $this->artisan('email:test', ['email' => 'bank-reconnect-test@example.com'])->assertSuccessful();

    Mail::assertSent(BankReconnectEmail::class, 2);
});

it('backfills broken_at for the connections that were already broken when it shipped', function () {
    $expired = BankingConnection::factory()->expired()->create(['valid_until' => now()->subDays(20)]);
    $sessionExpired = BankingConnection::factory()->expired()->create(['valid_until' => now()->addDays(30)]);
    $errored = BankingConnection::factory()->error()->create(['last_synced_at' => now()->subDays(15)]);
    $healthy = BankingConnection::factory()->create();
    BankingConnection::query()->update(['broken_at' => null, 'updated_at' => now()->subDays(2)]);

    $migration = require database_path('migrations/2026_12_09_092528_add_broken_at_to_banking_connections_table.php');
    (fn () => $this->backfillBrokenAt())->call($migration);

    expect($expired->fresh()->broken_at->toDateString())->toBe(now()->subDays(20)->toDateString())
        ->and($sessionExpired->fresh()->broken_at->toDateString())->toBe(now()->subDays(2)->toDateString())
        ->and($errored->fresh()->broken_at->toDateString())->toBe(now()->subDays(15)->toDateString())
        ->and($healthy->fresh()->broken_at)->toBeNull();
});
