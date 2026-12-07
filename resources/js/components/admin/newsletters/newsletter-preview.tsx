import { Skeleton } from '@/components/ui/skeleton';
import { __ } from '@/utils/i18n';

/**
 * The email as rendered by the server, in a sandboxed frame: no scripts, no
 * forms, nothing that can act as the admin. It is rendered for no reader, so
 * its unsubscribe link goes nowhere and `{name}` is left out; the test send
 * shows both with the admin's own.
 */
export function NewsletterPreview({
    html,
    failed = false,
}: {
    html: string | null;
    failed?: boolean;
}) {
    return (
        <div className="flex flex-col gap-2">
            <p className="text-xs text-muted-foreground">
                {failed ? (
                    <span className="text-destructive">
                        {__('The preview could not be updated.')}
                    </span>
                ) : (
                    __(
                        'Previewed for a reader without a name. The test send uses yours.',
                    )
                )}
            </p>
            {html === null ? (
                <Skeleton className="h-[40rem] w-full rounded-md" />
            ) : (
                <iframe
                    title={__('Email preview')}
                    srcDoc={html}
                    sandbox=""
                    // The email's own background is white whatever the theme,
                    // as in most inboxes; the frame only adds the border.
                    className="h-[40rem] w-full rounded-md border bg-white"
                />
            )}
        </div>
    );
}
