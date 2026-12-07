<?php

namespace App\Models;

use App\Enums\NewsletterRecipientStatus;
use Carbon\CarbonInterface;
use Database\Factories\NewsletterRecipientFactory;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;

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
