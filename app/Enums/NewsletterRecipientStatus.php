<?php

namespace App\Enums;

/**
 * What happened to one reader's copy of a newsletter.
 *
 * `queued` until its job runs; `sent` once SES accepted it; `skipped` when the
 * reader opted out of marketing or became unreachable between the fan-out and
 * the send; `failed` when the job ran out of retries.
 */
enum NewsletterRecipientStatus: string
{
    case Queued = 'queued';
    case Sent = 'sent';
    case Skipped = 'skipped';
    case Failed = 'failed';
}
