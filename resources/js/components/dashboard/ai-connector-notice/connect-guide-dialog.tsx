import {
    approveStep,
    CONNECTOR_APP_NAMES,
    type ConnectorApp,
    ConnectorAppPicker,
    customConnectorSteps,
} from '@/components/ai-connector/connector-apps';
import { ProBadge } from '@/components/pro-badge';
import { planTerms } from '@/components/subscription/plan-picker';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerFooter,
    DrawerHeader,
    DrawerTitle,
} from '@/components/ui/drawer';
import { useIsMobile } from '@/hooks/use-mobile';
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

const APP_URLS: Record<ConnectorApp, string> = {
    claude: 'https://claude.ai',
    chatgpt: 'https://chatgpt.com/apps',
    perplexity: 'https://www.perplexity.ai',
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
    const [waiting, setWaiting] = useState(false);

    useAwaitConnection({
        waiting: open && waiting && connected === null,
        onConnected,
        onGiveUp: () => setWaiting(false),
    });

    const changeOpen = (next: boolean) => {
        setWaiting(false);
        onOpenChange(next);
    };

    if (connected) {
        return (
            <GuideShell
                open={open}
                onOpenChange={changeOpen}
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
                            className="h-11 md:h-9"
                            onClick={() => changeOpen(false)}
                        >
                            {__('Close')}
                        </Button>
                        {connected.app && (
                            <OpenAppButton
                                app={connected.app}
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
            </GuideShell>
        );
    }

    return (
        <GuideShell
            open={open}
            onOpenChange={changeOpen}
            title={__('Connect your AI to Whisper Money')}
            description={__(
                'You only do this once. Then you ask from the AI app you already use.',
            )}
            footer={
                <>
                    <Button
                        variant="link"
                        className="h-11 px-0 font-normal text-muted-foreground underline md:mr-auto md:h-9"
                        onClick={onDismiss}
                    >
                        {__("Don't show again")}
                    </Button>
                    {context.has_plan ? (
                        <OpenAppButton
                            app={app}
                            label={__('Open :app', {
                                app: CONNECTOR_APP_NAMES[app],
                            })}
                            onClick={() => {
                                trackNoticeAppChosen(context, app);
                                setWaiting(true);
                            }}
                        />
                    ) : (
                        <UpgradeButton onClick={() => onUpgrade(app)} />
                    )}
                </>
            }
        >
            {!context.has_plan && <StandardBox />}
            <ConnectorAppPicker
                value={app}
                onChange={(next) => {
                    setApp(next);
                    setWaiting(false);
                }}
            />
            <Steps steps={stepsFor(app, notice.oauth_url)} />
            <p className="flex items-start gap-2 text-sm md:hidden">
                <Monitor className="mt-0.5 size-4 shrink-0" aria-hidden />
                {__(
                    'Do it from a computer: approving the connection often fails on a phone. After that you can ask from here too.',
                )}
            </p>
            <div role="status">
                {waiting && (
                    <p className="rounded-lg bg-muted px-3.5 py-2.5 text-sm">
                        {__('Waiting for you to approve the connection…')}
                    </p>
                )}
            </div>
            <p className="text-xs text-muted-foreground">
                {__(
                    'What you ask and the data it looks up are sent to that app. You can disconnect it whenever you want.',
                )}
            </p>
        </GuideShell>
    );
}

/**
 * ChatGPT is taught through its app directory here, the short path, rather
 * than the developer mode the settings page explains.
 */
function stepsFor(app: ConnectorApp, oauthUrl: string): ReactNode[] {
    if (app === 'chatgpt') {
        return [
            __("Find Whisper Money in ChatGPT's app directory."),
            __('Select it and connect it.'),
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
                    <span
                        aria-hidden
                        className="flex size-6.5 shrink-0 items-center justify-center rounded-full border text-xs font-medium"
                    >
                        {index + 1}
                    </span>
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
    app,
    label,
    onClick,
}: {
    app: ConnectorApp;
    label: string;
    onClick?: () => void;
}) {
    return (
        <Button asChild className="h-11 md:h-9">
            <a
                href={APP_URLS[app]}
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

/** A dialog on a computer, a bottom drawer on a phone. */
function GuideShell({
    open,
    onOpenChange,
    media,
    title,
    description,
    footer,
    children,
}: {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    media?: ReactNode;
    title: string;
    description: string;
    footer: ReactNode;
    children: ReactNode;
}) {
    const isMobile = useIsMobile();

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent>
                    {/* The header scrolls with the steps, so a short phone keeps the buttons in reach. */}
                    <div className="overflow-y-auto">
                        <DrawerHeader className="items-start gap-3 group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                            {media}
                            <DrawerTitle>{title}</DrawerTitle>
                            <DrawerDescription>{description}</DrawerDescription>
                        </DrawerHeader>
                        <div className="flex flex-col gap-4 px-4 pb-4">
                            {children}
                        </div>
                    </div>
                    <DrawerFooter className="flex-col-reverse border-t">
                        {footer}
                    </DrawerFooter>
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="sm:max-w-150">
                <DialogHeader className="gap-3">
                    {media}
                    <DialogTitle>{title}</DialogTitle>
                    <DialogDescription>{description}</DialogDescription>
                </DialogHeader>
                {children}
                <div className="flex flex-wrap items-center justify-end gap-2 border-t pt-4">
                    {footer}
                </div>
            </DialogContent>
        </Dialog>
    );
}
