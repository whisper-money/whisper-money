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
 * One email per user and step, listing every connection due at that step: a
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
     * Worked out once per run of the job; never set before it is queued.
     *
     * @var Collection<int, BankingConnection>|null
     */
    private ?Collection $dueConnections = null;

    /**
     * @param  list<string>  $connectionIds  The user's connections the command found due at this step.
     * @param  int  $afterDays  The reminder step: one of {@see REMINDER_DAYS}.
     */
    public function __construct(User $user, public array $connectionIds, public int $afterDays)
    {
        parent::__construct($user);
    }

    /**
     * One job per user for the connections in $connections, so the commands
     * hand each user a single email per step however many banks broke.
     *
     * @param  Builder<BankingConnection>  $connections
     * @return list<self>
     */
    public static function perUser(Builder $connections, int $afterDays): array
    {
        $idsByUser = $connections->get(['id', 'user_id'])
            ->groupBy('user_id')
            ->map(fn (Collection $group): array => $group->pluck('id')->all());

        return User::query()
            ->whereKey($idsByUser->keys())
            ->get()
            ->map(fn (User $user): self => new self($user, $idsByUser[$user->id], $afterDays))
            ->values()
            ->all();
    }

    protected function emailType(): DripEmailType
    {
        return DripEmailType::BankReconnect;
    }

    protected function buildMail(): Mailable
    {
        return new BankReconnectEmail($this->user, $this->dueConnections());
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

    /**
     * @return list<string>
     */
    protected function emailIdentifiers(): array
    {
        return $this->dueConnections()
            ->map(fn (BankingConnection $connection): string => self::identifierFor($connection, $this->afterDays))
            ->values()
            ->all();
    }

    protected function shouldSend(): bool
    {
        return $this->dueConnections()->isNotEmpty();
    }

    /**
     * Whether running this job now would send the email, without sending
     * anything. The one-off backfill's `--dry-run` counts with it.
     */
    public function wouldSend(): bool
    {
        return $this->user->canReceiveEmails() && $this->shouldSend();
    }

    /**
     * The connections this email is about, re-checked at send time since the
     * user may have fixed some between the command queueing this and the queue
     * getting to it: still broken, still not replaced by a fresh connection to
     * the same bank, not reminded at this step yet, and through a provider the
     * user's plan lets them reconnect. That last check is the one the in-app
     * banner makes, and it is what limits the email to a running subscription
     * (paid or on trial, not paused): anyone else would land on the paywall,
     * which the email never told them about.
     *
     * @return Collection<int, BankingConnection>
     */
    public function dueConnections(): Collection
    {
        return $this->dueConnections ??= $this->findDueConnections();
    }

    /**
     * @return Collection<int, BankingConnection>
     */
    private function findDueConnections(): Collection
    {
        $connections = BankingConnection::query()
            ->whereKey($this->connectionIds)
            ->where('user_id', $this->user->id)
            ->awaitingReconnectReminder()
            ->orderBy('aspsp_name')
            ->get()
            ->filter(fn (BankingConnection $connection): bool => $this->user->canUseFeature($connection->provider->planFeature()));

        $alreadySent = $this->user->mailLogs()
            ->where('email_type', $this->emailType())
            ->whereIn('email_identifier', $connections->map(
                fn (BankingConnection $connection): string => self::identifierFor($connection, $this->afterDays),
            ))
            ->pluck('email_identifier')
            ->all();

        return $connections
            ->reject(fn (BankingConnection $connection): bool => in_array(self::identifierFor($connection, $this->afterDays), $alreadySent, true))
            ->values();
    }
}
