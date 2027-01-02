import { index as accountsList } from '@/actions/App/Http/Controllers/AccountController';
import { index as forecastIndex } from '@/actions/App/Http/Controllers/ForecastController';
import { ForecastAccountChoices } from '@/components/forecast/forecast-account-choices';
import {
    ForecastAccountTabs,
    ProjectionOnlyNote,
} from '@/components/forecast/forecast-account-tabs';
import { ForecastAlerts } from '@/components/forecast/forecast-alerts';
import { ForecastAllAlerts } from '@/components/forecast/forecast-all-alerts';
import { ForecastAllPlanTable } from '@/components/forecast/forecast-all-plan-table';
import { ForecastChart } from '@/components/forecast/forecast-chart';
import {
    ForecastEditorProvider,
    useForecastEditor,
} from '@/components/forecast/forecast-editor';
import { ForecastHorizonPicker } from '@/components/forecast/forecast-horizon-picker';
import {
    ForecastAllKpis,
    ForecastKpis,
} from '@/components/forecast/forecast-kpis';
import { ForecastMobileView } from '@/components/forecast/forecast-mobile';
import { ForecastPlanTable } from '@/components/forecast/forecast-plan-table';
import {
    ForecastReviewDialog,
    type ForecastReviewStep,
} from '@/components/forecast/forecast-review-dialog';
import {
    ForecastSimulationBar,
    ForecastSimulationElsewhereBar,
    ForecastSimulationImpact,
} from '@/components/forecast/forecast-simulation';
import { ForecastStartOverMenu } from '@/components/forecast/forecast-start-over';
import { PageHeader } from '@/components/page-header';
import { Button } from '@/components/ui/button';
import { Card, CardContent } from '@/components/ui/card';
import {
    EmptyState,
    EmptyStateDescription,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { useIsMobile } from '@/hooks/use-mobile';
import { useReadOnly } from '@/hooks/use-read-only';
import AppSidebarLayout from '@/layouts/app/app-sidebar-layout';
import { initiallyExpandedGroups } from '@/lib/forecast/plan-rows';
import { forecastView } from '@/lib/forecast/scope';
import { type BreadcrumbItem } from '@/types';
import {
    type ForecastAllData,
    type ForecastData,
    type ForecastEmpty,
    type ForecastPageProps,
    type ForecastReviewPrompt,
    type ForecastSimulation,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { Head, Link, usePage } from '@inertiajs/react';
import { PlusIcon, SparklesIcon, XIcon } from 'lucide-react';
import { type ReactNode, useEffect, useRef, useState } from 'react';

/** The month picked by default: the one with the problem, else the next one. */
function defaultMonth(forecast: ForecastData | ForecastAllData): string | null {
    if (forecast.alert.level !== 'ok' && forecast.alert.month) {
        return forecast.alert.month;
    }

    return (
        forecast.months.find((column) => column.status === 'future')?.month ??
        forecast.months[0]?.month ??
        null
    );
}

/**
 * The month picked by the user, or the default one until they pick: it then
 * follows the fresh forecast that takes the place of a stored copy.
 */
function useSelectedMonth(forecast: ForecastData | ForecastAllData) {
    const [picked, setPicked] = useState<string | null>(null);
    const isListed = forecast.months.some(({ month }) => month === picked);

    return [isListed ? picked : defaultMonth(forecast), setPicked] as const;
}

/**
 * The header's "Add to the plan": the add sheet, once there is an account,
 * which adds the line or shows it in the forecast first.
 */
function AddButton({ mobile = false }: { mobile?: boolean }) {
    const editor = useForecastEditor();
    const isReadOnly = useReadOnly();

    return (
        <Button
            variant="outline"
            className={mobile ? 'h-10 rounded-full' : undefined}
            disabled={editor === null || isReadOnly}
            onClick={() => editor?.open({ kind: 'add' })}
            data-test="forecast-add"
        >
            <PlusIcon />
            {__('Add to the plan')}
        </Button>
    );
}

/**
 * The bar of the line being simulated and, unless compact, what it does to
 * each account. On an account the simulation does not move, only a compact
 * bar saying there is one, with a link to where it shows.
 */
function Simulation({
    simulation,
    forecast,
    compact = false,
}: {
    simulation: ForecastSimulation | null;
    forecast: ForecastData | ForecastAllData;
    compact?: boolean;
}) {
    if (simulation === null) {
        return null;
    }

    if (forecast.scope === 'account' && simulation.baseline === null) {
        return (
            <ForecastSimulationElsewhereBar
                simulation={simulation}
                horizon={forecast.horizon}
            />
        );
    }

    return (
        <>
            <ForecastSimulationBar
                simulation={simulation}
                accounts={forecast.accounts}
                plan={forecast.plan}
            />
            {!compact && <ForecastSimulationImpact simulation={simulation} />}
        </>
    );
}

/**
 * Where dismissing the review's invitation is remembered, per user, so the
 * card does not come back on every visit. The key is the one skipping the
 * review used when it opened on its own: whoever skipped it then is not
 * invited again.
 */
function dismissedKey(userId: string | undefined): string {
    return `forecast-review-skipped:${userId ?? 'guest'}`;
}

function invitationWasDismissed(userId: string | undefined): boolean {
    try {
        return window.localStorage.getItem(dismissedKey(userId)) === '1';
    } catch {
        return false;
    }
}

function rememberInvitationDismissed(userId: string | undefined): void {
    try {
        window.localStorage.setItem(dismissedKey(userId), '1');
    } catch {
        // Private mode: the card may show again next time, which is fine.
    }
}

function forgetInvitationDismissed(userId: string | undefined): void {
    try {
        window.localStorage.removeItem(dismissedKey(userId));
    } catch {
        // Private mode: nothing was remembered.
    }
}

/**
 * The page's review. It never opens on its own: while the user has no line
 * and has not answered it in this space, a card invites them to it until
 * they dismiss it. It opens from that card, the plan's link or the "yearly
 * payments" shortcut. Starting the forecast over forgets the dismissal and
 * opens the review, since the user asked to start again.
 *
 * `prompt` is the page's prompt as the rest of the page reads it: a review
 * answered counts as having lines, since its first step may add none.
 */
function useReview(reviewPrompt: ForecastReviewPrompt) {
    const userId = usePage<{ auth?: { user?: { id?: string } } }>().props.auth
        ?.user?.id;
    const [open, setOpen] = useState(false);
    const [step, setStep] = useState<ForecastReviewStep>(1);
    const [dismissed, setDismissed] = useState(true);
    const settled = reviewPrompt.hasLines || reviewPrompt.reviewed;

    useEffect(() => {
        setDismissed(invitationWasDismissed(userId));
    }, [userId]);

    return {
        open,
        step,
        prompt: { ...reviewPrompt, hasLines: settled },
        invitation: {
            show: !settled && !dismissed,
            onDismiss: () => {
                rememberInvitationDismissed(userId);
                setDismissed(true);
            },
        },
        openAt: (at: ForecastReviewStep) => {
            setStep(at);
            setOpen(true);
        },
        onOpenChange: setOpen,
        onSaved: () => setOpen(false),
        onStartedOver: () => {
            forgetInvitationDismissed(userId);
            setDismissed(false);
            setStep(1);
            setOpen(true);
        },
    };
}

interface ReviewProps {
    simulation: ForecastSimulation | null;
    reviewPrompt: ForecastReviewPrompt;
    invitation: { show: boolean; onDismiss: () => void };
    newSuggestionCount: number | undefined;
    onOpenReview: (step: ForecastReviewStep) => void;
}

/** "Yearly payments found (2 new)", over the plan once the user has lines. */
function ReviewLink({
    reviewPrompt,
    newSuggestionCount,
    onOpenReview,
}: Omit<ReviewProps, 'invitation' | 'simulation'>) {
    if (!newSuggestionCount || !reviewPrompt.hasLines) {
        return null;
    }

    return (
        <button
            type="button"
            className="text-[13px] underline underline-offset-4 hover:text-foreground/80"
            onClick={() => onOpenReview(2)}
            data-test="forecast-review-link"
        >
            {newSuggestionCount === 1
                ? __('Yearly payments found (1 new)')
                : __('Yearly payments found (:count new)', {
                      count: newSuggestionCount,
                  })}
        </button>
    );
}

/**
 * The invitation to the review of a user with no line yet: everything is
 * estimated, and two minutes make it closer. On a phone, one line.
 */
function ReviewInvitation({
    invitation,
    onOpenReview,
    compact = false,
}: Pick<ReviewProps, 'invitation' | 'onOpenReview'> & { compact?: boolean }) {
    if (!invitation.show) {
        return null;
    }

    const dismiss = (
        <Button
            variant="ghost"
            size="icon"
            className="size-8 shrink-0 text-muted-foreground"
            onClick={invitation.onDismiss}
            aria-label={__('Dismiss')}
            data-test="forecast-review-dismiss"
        >
            <XIcon />
        </Button>
    );

    if (compact) {
        return (
            <Card size="sm" className="py-2" data-test="forecast-no-lines">
                <CardContent className="flex items-center gap-2.5 px-3">
                    <SparklesIcon className="size-4 shrink-0 text-muted-foreground" />
                    <p className="min-w-0 flex-1 text-[13px]">
                        {__('Estimated from your last 3 months.')}{' '}
                        <button
                            type="button"
                            className="font-medium underline underline-offset-4"
                            onClick={() => onOpenReview(1)}
                            data-test="forecast-start-review"
                        >
                            {__('Review in 2 min')}
                        </button>
                    </p>
                    {dismiss}
                </CardContent>
            </Card>
        );
    }

    return (
        <Card className="py-4" data-test="forecast-no-lines">
            <CardContent className="flex flex-wrap items-center gap-3 px-4">
                <SparklesIcon className="size-[18px] shrink-0 text-muted-foreground" />
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="text-sm font-semibold">
                        {__(
                            'Your forecast is an estimate from your last 3 months',
                        )}
                    </span>
                    <span className="text-sm text-muted-foreground">
                        {__(
                            'Two minutes reviewing your categories and yearly payments makes it much closer to what will happen.',
                        )}
                    </span>
                </div>
                <div className="flex items-center gap-1">
                    <Button
                        variant="outline"
                        onClick={() => onOpenReview(1)}
                        data-test="forecast-start-review"
                    >
                        {__('Review in 2 minutes')}
                    </Button>
                    {dismiss}
                </div>
            </CardContent>
        </Card>
    );
}

function ForecastContent({
    forecast,
    ...review
}: ReviewProps & { forecast: ForecastData }) {
    const {
        reviewPrompt,
        newSuggestionCount,
        onOpenReview,
        invitation,
        simulation,
    } = review;
    const [selectedMonth, setSelectedMonth] = useSelectedMonth(forecast);
    const planRef = useRef<HTMLDivElement>(null);

    return (
        <>
            <ReviewInvitation
                invitation={invitation}
                onOpenReview={onOpenReview}
            />
            <ForecastAccountTabs
                accounts={forecast.accounts}
                selectedId={forecast.account.id}
                horizon={forecast.horizon}
            />
            <Simulation simulation={simulation} forecast={forecast} />
            <ForecastAlerts
                forecast={forecast}
                onShowMonth={(month) => {
                    setSelectedMonth(month);
                    planRef.current?.scrollIntoView({ behavior: 'smooth' });
                }}
            />
            <ForecastKpis
                forecast={forecast}
                onAddYearly={() => onOpenReview(2)}
                simulated={simulation?.baseline != null}
            />
            <ForecastChart
                forecast={forecast}
                selectedMonth={selectedMonth}
                onSelectMonth={setSelectedMonth}
                baseline={simulation?.baseline ?? null}
            />
            <div ref={planRef}>
                <ForecastPlanTable
                    key={forecast.account.id}
                    forecast={forecast}
                    selectedMonth={selectedMonth}
                    initiallyExpanded={initiallyExpandedGroups(
                        forecast.plan,
                        forecast.alert.month,
                    )}
                    headerAction={
                        <ReviewLink
                            reviewPrompt={reviewPrompt}
                            newSuggestionCount={newSuggestionCount}
                            onOpenReview={onOpenReview}
                        />
                    }
                />
            </div>
            <p className="text-xs text-muted-foreground">
                {__(
                    'How it is worked out: today’s balance + what is concrete (confirmed recurring, yearly and one-off lines) + an estimated rest per category (the median of 3 months without the concrete lines, or your budget when it fits the category). The likely range applies to the estimate only: for the most active users, a real month lands within ±40% of the estimate.',
                )}
            </p>
        </>
    );
}

/** The forecast on a phone, of one account or of all of them: one month at a time. */
function MobileForecastContent({
    forecast,
    ...review
}: ReviewProps & { forecast: ForecastData | ForecastAllData }) {
    const [selectedMonth, setSelectedMonth] = useSelectedMonth(forecast);

    return (
        <>
            <ReviewInvitation {...review} compact />
            <Simulation
                simulation={review.simulation}
                forecast={forecast}
                compact
            />
            <ForecastMobileView
                forecast={forecast}
                simulated={review.simulation?.baseline != null}
                selectedMonth={selectedMonth}
                onSelectMonth={setSelectedMonth}
                reviewAction={<ReviewLink {...review} />}
            />
        </>
    );
}

/**
 * Every account together: the total, where its rise comes from, the plan by
 * category across the accounts and how each account closes.
 */
function ForecastAllContent({
    forecast,
    ...review
}: ReviewProps & { forecast: ForecastAllData }) {
    const [selectedMonth, setSelectedMonth] = useSelectedMonth(forecast);

    return (
        <>
            <ReviewInvitation {...review} />
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                <ForecastAccountTabs
                    accounts={forecast.accounts}
                    selectedId={forecast.scope}
                    horizon={forecast.horizon}
                />
                {forecast.scope === 'mine' && (
                    <ProjectionOnlyNote
                        accounts={forecast.accounts}
                        className="min-w-0 flex-1"
                    />
                )}
            </div>
            <Simulation simulation={review.simulation} forecast={forecast} />
            <ForecastAllAlerts forecast={forecast} />
            <ForecastAllKpis
                forecast={forecast}
                simulated={review.simulation?.baseline != null}
            />
            <ForecastChart
                forecast={forecast}
                selectedMonth={selectedMonth}
                onSelectMonth={setSelectedMonth}
                baseline={review.simulation?.baseline ?? null}
            />
            <ForecastAllPlanTable
                forecast={forecast}
                selectedMonth={selectedMonth}
                headerAction={<ReviewLink {...review} />}
            />
            <p className="text-xs text-muted-foreground">
                {__(
                    'Transfers between your accounts go apart: they change the balance of each account but not the total. The growth uses the yearly rate of each investment account, or the trend of its last 12 months when it only has balances. The likely range applies to the estimates and those trends only.',
                )}
            </p>
        </>
    );
}

function isEmpty(
    forecast: ForecastPageProps['forecast'],
): forecast is ForecastEmpty {
    return forecast.accounts.length === 0;
}

/** The edit sheets, once there is an account to edit. */
function EditorBoundary({
    forecast,
    projectionInput,
    children,
}: ForecastPageProps & { children: ReactNode }) {
    if (isEmpty(forecast)) {
        return children;
    }

    return (
        <ForecastEditorProvider
            forecast={forecast}
            projectionInput={projectionInput}
        >
            {children}
        </ForecastEditorProvider>
    );
}

/**
 * The cash-flow forecast of one account: how the user is going to be, from
 * what they know and what they usually spend.
 */
export default function ForecastPage({
    forecast,
    projectionInput,
    simulation,
    reviewPrompt,
    newSuggestionCount,
    review,
}: ForecastPageProps) {
    const reviewState = useReview(reviewPrompt);
    const isMobile = useIsMobile();
    const breadcrumbs: BreadcrumbItem[] = [
        { title: __('Forecast'), href: forecastIndex().url },
    ];

    return (
        <AppSidebarLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Forecast')} />
            <EditorBoundary
                forecast={forecast}
                projectionInput={projectionInput}
                simulation={simulation}
                reviewPrompt={reviewPrompt}
            >
                <div className="mx-auto flex w-full max-w-page flex-col gap-5 p-4">
                    <PageHeader
                        title={__('Forecast')}
                        description={
                            isMobile
                                ? undefined
                                : __(
                                      'How you are going to be, from what you know and what you usually spend. The more you make concrete, the more reliable it is.',
                                  )
                        }
                        className={
                            isMobile ? 'flex-nowrap items-center' : undefined
                        }
                        actions={
                            isMobile ? (
                                <div className="flex items-center gap-2">
                                    {!isEmpty(forecast) && (
                                        <ForecastStartOverMenu
                                            className="size-10 rounded-full"
                                            onStartedOver={
                                                reviewState.onStartedOver
                                            }
                                        />
                                    )}
                                    <AddButton mobile />
                                </div>
                            ) : (
                                <div className="flex flex-wrap items-center gap-2">
                                    <AddButton />
                                    <ForecastHorizonPicker
                                        horizon={forecast.horizon}
                                        accountId={
                                            forecast.scope === 'account'
                                                ? (forecast.account?.id ?? null)
                                                : forecast.scope
                                        }
                                    />
                                    {!isEmpty(forecast) && (
                                        <ForecastStartOverMenu
                                            onStartedOver={
                                                reviewState.onStartedOver
                                            }
                                        />
                                    )}
                                </div>
                            )
                        }
                    />
                    {isEmpty(forecast) ? (
                        <Card>
                            <CardContent>
                                <EmptyState>
                                    <EmptyStateTitle>
                                        {__('No accounts to forecast')}
                                    </EmptyStateTitle>
                                    <EmptyStateDescription>
                                        {forecast.accountChoices.length > 0
                                            ? __(
                                                  'None of your accounts is in the forecast: credit cards, loans and properties are left out unless you include them. Tick one to see how its balance is going to evolve.',
                                              )
                                            : __(
                                                  'The forecast covers the accounts of this space that are not archived. Add one to see how its balance is going to evolve.',
                                              )}
                                    </EmptyStateDescription>
                                    {forecast.accountChoices.length > 0 ? (
                                        <ForecastAccountChoices
                                            choices={forecast.accountChoices}
                                        />
                                    ) : (
                                        <Button asChild variant="outline">
                                            <Link href={accountsList()}>
                                                {__('Go to accounts')}
                                            </Link>
                                        </Button>
                                    )}
                                </EmptyState>
                            </CardContent>
                        </Card>
                    ) : isMobile ? (
                        <MobileForecastContent
                            key={`${forecastView(forecast)}:${forecast.horizon}`}
                            forecast={forecast}
                            simulation={simulation}
                            reviewPrompt={reviewState.prompt}
                            invitation={reviewState.invitation}
                            newSuggestionCount={newSuggestionCount}
                            onOpenReview={reviewState.openAt}
                        />
                    ) : forecast.scope !== 'account' ? (
                        <ForecastAllContent
                            key={`${forecast.scope}:${forecast.horizon}`}
                            forecast={forecast}
                            simulation={simulation}
                            reviewPrompt={reviewState.prompt}
                            invitation={reviewState.invitation}
                            newSuggestionCount={newSuggestionCount}
                            onOpenReview={reviewState.openAt}
                        />
                    ) : (
                        <ForecastContent
                            key={`${forecast.account.id}:${forecast.horizon}`}
                            forecast={forecast}
                            simulation={simulation}
                            reviewPrompt={reviewState.prompt}
                            invitation={reviewState.invitation}
                            newSuggestionCount={newSuggestionCount}
                            onOpenReview={reviewState.openAt}
                        />
                    )}
                    {!isEmpty(forecast) && (
                        <ForecastReviewDialog
                            open={reviewState.open}
                            onOpenChange={reviewState.onOpenChange}
                            onSaved={reviewState.onSaved}
                            isPro={forecast.isPro}
                            review={review}
                            initialStep={reviewState.step}
                            defaultAccountId={
                                forecast.scope !== 'account'
                                    ? (forecast.alert.accountId ??
                                      forecast.accounts[0].id)
                                    : forecast.account.id
                            }
                        />
                    )}
                </div>
            </EditorBoundary>
        </AppSidebarLayout>
    );
}
