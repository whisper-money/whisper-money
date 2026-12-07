<?php

namespace App\Http\Controllers;

use App\Mail\NewsletterMail;
use App\Models\NewsletterRecipient;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

/**
 * The open pixel at the bottom of a {@see NewsletterMail}: one transparent
 * 1×1 GIF per reader, served by us, so no third party learns who read what.
 *
 * The URL is signed for one recipient row, so it can't be walked or edited
 * into another reader's. A bad signature or an unknown row still gets the GIF:
 * a mail client that meets a 404 or a 500 shows a broken image, and the reader
 * did nothing wrong. It just records nothing.
 *
 * Only a timestamp and a counter are stored: no IP, no user agent. The route
 * runs without the `web` group, so a hit starts no session and sets no cookie,
 * and recording it is a single UPDATE.
 */
class NewsletterOpenController extends Controller
{
    /** A transparent 1×1 GIF. */
    private const PIXEL = 'R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';

    public function __invoke(Request $request, string $recipientId): Response
    {
        if ($request->hasValidSignature()) {
            NewsletterRecipient::recordOpen($recipientId);
        }

        return response((string) base64_decode(self::PIXEL), 200, [
            'Content-Type' => 'image/gif',
            'Cache-Control' => 'no-store, no-cache, must-revalidate, max-age=0',
            'Pragma' => 'no-cache',
            'Expires' => '0',
        ]);
    }
}
