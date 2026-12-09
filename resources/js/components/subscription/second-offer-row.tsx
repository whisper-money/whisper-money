import { StepBadge, StepSectionLabel } from '@/components/onboarding/step-list';
import { UpgradeDialog } from '@/components/subscription/upgrade-dialog';
import { AiSparkleIcon } from '@/components/ui/ai-sparkle-icon';
import { AmountDisplay } from '@/components/ui/amount-display';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { type SecondOffer } from '@/hooks/use-second-offer';
import { type SecondOfferBacklog } from '@/types';
import { __ } from '@/utils/i18n';
import { X } from 'lucide-react';
import { useEffect } from 'react';

/**
 * The plan, offered once more to a free user who has been categorizing by
 * hand: a row above the first transaction naming how many still wait, with a
 * button that opens the upgrade dialog. It never opens anything by itself
 * and covers nothing; `useSecondOffer` decides when it appears.
 */
export function SecondOfferRow({ offer }: { offer: SecondOffer }) {
    const { count, recent } = offer.backlog;
    const { recordImpression } = offer;

    // Stamped once it is on screen, not when it was decided: a row that never
    // painted must not spend the one chance. Latched in the hook.
    useEffect(() => recordImpression(), [recordImpression]);

    const isSingle = count === 1;

    return (
        <>
            {/* On a phone the button drops under the copy, so the copy keeps
                the row's width and the close button stays top right. */}
            <div className="flex items-start gap-3 px-4 py-2.5 sm:items-center">
                <AiSparkleIcon className="mt-0.5 size-4 shrink-0 sm:mt-0" />
                <div className="flex min-w-0 flex-1 flex-col items-start gap-2 sm:flex-row sm:items-center sm:gap-3">
                    <p className="min-w-0 text-sm sm:flex-1">
                        {__(
                            isSingle
                                ? ':count uncategorized · AI sorts it in a minute'
                                : ':count uncategorized · AI sorts them in a minute',
                            { count },
                        )}
                    </p>
                    <Button
                        size="sm"
                        variant="secondary"
                        onClick={offer.openDialog}
                        className="shrink-0"
                    >
                        {__(isSingle ? 'Sort it with AI' : 'Sort them with AI')}
                    </Button>
                </div>
                <Button
                    size="icon-sm"
                    variant="ghost"
                    onClick={offer.dismiss}
                    aria-label={__('Dismiss')}
                    className="-my-1 shrink-0 text-muted-foreground sm:my-0"
                >
                    <X />
                </Button>
            </div>
            <UpgradeDialog
                open={offer.dialogOpen}
                onOpenChange={offer.setDialogOpen}
                source="second_offer"
                uncategorizedCount={count}
            >
                {recent.length > 0 ? (
                    <WaitingForACategory movements={recent} />
                ) : undefined}
            </UpgradeDialog>
        </>
    );
}

/**
 * The user's own latest uncategorized movements, as they are now. Nothing is
 * guessed for them: the AI only runs once the plan (and the consent its
 * checkout grants) is in place, so the preview only shows what is waiting.
 */
function WaitingForACategory({
    movements,
}: {
    movements: SecondOfferBacklog['recent'];
}) {
    return (
        <div className="flex flex-col">
            <StepSectionLabel>{__('Waiting for a category')}</StepSectionLabel>
            <Card size="flush">
                <ul className="flex flex-col divide-y">
                    {movements.map((movement) => (
                        <li
                            key={movement.id}
                            className="flex items-center justify-between gap-3 px-3.5 py-3"
                        >
                            <span className="flex min-w-0 flex-col gap-0.5">
                                <span className="truncate text-sm font-medium">
                                    {movement.description}
                                </span>
                                <AmountDisplay
                                    amountInCents={movement.amount}
                                    currencyCode={movement.currency_code}
                                    className="text-[13px] text-muted-foreground"
                                />
                            </span>
                            <StepBadge>{__('Needs a category')}</StepBadge>
                        </li>
                    ))}
                </ul>
            </Card>
        </div>
    );
}
