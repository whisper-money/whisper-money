<?php

namespace App\Support\Admin;

use App\Enums\NewsletterRecipientStatus;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;

/**
 * How a newsletter's copies did, overall and per language, counted from its
 * recipient rows in one grouped query. Never lists who got what.
 *
 * `opened` counts unique opens (a row with `opened_at`), and the open rate is
 * over the copies the mailer accepted (`sent`).
 *
 * @phpstan-type Breakdown array{recipients: int, queued: int, sending: int, sent: int, skipped: int, failed: int, opened: int, open_rate: float|null, bounced: int, unsubscribed: int}
 */
class NewsletterStats
{
    /**
     * @return array{total: Breakdown, es: Breakdown, en: Breakdown}
     */
    public static function for(Newsletter $newsletter): array
    {
        $groups = NewsletterRecipient::query()
            ->where('newsletter_id', $newsletter->getKey())
            ->select(['locale', 'status'])
            // count(column) skips nulls: one row per reader, so these are
            // unique opens, bounces and unsubscribes.
            ->selectRaw('count(*) as recipients')
            ->selectRaw('count(opened_at) as opened')
            ->selectRaw('count(bounced_at) as bounced')
            ->selectRaw('count(unsubscribed_at) as unsubscribed')
            ->groupBy(['locale', 'status'])
            ->toBase()
            ->get();

        $stats = ['total' => self::empty()];

        foreach (Newsletter::LOCALES as $locale) {
            $stats[$locale] = self::empty();
        }

        foreach ($groups as $group) {
            foreach (['total', $group->locale] as $bucket) {
                $stats[$bucket] = self::add($stats[$bucket], $group);
            }
        }

        return array_map(self::withOpenRate(...), $stats);
    }

    /**
     * @return Breakdown
     */
    private static function empty(): array
    {
        $statuses = array_fill_keys(array_column(NewsletterRecipientStatus::cases(), 'value'), 0);

        return ['recipients' => 0, ...$statuses, 'opened' => 0, 'open_rate' => null, 'bounced' => 0, 'unsubscribed' => 0];
    }

    /**
     * @param  Breakdown  $breakdown
     * @return Breakdown
     */
    private static function add(array $breakdown, object $group): array
    {
        $breakdown[$group->status] += (int) $group->recipients;

        foreach (['recipients', 'opened', 'bounced', 'unsubscribed'] as $count) {
            $breakdown[$count] += (int) $group->{$count};
        }

        return $breakdown;
    }

    /**
     * @param  Breakdown  $breakdown
     * @return Breakdown
     */
    private static function withOpenRate(array $breakdown): array
    {
        $breakdown['open_rate'] = $breakdown['sent'] > 0
            ? round($breakdown['opened'] / $breakdown['sent'], 4)
            : null;

        return $breakdown;
    }
}
