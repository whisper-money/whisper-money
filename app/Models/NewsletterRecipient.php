<?php

namespace App\Models;

use App\Enums\NewsletterRecipientStatus;
use Carbon\CarbonInterface;
use Database\Factories\NewsletterRecipientFactory;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Support\Facades\DB;

/**
 * One reader's copy of a newsletter. The row is created when the newsletter
 * is fanned out, and the unique (newsletter_id, user_id) pair is what keeps a
 * reader from ever getting the same newsletter twice.
 *
 * `ses_message_id` is the id SES gave the message, which its bounce and
 * complaint notifications carry in `mail.messageId`. The tracking columns
 * (`opened_at`, `open_count`, `bounced_at`, `unsubscribed_at`) are filled by
 * the tracking side, not by the send.
 *
 * @property string $id
 * @property string $newsletter_id
 * @property string $user_id
 * @property string $locale
 * @property NewsletterRecipientStatus $status
 * @property string|null $ses_message_id
 * @property CarbonInterface|null $sent_at
 * @property CarbonInterface|null $opened_at
 * @property int $open_count
 * @property CarbonInterface|null $bounced_at
 * @property CarbonInterface|null $unsubscribed_at
 */
class NewsletterRecipient extends Model
{
    /** @use HasFactory<NewsletterRecipientFactory> */
    use HasFactory, HasUuids;

    protected $fillable = [
        'newsletter_id',
        'user_id',
        'locale',
        'status',
        'ses_message_id',
        'sent_at',
        'opened_at',
        'open_count',
        'bounced_at',
        'unsubscribed_at',
    ];

    /** @var array<string, mixed> */
    protected $attributes = [
        'status' => 'queued',
        'open_count' => 0,
    ];

    protected function casts(): array
    {
        return [
            'status' => NewsletterRecipientStatus::class,
            'sent_at' => 'datetime',
            'opened_at' => 'datetime',
            'open_count' => 'integer',
            'bounced_at' => 'datetime',
            'unsubscribed_at' => 'datetime',
        ];
    }

    /**
     * A load of the open pixel: the first sets `opened_at`, every one counts.
     * One UPDATE, which is also the lookup, so an unknown id costs nothing more.
     */
    public static function recordOpen(string $recipientId): void
    {
        static::query()
            ->whereKey($recipientId)
            ->toBase()
            ->update([
                'open_count' => DB::raw('open_count + 1'),
                // A value we format ourselves: the query builder takes no
                // bindings inside an update expression.
                'opened_at' => DB::raw(sprintf("COALESCE(opened_at, '%s')", now()->format('Y-m-d H:i:s'))),
            ]);
    }

    /**
     * SES reported a permanent bounce for this message id. Any email that is
     * not a newsletter copy matches no row, through an indexed lookup.
     */
    public static function recordBounce(string $sesMessageId): void
    {
        static::query()
            ->where('ses_message_id', $sesMessageId)
            ->whereNull('bounced_at')
            ->update(['bounced_at' => now()]);
    }

    /**
     * The reader switched product news off from this copy's link. The row must
     * be theirs, and only the first unsubscribe counts.
     */
    public static function recordUnsubscribe(string $recipientId, string $userId): void
    {
        static::query()
            ->whereKey($recipientId)
            ->where('user_id', $userId)
            ->whereNull('unsubscribed_at')
            ->update(['unsubscribed_at' => now()]);
    }

    /** @return BelongsTo<Newsletter, $this> */
    public function newsletter(): BelongsTo
    {
        return $this->belongsTo(Newsletter::class);
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class)->withTrashed();
    }
}
