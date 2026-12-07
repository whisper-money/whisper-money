<?php

namespace App\Enums;

/**
 * What happened to one reader's copy of a newsletter.
 *
 * `queued` until its job runs; `sending` while the job holds it (a row left
 * there means the worker died mid-send, so whether it went out is unknown and
 * it is not sent again); `sent` once the mailer accepted it; `skipped` when
 * the reader opted out of marketing or became unreachable between the fan-out
 * and the send; `failed` when the job ran out of retries.
 */
enum NewsletterRecipientStatus: string
{
    case Queued = 'queued';
    case Sending = 'sending';
    case Sent = 'sent';
    case Skipped = 'skipped';
    case Failed = 'failed';
}
