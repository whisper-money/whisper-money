import {
    CONNECTOR_APP_NAMES,
    CONNECTOR_APPS,
    type ConnectorApp,
} from '@/components/ai-connector/connector-apps';
import { ProBadge } from '@/components/pro-badge';
import { UpgradeDialog } from '@/components/subscription/upgrade-dialog';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardTitle } from '@/components/ui/card';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    trackNoticeConnected,
    trackNoticeDismissed,
    trackNoticeOpened,
    trackNoticeUpgradeClicked,
    trackNoticeViewed,
    type NoticeContext,
} from '@/lib/ai-connector-notice-telemetry';
import { dismiss } from '@/routes/dashboard/ai-connector';
import { type SharedData } from '@/types';
import {
    type AiConnectorNoticeData,
    type SpendingRise,
} from '@/types/dashboard';
import { formatMonthName, previousYearMonth } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, useHttp, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { toast } from 'sonner';
import { ConnectGuideDialog, type ConnectedApp } from './connect-guide-dialog';
import { SampleChat } from './sample-chat';

/**
 * The system dashboard's notice for people who never connected an assistant:
 * something true about their own spending, and the guide to ask an AI about
 * it. Closing the guide keeps the notice; saying no puts it away for good on
 * the user, so it goes on every device; connecting one does too.
 *
 * On its way out it goes the moment it is clicked, with the request sent on
 * its own: a visit would reload every deferred prop on the page. The prop is
 * cleared here instead, or the browser's Back would bring the notice with it.
 */
export function AiConnectorNotice({
    notice,
}: {
    notice: AiConnectorNoticeData;
}) {
    const { auth } = usePage<SharedData>().props;
    const { post } = useHttp();
    const [dismissed, setDismissed] = useState(false);
    const [guideOpen, setGuideOpen] = useState(false);
    const [upgrading, setUpgrading] = useState(false);
    const [connected, setConnected] = useState<ConnectedApp | null>(null);
    const { finding } = notice;
    const context: NoticeContext = {
        has_plan: auth.hasProPlan,
        has_finding: finding !== null,
    };

    const dismissFrom = (from: 'card' | 'modal') => {
        setDismissed(true);
        setGuideOpen(false);
        trackNoticeDismissed(context, from);
        post(dismiss.url())
            .then(() => {
                toast(
                    __(
                        "You won't see this notice again. You can connect your AI any time in Settings → AI Connector.",
                    ),
                );
                clearNotice();
            })
            .catch(() => setDismissed(false));
    };

    const changeGuideOpen = (open: boolean) => {
        setGuideOpen(open);

        if (!open && connected) {
            clearNotice();
        }
    };

    const upgrade = (app: ConnectorApp) => {
        trackNoticeUpgradeClicked(context, app);
        setGuideOpen(false);
        setUpgrading(true);
    };

    const connect = (name: string | null) => {
        const app =
            CONNECTOR_APPS.find((key) => CONNECTOR_APP_NAMES[key] === name) ??
            null;

        trackNoticeConnected(context, app);
        setConnected({ app });
    };

    return (
        <>
            {!dismissed && !connected && (
                <NoticeCard
                    finding={finding}
                    context={context}
                    onOpen={() => {
                        trackNoticeOpened(context);
                        setGuideOpen(true);
                    }}
                    onDismiss={() => dismissFrom('card')}
                />
            )}
            <ConnectGuideDialog
                open={guideOpen}
                onOpenChange={changeGuideOpen}
                notice={notice}
                context={context}
                connected={connected}
                onConnected={connect}
                onDismiss={() => dismissFrom('modal')}
                onUpgrade={upgrade}
            />
            <UpgradeDialog
                open={upgrading}
                onOpenChange={setUpgrading}
                source="mcp"
            />
        </>
    );
}

function clearNotice(): void {
    router.replaceProp('aiConnectorNotice', null);
}

function NoticeCard({
    finding,
    context,
    onOpen,
    onDismiss,
}: {
    finding: SpendingRise | null;
    context: NoticeContext;
    onOpen: () => void;
    onDismiss: () => void;
}) {
    const userId = usePage<SharedData>().props.auth.user.id;
    const { title, description } = useNoticeCopy(finding);
    const { has_plan, has_finding } = context;

    useEffect(() => {
        trackNoticeViewed({ has_plan, has_finding }, userId);
    }, [has_plan, has_finding, userId]);

    return (
        <Card role="region" aria-label={__('Connect your AI')}>
            <CardContent className="grid gap-6 md:grid-cols-2">
                <div className="flex min-w-0 flex-col items-start justify-center gap-3">
                    {!has_plan && <ProBadge />}
                    <CardTitle
                        role="heading"
                        aria-level={2}
                        className="text-xl leading-tight text-balance break-words"
                    >
                        {title}
                    </CardTitle>
                    <p className="text-sm text-muted-foreground">
                        {description}
                    </p>
                    <div className="flex flex-wrap gap-2">
                        <Button className="h-11 md:h-9" onClick={onOpen}>
                            {__('See how to connect')}
                        </Button>
                        <Button
                            variant="ghost"
                            className="h-11 text-muted-foreground md:h-9"
                            onClick={onDismiss}
                        >
                            {__('Not interested')}
                        </Button>
                    </div>
                </div>
                <SampleChat finding={finding} className="hidden md:flex" />
            </CardContent>
        </Card>
    );
}

function useNoticeCopy(finding: SpendingRise | null): {
    title: string;
    description: string;
} {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();

    if (!finding) {
        return {
            title: __('Ask your AI about your money'),
            description: __(
                'Connect Claude, ChatGPT or Perplexity to your accounts and ask them anything about your spending.',
            ),
        };
    }

    const thisMonth = finding.months[finding.months.length - 1].month;

    return {
        title: __("You've spent :amount more on :category this month", {
            amount: formatAmount(finding.rise, finding.currency_code, {
                fractionDigits: 0,
            }),
            category: finding.category.name,
        }),
        description: __(
            'That is against the same days of :month. Connect Claude, ChatGPT or Perplexity to your accounts and ask them why.',
            { month: formatMonthName(previousYearMonth(thisMonth), locale) },
        ),
    };
}
