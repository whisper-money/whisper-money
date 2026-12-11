import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    chosenAccountId,
    portfolioAccountOptions,
} from '@/lib/broker-imports/broker-accounts';
import {
    fundInvested,
    fundLotTrades,
    myInvestorFundAccountName,
    myInvestorFundPayload,
    type MyInvestorFundImport,
    type MyInvestorFundPlan,
} from '@/lib/broker-imports/myinvestor-fund-import';
import { formatAccountType, type Account } from '@/types/account';
import { __ } from '@/utils/i18n';
import {
    accountChoiceFrom,
    AccountSelect,
    BrokerFileNoticeCard,
    BrokerStepFooter,
    BrokerWarning,
    firstDay,
    InvestedAndValueFields,
    Panel,
    PortfolioSummaryTiles,
    RememberedAccountsBox,
    ReplacesFromNote,
    useMonthRange,
    useRememberedAccounts,
} from './import-step-broker-parts';
import { PortfolioOperationsPreview } from './import-step-broker-portfolio-preview';

/** The fund's name while the user has not typed one, for the new account's label. */
function fundLabel(plan: MyInvestorFundPlan): string {
    return plan.fund.trim() || __('Fund');
}

/** Whether the file names no fund and none was typed: a new account would have no name. */
function missingFundName(broker: MyInvestorFundImport): boolean {
    return (
        broker.plan.portfolio.kind === 'create' &&
        broker.plan.fund.trim() === ''
    );
}

/**
 * A MyInvestor fund's gains file: which account keeps the fund, what was
 * invested and what it is worth today, which the file says.
 */
export function ImportStepBrokerMyInvestorFund({
    broker,
    accounts,
    onPlanChange,
    onNext,
    onBack,
}: {
    broker: MyInvestorFundImport;
    accounts: Account[];
    onPlanChange: (plan: MyInvestorFundPlan) => void;
    onNext: () => void;
    onBack: () => void;
}) {
    const { file, plan } = broker;
    const portfolioOptions = portfolioAccountOptions(accounts);
    const portfolioAccount = portfolioOptions.find(
        (account) => account.id === chosenAccountId(plan.portfolio),
    );
    const otherHolderAccount = portfolioOptions.find(
        (account) => account.id === broker.otherHolderLink?.accountId,
    );
    const { remembered, showPickers, change } = useRememberedAccounts(
        broker,
        portfolioAccount !== undefined,
    );
    // Going on from last time, only the days since are written.
    const replacesFrom = firstDay(
        myInvestorFundPayload(broker).map((balance) => ({
            date: balance.balance_date,
        })),
    );

    return (
        <div className="flex flex-col gap-4">
            {!showPickers && remembered && portfolioAccount && (
                <RememberedAccountsBox
                    importedAt={remembered.lastImportedAt}
                    accounts={[{ name: portfolioAccount.name }]}
                    onChange={change}
                />
            )}
            <Panel
                title={
                    file.isin
                        ? __('Fund :isin', { isin: file.isin })
                        : __('Investment fund')
                }
                tag={__(':count purchases', { count: file.lots.length })}
                hint={__(
                    'Each purchase adds to what was invested on its day. Today the fund is worth what its purchases are worth in the file.',
                )}
            >
                {!file.isin && (
                    <div className="flex flex-col gap-2">
                        <Label htmlFor="broker-fund-name">
                            {__('Fund name or ISIN')}
                        </Label>
                        <Input
                            id="broker-fund-name"
                            value={plan.fund}
                            placeholder="ES0000000000"
                            onChange={(event) =>
                                onPlanChange({
                                    ...plan,
                                    fund: event.target.value,
                                })
                            }
                        />
                        <p className="text-xs text-muted-foreground">
                            {__(
                                "The file name doesn't say which fund this is: the new account is named after what you type.",
                            )}
                        </p>
                    </div>
                )}
                {showPickers ? (
                    <AccountSelect
                        id="broker-portfolio-account"
                        value={plan.portfolio}
                        accounts={portfolioOptions}
                        createLabel={__('Create “:name” · :type', {
                            name: myInvestorFundAccountName(fundLabel(plan)),
                            type: formatAccountType('investment'),
                        })}
                        replacesFrom={replacesFrom}
                        parse={accountChoiceFrom}
                        onChange={(portfolio) =>
                            onPlanChange({ ...plan, portfolio })
                        }
                    />
                ) : (
                    <ReplacesFromNote replacesFrom={replacesFrom} />
                )}
                <InvestedAndValueFields
                    invested={fundInvested(file)}
                    currentValue={plan.currentValue}
                    currencyCode={file.currency}
                    hint={__(
                        'From the file: what its purchases were worth when you downloaded it. Change it if MyInvestor shows another figure.',
                    )}
                    remembered={remembered}
                    onCurrentValueChange={(currentValue) =>
                        onPlanChange({ ...plan, currentValue })
                    }
                />
            </Panel>

            {otherHolderAccount && plan.portfolio.kind === 'create' && (
                <BrokerWarning>
                    {__(
                        "This fund already went into “:account”, but this file doesn't continue it: it may be another holder's, or units were sold since. It goes to a new account; pick that one above if it's the same.",
                        { account: otherHolderAccount.name },
                    )}
                </BrokerWarning>
            )}

            <BrokerStepFooter
                kind={broker.kind}
                onBack={onBack}
                onNext={onNext}
                nextDisabled={file.lots.length === 0 || missingFundName(broker)}
            />
        </div>
    );
}

/** What the upload step says under a MyInvestor fund's gains file. */
export function MyInvestorFundFileNotice({
    broker,
}: {
    broker: MyInvestorFundImport;
}) {
    const dates = broker.file.lots.map((lot) => lot.date).sort();
    const range = useMonthRange(dates[0] ?? null, dates.at(-1) ?? null);

    return (
        <BrokerFileNoticeCard
            kind={broker.kind}
            badge="MI"
            title={
                broker.file.isin
                    ? __('MyInvestor fund :isin', { isin: broker.file.isin })
                    : __('MyInvestor fund gains and losses')
            }
        >
            {__(
                ":count purchases, :range. No column mapping needed: you'll choose the account next.",
                { count: broker.file.lots.length, range },
            )}
        </BrokerFileNoticeCard>
    );
}

/** The strip above the preview: where the fund will stand. */
export function MyInvestorFundSummaryStrip({
    broker,
}: {
    broker: MyInvestorFundImport;
}) {
    return (
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
            <PortfolioSummaryTiles
                invested={fundInvested(broker.file)}
                currentValue={broker.plan.currentValue}
                currencyCode={broker.file.currency}
            />
        </div>
    );
}

/** The preview of a fund file: its purchases, for reference. */
export function MyInvestorFundPreview({
    broker,
    ...props
}: {
    broker: MyInvestorFundImport;
    isImporting: boolean;
    onBack: () => void;
    onConfirm: () => void;
}) {
    return (
        <PortfolioOperationsPreview
            orders={fundLotTrades(broker.file, fundLabel(broker.plan))}
            summary={<MyInvestorFundSummaryStrip broker={broker} />}
            footnote={__(
                'For reference only: this file brings no transactions. Importing it writes what the fund was worth each day.',
            )}
            {...props}
        />
    );
}
