<?php

namespace App\Enums;

/**
 * Where a newsletter is on its one-way trip: written, waiting for its time,
 * being fanned out to its recipients, and out of the door.
 *
 * Only a draft can be edited, scheduled or sent; a scheduled one can only be
 * taken back to draft; from `sending` on it is read-only.
 */
enum NewsletterStatus: string
{
    case Draft = 'draft';
    case Scheduled = 'scheduled';
    case Sending = 'sending';
    case Sent = 'sent';

    public function isEditable(): bool
    {
        return $this === self::Draft;
    }
}
