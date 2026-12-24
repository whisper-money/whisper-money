import {
    approveStep,
    CONNECTOR_APP_NAMES,
    type ConnectorApp,
    ConnectorAppPicker,
    customConnectorSteps,
} from '@/components/ai-connector/connector-apps';
import {
    GuideDialog,
    GuideStepNumber,
} from '@/components/dashboard/guide-dialog';
import { StepFilled } from '@/components/onboarding/step-screen';
import { ProBadge } from '@/components/pro-badge';
import { planTerms } from '@/components/subscription/plan-picker';
import { Button } from '@/components/ui/button';
import { usePriceTierChoice } from '@/hooks/use-price-tier';
import {
    type NoticeContext,
    trackNoticeAppChosen,
} from '@/lib/ai-connector-notice-telemetry';
import { type SharedData } from '@/types';
import { type AiConnectorNoticeData } from '@/types/dashboard';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { ArrowUpRight, Check, Monitor } from 'lucide-react';
import { type ReactNode, useState } from 'react';
import { sampleQuestions } from './sample-chat';
import { useAwaitConnection } from './use-await-connection';

/** What connected: one of the apps we teach, or null for any other. */
export interface ConnectedApp {
    app: ConnectorApp | null;
}

/** Our own listing in ChatGPT's plugin directory, with its "Connect" button. */
const CHATGPT_LISTING_URL =
    'https://chatgpt.com/plugins/plugin_asdk_app_6a797ad042008191aacd29609fc539f2';

/** Where each app is connected from, and where a new chat starts. */
const APP_URLS: Record<ConnectorApp, { connect: string; ask: string }> = {
    claude: { connect: 'https://claude.ai', ask: 'https://claude.ai' },
    chatgpt: {
        connect: CHATGPT_LISTING_URL,
        ask: 'https://chatgpt.com',
    },
    perplexity: {
        connect: 'https://www.perplexity.ai',
        ask: 'https://www.perplexity.ai',
    },
};

interface Props {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    notice: AiConnectorNoticeData;
    context: NoticeContext;
    /** Null until an assistant is connected. */
    connected: ConnectedApp | null;
    onConnected: (name: string | null) => void;
    onDismiss: () => void;
    onUpgrade: (app: ConnectorApp) => void;
}

/**
 * How to connect an assistant, step by step, and once it is, what to ask it.
 * Without the plan the steps still show, under what the plan costs, and the
 * main button starts the upgrade.
 */
export function ConnectGuideDialog({
    open,
    onOpenChange,
    notice,
    context,
    connected,
    onConnected,
    onDismiss,
    onUpgrade,
}: Props) {
    const [app, setApp] = useState<ConnectorApp>('claude');
    // From the first app opened on, whichever tab shows: any of them counts,
    // and a guide closed halfway asks again when it is back.
    const [wait, setWait] = useState<'none' | 'waiting' | 'stopped'>('none');

    // Opening an app, from the button or a step's link, starts the wait.
    const openApp = () => {
        trackNoticeAppChosen(context, app);
        setWait('waiting');
    };

    useAwaitConnection({
        waiting: open && wait === 'waiting' && connected === null,
        onConnected,
        onGiveUp: () => setWait('stopped'),
    });

    if (connected) {
        return (
            <GuideDialog
                open={open}
                onOpenChange={onOpenChange}
                media={<ConnectedIcon />}
                title={
                    connected.app
                        ? __(':app is connected', {
                              app: CONNECTOR_APP_NAMES[connected.app],
                          })
                        : __('Your AI is connected')
                }
                description={__('Try one of these questions in a new chat.')}
                footer={
                    <>
                        <Button
                            variant="outline"
                            className="h-11 max-md:order-last md:ml-auto md:h-9"
                            onClick={() => onOpenChange(false)}
                        >
                            {__('Close')}
                        </Button>
                        {connected.app && (
                            <OpenAppButton
                                href={APP_URLS[connected.app].ask}
                                label={__('Ask in :app', {
                                    app: CONNECTOR_APP_NAMES[connected.app],
                                })}
                            />
                        )}
                    </>
                }
            >
                <ul className="flex flex-col gap-2">
                    {sampleQuestions(notice.finding).map((question) => (
                        <li
                            key={question}
                            className="rounded-lg bg-muted px-3.5 py-3 text-sm break-words"
                        >
                            {question}
                        </li>
                    ))}
                </ul>
            </GuideDialog>
        );
    }

    return (
        <GuideDialog
            open={open}
            onOpenChange={onOpenChange}
            title={__('Connect your AI to Whisper Money')}
            description={__(
                'You only do this once. Then you ask from the AI app you already use.',
            )}
            footer={
                <>
                    {/* By the buttons, so a phone shows it without scrolling. */}
                    <div role="status" className="w-full empty:sr-only">
                        {wait !== 'none' && (
                            <p className="rounded-lg bg-muted px-3.5 py-2.5 text-sm">
                                {wait === 'waiting' ? (
                                    __(
                                        'Waiting for you to approve the connection…',
                                    )
                                ) : (
                                    <>
                                        {__('Not connected yet.')}{' '}
                                        <button
                                            type="button"
                                            className="cursor-pointer font-medium underline underline-offset-4"
                                            onClick={() => setWait('waiting')}
                                        >
                                            {__('Check again')}
                                        </button>
                                    </>
                                )}
                            </p>
                        )}
                    </div>
                    <Button
                        variant="link"
                        className="h-11 px-0 font-normal text-muted-foreground underline max-md:order-last md:h-9"
                        onClick={onDismiss}
                    >
                        {__("Don't show again")}
                    </Button>
                    {context.has_plan ? (
                        <OpenAppButton
                            href={APP_URLS[app].connect}
                            label={__('Open :app', {
                                app: CONNECTOR_APP_NAMES[app],
                            })}
                            onClick={openApp}
                        />
                    ) : (
                        <UpgradeButton onClick={() => onUpgrade(app)} />
                    )}
                </>
            }
        >
            <p className="flex items-start gap-2 text-sm md:hidden">
                <Monitor className="mt-0.5 size-4 shrink-0" aria-hidden />
                {__(
                    'Do it from a computer: approving the connection often fails on a phone. After that you can ask from here too.',
                )}
            </p>
            {!context.has_plan && <StandardBox />}
            <ConnectorAppPicker value={app} onChange={setApp} />
            <Steps
                steps={stepsFor(
                    app,
                    notice.oauth_url,
                    context.has_plan ? openApp : undefined,
                )}
            />
            <p className="text-xs text-muted-foreground">
                {__(
                    'What you ask and the data it looks up are sent to that app, which can also make changes you ask for. You can disconnect it whenever you want.',
                )}
            </p>
        </GuideDialog>
    );
}

