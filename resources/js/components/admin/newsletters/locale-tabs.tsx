import {
    SegmentedTabs,
    type SegmentedTab,
} from '@/components/ui/segmented-tabs';
import { __ } from '@/utils/i18n';
import { type ReactNode } from 'react';
import { NEWSLETTER_LOCALES, type NewsletterLocale } from './types';

/** The language a newsletter's fields and preview show, Spanish first. */
export function LocaleTabs({
    idPrefix,
    value,
    onValueChange,
    markers = {},
}: {
    idPrefix: string;
    value: NewsletterLocale;
    onValueChange: (locale: NewsletterLocale) => void;
    /** Shown after a tab's label: a dot for a version with errors. */
    markers?: Partial<Record<NewsletterLocale, ReactNode>>;
}) {
    const labels: Record<NewsletterLocale, string> = {
        es: __('Spanish'),
        en: __('English'),
    };
    const tabs: SegmentedTab<NewsletterLocale>[] = NEWSLETTER_LOCALES.map(
        (locale) => ({
            value: locale,
            label: labels[locale],
            marker: markers[locale],
        }),
    );

    return (
        <SegmentedTabs
            idPrefix={idPrefix}
            tabs={tabs}
            value={value}
            onValueChange={onValueChange}
            aria-label={__('Language')}
        />
    );
}
