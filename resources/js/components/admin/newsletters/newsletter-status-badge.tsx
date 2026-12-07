import { Badge, type badgeVariants } from '@/components/ui/badge';
import { __ } from '@/utils/i18n';
import { type VariantProps } from 'class-variance-authority';
import { type NewsletterStatus } from './types';

const VARIANTS: Record<
    NewsletterStatus,
    VariantProps<typeof badgeVariants>['variant']
> = {
    draft: 'outline',
    scheduled: 'warning',
    sending: 'secondary',
    sent: 'success',
};

export function newsletterStatusLabel(status: NewsletterStatus): string {
    const labels: Record<NewsletterStatus, string> = {
        draft: __('Draft'),
        scheduled: __('Scheduled'),
        sending: __('Sending'),
        sent: __('Sent'),
    };

    return labels[status];
}

export function NewsletterStatusBadge({
    status,
}: {
    status: NewsletterStatus;
}) {
    return (
        <Badge variant={VARIANTS[status]}>
            {newsletterStatusLabel(status)}
        </Badge>
    );
}
