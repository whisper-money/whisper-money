<?php

namespace App\Support\Admin;

use App\Models\Newsletter;
use App\Services\Newsletter\NewsletterService;

/**
 * Both language versions of a newsletter, rendered with the real email
 * layout for the admin's preview frame.
 *
 * Rendered for no reader on purpose: with a reader the footer would carry
 * their live one-click unsubscribe link, and a click inside the frame would
 * follow it and unsubscribe the admin. Without one the link is `#` and
 * `{name}` falls back the way it does for a reader with no name.
 */
class NewsletterPreviews
{
    /**
     * @return array<string, string>
     */
    public static function for(Newsletter $newsletter): array
    {
        $service = app(NewsletterService::class);

        return collect(Newsletter::LOCALES)
            ->mapWithKeys(fn (string $locale): array => [$locale => $service->renderHtml($newsletter, $locale)])
            ->all();
    }
}