/**
 * ChatGPT is taught through our own listing in its plugin directory, the short
 * path, rather than the developer mode the settings page explains. The first
 * step links the listing, so a free user, who has no button, can follow it;
 * with the plan, following it starts the wait as the button does.
 */
function stepsFor(
    app: ConnectorApp,
    oauthUrl: string,
    onOpen?: () => void,
): ReactNode[] {
    if (app === 'chatgpt') {
        return [
            <StepFilled
                sentence={__('Open :link in ChatGPT and select "Connect".')}
                values={{
                    link: (
                        <a
                            href={CHATGPT_LISTING_URL}
                            target="_blank"
                            rel="noopener noreferrer"
                            className="font-medium underline underline-offset-4"
                            onClick={onOpen}
                        >
                            {__('the Whisper Money page')}
                        </a>
                    ),
                }}
            />,
            approveStep(),
        ];
    }

    return customConnectorSteps(oauthUrl)[app];
}

function Steps({ steps }: { steps: ReactNode[] }) {
    return (
        <ol className="flex flex-col gap-3.5">
            {steps.map((step, index) => (
                <li key={index} className="flex gap-3 text-sm">
                    <GuideStepNumber number={index + 1} />
                    <div className="min-w-0 flex-1 pt-0.5">{step}</div>
                </li>
            ))}
        </ol>
    );
}

/** The plan the upgrade dialog opens on, at the price this user is quoted. */
function useQuotedPlan() {
    const { pricing, auth, locale } = usePage<SharedData>().props;
    const plan = usePriceTierChoice().plans[pricing.defaultPlan];

    return {
        // A paused plan is resumed, not bought: no trial and no price.
        plan: auth.pausedSubscription ? undefined : plan,
        isPaused: Boolean(auth.pausedSubscription),
        currency: pricing.currency,
        locale,
    };
}

function StandardBox() {
    const { plan, currency, locale } = useQuotedPlan();

    return (
        <div className="flex flex-col items-start gap-2 rounded-lg bg-muted px-4 py-3 text-sm">
            <ProBadge className="bg-primary text-primary-foreground" />
            <p>
                {__('Connecting your AI is part of Standard.')}{' '}
                {planTerms(plan, currency, locale)}
            </p>
        </div>
    );
}

function UpgradeButton({ onClick }: { onClick: () => void }) {
    const { plan, isPaused } = useQuotedPlan();
    const label = plan
        ? __('Try it free for :days days', { days: plan.trial_days })
        : isPaused
          ? __('See my plan')
          : __('See plans');

    return (
        <Button className="h-11 md:h-9" onClick={onClick}>
            {label}
        </Button>
    );
}

function OpenAppButton({
    href,
    label,
    onClick,
}: {
    href: string;
    label: string;
    onClick?: () => void;
}) {
    return (
        <Button asChild className="h-11 md:h-9">
            <a
                href={href}
                target="_blank"
                rel="noopener noreferrer"
                onClick={onClick}
            >
                {label}
                <ArrowUpRight aria-hidden />
            </a>
        </Button>
    );
}

function ConnectedIcon() {
    return (
        <div className="flex size-10 items-center justify-center rounded-full bg-success/10">
            <Check className="size-5 text-success" aria-hidden />
        </div>
    );
}
