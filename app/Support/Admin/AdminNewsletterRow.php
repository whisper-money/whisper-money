<?php

namespace App\Support\Admin;

use App\Enums\NewsletterRecipientStatus;
use App\Models\Newsletter;
use Illuminate\Database\Eloquent\Builder;

/**
 * A newsletter as the admin pages show it: its content, where it is in its
 * life, and, once out, a short count of how it did.
 */
class AdminNewsletterRow
{
    /**
     * Newsletters with their recipient, sent and opened counts, newest first.
     * The counts are subqueries of the one list query, not a query per row.
     *
     * @return Builder<Newsletter>
     */
    public static function query(): Builder
    {
        return Newsletter::query()
            ->withCount([
                'recipients',
                'recipients as sent_count' => fn (Builder $recipients) => $recipients->where('status', NewsletterRecipientStatus::Sent),
                'recipients as opened_count' => fn (Builder $recipients) => $recipients->whereNotNull('opened_at'),
            ])
            ->latest();
    }

    /**
     * @return array{id: string, subject_es: string, subject_en: string, sender: string, sender_label: string, status: string, scheduled_at: ?string, sent_at: ?string, created_at: ?string, recipients_count: int, sent_count: int, opened_count: int}
     */
    public static function from(Newsletter $newsletter): array
    {
        return [
            ...self::essentials($newsletter),
            'created_at' => $newsletter->created_at?->toIso8601String(),
            // Aliased withCount columns, which the model's properties don't name.
            'recipients_count' => (int) $newsletter->getAttribute('recipients_count'),
            'sent_count' => (int) $newsletter->getAttribute('sent_count'),
            'opened_count' => (int) $newsletter->getAttribute('opened_count'),
        ];
    }

    /**
     * The newsletter with every field the editor and the read-only page show.
     *
     * @return array{id: string, subject_es: string, subject_en: string, sender: string, sender_label: string, status: string, scheduled_at: ?string, sent_at: ?string, preheader_es: ?string, preheader_en: ?string, body_es: string, body_en: string}
     */
    public static function detail(Newsletter $newsletter): array
    {
        return [
            ...self::essentials($newsletter),
            'preheader_es' => $newsletter->preheader_es,
            'preheader_en' => $newsletter->preheader_en,
            'body_es' => $newsletter->body_es,
            'body_en' => $newsletter->body_en,
        ];
    }

    /**
     * @return array{id: string, subject_es: string, subject_en: string, sender: string, sender_label: string, status: string, scheduled_at: ?string, sent_at: ?string}
     */
    private static function essentials(Newsletter $newsletter): array
    {
        return [
            'id' => $newsletter->id,
            'subject_es' => $newsletter->subject_es,
            'subject_en' => $newsletter->subject_en,
            'sender' => $newsletter->sender,
            'sender_label' => self::senderLabel($newsletter),
            'status' => $newsletter->status->value,
            'scheduled_at' => $newsletter->scheduled_at?->toIso8601String(),
            'sent_at' => $newsletter->sent_at?->toIso8601String(),
        ];
    }

    /**
     * Every sender the editor offers, in config order, as `Name <address>`.
     *
     * @return list<array{key: string, label: string}>
     */
    public static function senders(): array
    {
        return array_map(
            fn (string $key): array => ['key' => $key, 'label' => self::senderLabel(new Newsletter(['sender' => $key]))],
            Newsletter::senderKeys(),
        );
    }

    private static function senderLabel(Newsletter $newsletter): string
    {
        $from = $newsletter->fromAddress();

        return "{$from->name} <{$from->address}>";
    }
}
