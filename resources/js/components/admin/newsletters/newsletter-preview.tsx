import { Skeleton } from '@/components/ui/skeleton';
import { __ } from '@/utils/i18n';

/**
 * The email as rendered by the server, in a sandboxed frame: no scripts, no
 * forms, no navigation out of it, so the preview can't act as the admin.
 */
export function NewsletterPreview({ html }: { html: string | null }) {
    if (html === null) {
        return <Skeleton className="h-[40rem] w-full rounded-md" />;
    }

    return (
        <iframe
            title={__('Email preview')}
            srcDoc={html}
            sandbox=""
            // The email's own background is white whatever the theme, as in
            // most inboxes; the frame only adds the border.
            className="h-[40rem] w-full rounded-md border bg-white"
        />
    );
}
