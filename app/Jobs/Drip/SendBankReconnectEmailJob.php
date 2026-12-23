<?php

namespace App\Jobs\Drip;

use App\Enums\DripEmailType;
use App\Mail\Drip\BankReconnectEmail;
use App\Models\BankingConnection;
use App\Models\User;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Mail\Mailable;

/**
 * Reminds a user to reconnect the banks that stopped syncing a few days ago.
 * One email per user and run, listing every connection due at any step: a
 * user with several broken banks (four in ten of them, in production) gets
 * one email rather than one per bank.
 */
class SendBankReconnectEmailJob extends SendDripEmailJob
{
    /**
     * Days after a connection broke that the reminder goes out. The sync job
     * already emails the moment it breaks; these are the follow-ups for the
     * users who did not act on that one.
     *
     * @var list<int>
     */
    public const REMINDER_DAYS = [3, 10];

    /**
     * @param  array<string, int>  $stepsByConnection  The user's connections the command found due, each with its step (one of {@see REMINDER_DAYS}).
     */
    public function __construct(User $user, public array $stepsByConnection)
    {
        parent::__construct($user);
    }

    /**
     * One job per user for the connections the queries find, so the commands
     * hand each user a single email per run however many banks broke and at
     * whichever step each one is.
     *
     * @param  array<int, Builder<BankingConnection>>  $connectionsByStep
     * @return list<self>
     */
    public static function perUser(array $connectionsByStep): array
    {
        $stepsByUser = [];

        foreach ($connectionsByStep as $afterDays => $connections) {
            foreach ($connections->get(['id', 'user_id']) as $connection) {
                $stepsByUser[$connection->user_id][$connection->id] = $afterDays;
            }
        }

        return User::query()
            ->whereKey(array_keys($stepsByUser))
            ->get()
            ->map(fn (User $user): self => new self($user, $stepsByUser[$user->id]))
            ->values()
            ->all();
    }

    /**
     * One key per connection, breakage and step: the date it broke tells a
     * second breakage months later (after a reconnect) from the first, so the
     * user is reminded again then, and never twice about the same one.
     */
    public static function identifierFor(BankingConnection $connection, int $afterDays): string
    {
        return implode(':', [$connection->id, $connection->broken_at?->toDateString(), $afterDays.'d']);
    }

    protected function emailType(): DripEmailType
    {
        return DripEmailType::BankReconnect;
    }

    protected function buildMail(): Mailable
    {
        $due = $this->dueConnections();

        return new BankReconnectEmail(
            $this->user,
            $due,
            isFollowUp: $due->contains(fn (BankingConnection $connection): bool => $this->stepOf($connection) > min(self::REMINDER_DAYS)),
        );
    }

    /**
     * @return list<string>
     */
    protected function emailIdentifiers(): array
    {
        return $this->dueConnections()
            ->map(fn (BankingConnection $connection): string => self::identifierFor($connection, $this->stepOf($connection)))
            ->values()
            ->all();
    }

    protected function shouldSend(): bool
    {
        return $this->dueConnections()->isNotEmpty();
    }

    /**
     * Whether running this job now would send the email, without sending
     * anything: the recipient guard and {@see shouldSend()}. The base job's
     * other guards never stop this one (it is neither a nudge nor marketing,
     * and {@see dueConnections()} already leaves out what was sent). The
     * one-off backfill's `--dry-run` counts with it.
     */
    public function wouldSend(): bool
    {
        return $this->user->canReceiveEmails() && $this->shouldSend();
    }

    /**
     * The connections this email is about, worked out afresh on every call,
     * since the user may have fixed some between the command queueing this and
     * the queue getting to it: still broken, still not replaced by a fresh
     * connection to the same bank, not reminded at their step yet, and through
     * a provider the user's plan lets them reconnect. That last check is the
     * one the in-app banner makes, and it is what limits the email to a running
     * subscription (paid or on trial, not paused): anyone else would land on
     * the paywall, which the email never told them about.
     *
     * @return Collection<int, BankingConnection>
     */
    public function dueConnections(): Collection
    {
        $connections = BankingConnection::query()
            ->whereKey(array_keys($this->stepsByConnection))
            ->where('user_id', $this->user->id)
            ->awaitingReconnectReminder()
            ->orderBy('aspsp_name')
            ->get()
            ->filter(fn (BankingConnection $connection): bool => $this->user->canUseFeature($connection->provider->planFeature()));

        $alreadySent = $this->user->mailLogs()
            ->where('email_type', $this->emailType())
            ->whereIn('email_identifier', $connections->map(
                fn (BankingConnection $connection): string => self::identifierFor($connection, $this->stepOf($connection)),
            ))
            ->pluck('email_identifier')
            ->all();

        return $connections
            ->reject(fn (BankingConnection $connection): bool => in_array(self::identifierFor($connection, $this->stepOf($connection)), $alreadySent, true))
            ->values();
    }

    private function stepOf(BankingConnection $connection): int
    {
        return $this->stepsByConnection[$connection->id];
    }
}
