import { preview } from '@/actions/App/Http/Controllers/Admin/NewsletterDeliveryController';
import { HttpCancelledError } from '@inertiajs/core';
import { useHttp } from '@inertiajs/react';
import { useEffect, useEffectEvent, useState } from 'react';
import { type NewsletterPreviews } from './types';

/** Long enough that typing a word renders once, short enough to feel live. */
const PREVIEW_DEBOUNCE_MS = 600;

export type NewsletterFields = {
    subject_es: string;
    subject_en: string;
    preheader_es: string;
    preheader_en: string;
    body_es: string;
    body_en: string;
    sender: string;
};

/**
 * Both versions of the email as the server renders them, for what is typed
 * now, saved or not. Re-rendered a moment after typing stops; the last good
 * render stays on screen while the next one is on its way, or when it fails
 * (a field over its limit, a lost connection), flagged as out of date.
 */
export function useLivePreview(fields: NewsletterFields): {
    previews: NewsletterPreviews | null;
    /** The last render failed: what is on screen is older than the text. */
    failed: boolean;
} {
    const http = useHttp<NewsletterFields, NewsletterPreviews>(fields);
    const [previews, setPreviews] = useState<NewsletterPreviews | null>(null);
    const [failed, setFailed] = useState(false);
    const key = JSON.stringify(fields);

    const render = useEffectEvent((latest: NewsletterFields) => {
        http.cancel();
        http.transform(() => latest);
        http.post(preview().url)
            .then((rendered) => {
                setPreviews(rendered);
                setFailed(false);
            })
            .catch((error: unknown) => {
                // Overtaken by the next keystroke: that one renders instead.
                if (!(error instanceof HttpCancelledError)) {
                    setFailed(true);
                }
            });
    });

    useEffect(() => {
        const timer = setTimeout(
            () => render(JSON.parse(key) as NewsletterFields),
            PREVIEW_DEBOUNCE_MS,
        );

        return () => clearTimeout(timer);
    }, [key]);

    return { previews, failed };
}
