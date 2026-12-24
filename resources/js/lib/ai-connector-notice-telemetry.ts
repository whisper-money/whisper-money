import { type ConnectorApp } from '@/components/ai-connector/connector-apps';
import { captureEvent } from '@/lib/posthog';
import { getStorage } from '@/lib/safe-storage';
import { type User } from '@/types';

/**
 * What the dashboard's AI Connector notice tells PostHog: whether the user
 * has the plan, whether the notice had a finding, and enums. Never an amount
 * or a category name.
 */
export interface NoticeContext {
    has_plan: boolean;
    has_finding: boolean;
}

/** Once per user in this browser, however many visits the notice stays for. */
export function trackNoticeViewed(
    context: NoticeContext,
    userId: User['id'],
): void {
    const storage = getStorage('local');
    const key = `ai-connector-notice-viewed:${userId}`;

    if (storage?.getItem(key)) {
        return;
    }

    storage?.setItem(key, '1');
    captureEvent('ai_connector_notice_viewed', { ...context });
}

/** "See how to connect". */
export function trackNoticeOpened(context: NoticeContext): void {
    captureEvent('ai_connector_notice_opened', { ...context });
}

/** The assistant the user went on to open. */
export function trackNoticeAppChosen(
    context: NoticeContext,
    app: ConnectorApp,
): void {
    captureEvent('ai_connector_notice_app_chosen', { ...context, app });
}

export function trackNoticeDismissed(
    context: NoticeContext,
    from: 'card' | 'modal',
): void {
    captureEvent('ai_connector_notice_dismissed', { ...context, from });
}

/** `app` is null when what connected is not one of the three we teach. */
export function trackNoticeConnected(
    context: NoticeContext,
    app: ConnectorApp | null,
): void {
    captureEvent('ai_connector_notice_connected', { ...context, app });
}

export function trackNoticeUpgradeClicked(
    context: NoticeContext,
    app: ConnectorApp,
): void {
    captureEvent('ai_connector_notice_upgrade_clicked', { ...context, app });
}
