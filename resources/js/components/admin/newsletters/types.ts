export type NewsletterLocale = 'es' | 'en';

export const NEWSLETTER_LOCALES: NewsletterLocale[] = ['es', 'en'];

export type NewsletterStatus = 'draft' | 'scheduled' | 'sending' | 'sent';

/** What every admin view of a newsletter carries. */
type NewsletterEssentials = {
    id: string;
    subject_es: string;
    subject_en: string;
    sender: string;
    /** `Name <address>`, as the reader's inbox shows it. */
    sender_label: string;
    status: NewsletterStatus;
    /** UTC, ISO 8601. */
    scheduled_at: string | null;
    sent_at: string | null;
};

/** A row of the list, with its counts. */
export type AdminNewsletter = NewsletterEssentials & {
    created_at: string | null;
    recipients_count: number;
    sent_count: number;
    opened_count: number;
};

/** One newsletter with all its content, for the editor and the read-only page. */
export type NewsletterDetail = NewsletterEssentials & {
    preheader_es: string | null;
    preheader_en: string | null;
    body_es: string;
    body_en: string;
};

export type NewsletterSender = { key: string; label: string };

/** The rendered email, per language. */
export type NewsletterPreviews = Record<NewsletterLocale, string>;

export type NewsletterStatsBreakdown = {
    recipients: number;
    queued: number;
    sending: number;
    sent: number;
    skipped: number;
    failed: number;
    /** Unique opens. */
    opened: number;
    /** Opened over sent, 0–1; null until something is sent. */
    open_rate: number | null;
    bounced: number;
    unsubscribed: number;
};

export type NewsletterStats = Record<
    'total' | NewsletterLocale,
    NewsletterStatsBreakdown
>;
