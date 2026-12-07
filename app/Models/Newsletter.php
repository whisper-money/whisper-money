<?php

namespace App\Models;

use App\Enums\NewsletterStatus;
use App\Services\Newsletter\NewsletterService;
use Carbon\CarbonInterface;
use Database\Factories\NewsletterFactory;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Mail\Mailables\Address;

/**
 * A bilingual Markdown email written in the admin panel and sent once to
 * every user who still takes "Product news and offers".
 *
 * Each field exists twice, `_es` and `_en`: Spanish readers get the first,
 * everybody else the second (see {@see localeFor()}). The sending side lives
 * in {@see NewsletterService}.
 *
 * @property string $id
 * @property string $subject_es
 * @property string $subject_en
 * @property string|null $preheader_es
 * @property string|null $preheader_en
 * @property string $body_es
 * @property string $body_en
 * @property string $sender
 * @property NewsletterStatus $status
 * @property CarbonInterface|null $scheduled_at
 * @property CarbonInterface|null $sent_at
 */
class Newsletter extends Model
{
    /** @use HasFactory<NewsletterFactory> */
    use HasFactory, HasUuids;

    /** The two languages a newsletter is written in. */
    public const LOCALES = ['es', 'en'];

    protected $fillable = [
        'subject_es',
        'subject_en',
        'preheader_es',
        'preheader_en',
        'body_es',
        'body_en',
        'sender',
    ];

    /** @var array<string, mixed> */
    protected $attributes = [
        'status' => 'draft',
        'sender' => 'hi',
    ];

    protected function casts(): array
    {
        return [
            'status' => NewsletterStatus::class,
            'scheduled_at' => 'datetime',
            'sent_at' => 'datetime',
        ];
    }

    /** @return HasMany<NewsletterRecipient, $this> */
    public function recipients(): HasMany
    {
        return $this->hasMany(NewsletterRecipient::class);
    }

    /**
     * Scheduled newsletters whose time has come.
     *
     * @param  Builder<Newsletter>  $query
     * @return Builder<Newsletter>
     */
    public function scopeDue(Builder $query): Builder
    {
        return $query->where('status', NewsletterStatus::Scheduled)
            ->where('scheduled_at', '<=', now());
    }

    /**
     * The version a reader gets: Spanish for `es`, English for `en`, `fr`,
     * null or anything else, since English is what a non-Spanish reader is
     * likeliest to read.
     */
    public static function localeFor(?string $userLocale): string
    {
        return $userLocale === 'es' ? 'es' : 'en';
    }

    public function subjectFor(string $locale): string
    {
        return $this->localized('subject', $locale);
    }

    public function preheaderFor(string $locale): ?string
    {
        $preheader = $this->localized('preheader', $locale);

        return $preheader === '' ? null : $preheader;
    }

    public function bodyFor(string $locale): string
    {
        return $this->localized('body', $locale);
    }

    /**
     * The keys `sender` may hold, in the order the admin should see them.
     *
     * @return list<string>
     */
    public static function senderKeys(): array
    {
        return array_keys(config('mail.newsletter_senders', []));
    }

    public function fromAddress(): Address
    {
        return self::senderAddress($this->sender);
    }

    /**
     * The sender itself, or the identity its config entry names in
     * `reply_to` (no-reply@ replies to hi@).
     */
    public function replyToAddress(): Address
    {
        $replyTo = config("mail.newsletter_senders.{$this->sender}.reply_to");

        return self::senderAddress(is_string($replyTo) ? $replyTo : $this->sender);
    }

    /**
     * A sender key no longer in the config falls back to the default sender,
     * so an old newsletter still renders rather than throwing in the preview.
     */
    private static function senderAddress(string $key): Address
    {
        $senders = config('mail.newsletter_senders', []);
        $sender = $senders[$key] ?? $senders[config('mail.newsletter_default_sender')];

        return new Address($sender['address'], $sender['name']);
    }

    private function localized(string $field, string $locale): string
    {
        return (string) $this->getAttribute($field.'_'.self::localeFor($locale));
    }
}
