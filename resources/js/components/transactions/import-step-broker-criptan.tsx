import { type CompactRow } from '@/components/transactions/import-step-preview';
import { AmountDisplay } from '@/components/ui/amount-display';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    chosenAccountId,
    portfolioAccountOptions,
} from '@/lib/broker-imports/broker-accounts';
import { unknownMovements } from '@/lib/broker-imports/criptan';
import {
    CRIPTAN_ACCOUNT_NAME,
    criptanHoldingsToday,
    criptanOperations,
    criptanSummary,
    criptanToday,
    type CriptanHolding,
    type CriptanImport,
    type CriptanOperation,
    type CriptanPlan,
} from '@/lib/broker-imports/criptan-import';
import { formatAccountType, type Account } from '@/types/account';
import { toMinorUnits } from '@/utils/currency';
import { formatDateMedium } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { Info } from 'lucide-react';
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

/** "0.56158809 BTC", at most eight decimals and none trailing. */
function quantityLabel(quantity: number, asset: string, locale: string) {
    const amount = new Intl.NumberFormat(locale, {
        maximumFractionDigits: 8,
    }).format(quantity);

    return `${amount} ${asset}`;
}

function priceLabel(
    holding: CriptanHolding,
    price: string,
    locale: string,
): string {
    const { priceSource, asset } = holding;

    switch (priceSource.kind) {
        case 'market':
            return __(':price per :asset, today', { price, asset });
        case 'file':
            return __(":price per :asset, the file's last price (:date)", {
                price,
                asset,
                date: formatDateMedium(priceSource.date, locale),
            });
        default:
            return __('No price for :asset in the file', { asset });
    }
}

function HoldingLine({
    holding,
    currencyCode,
}: {
    holding: CriptanHolding;
    currencyCode: string;
}) {
    const locale = useLocale();
    const { formatAmount, maskAmount } = useFormatAmount();
    const price = formatAmount(
        toMinorUnits(holding.price, currencyCode),
        currencyCode,
    );

    return (
        <li className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
            <span className="font-medium">
                {maskAmount(
                    quantityLabel(holding.quantity, holding.asset, locale),
                )}
            </span>
            <span className="text-xs text-muted-foreground">
                {priceLabel(holding, price, locale)}
                {' · '}
                <AmountDisplay
                    amountInCents={holding.valueMinor}
                    currencyCode={currencyCode}
                />
            </span>
        </li>
    );
}

/**
 * Criptan's file: which account keeps the portfolio, what was invested, and
 * what the holdings are worth today.
 */
export function ImportStepBrokerCriptan({
    broker,
    accounts,
    onPlanChange,
    onNext,
    onBack,
}: {
    broker: CriptanImport;
    accounts: Account[];
    onPlanChange: (plan: CriptanPlan) => void;
    onNext: () => void;
    onBack: () => void;
}) {
    const { file, plan } = broker;
    const holdings = criptanHoldingsToday(broker);
    const today = criptanToday(broker);
    const unknown = unknownMovements(file);
    const portfolioOptions = portfolioAccountOptions(accounts);
    const portfolioAccount = portfolioOptions.find(
        (account) => account.id === chosenAccountId(plan.portfolio),
    );
    const { remembered, showPickers, change } = useRememberedAccounts(
        broker,
        portfolioAccount !== undefined,
    );
    const replacesFrom = firstDay(file.rows);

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
                title={__('Crypto portfolio')}
                tag={__(':count movements', { count: file.rows.length })}
                hint={__('Your coins, Savings and Earn included.')}
            >
                {showPickers ? (
                    <AccountSelect
                        id="broker-portfolio-account"
                        value={plan.portfolio}
                        accounts={portfolioOptions}
                        createLabel={__('Create “:name” · :type', {
                            name: CRIPTAN_ACCOUNT_NAME,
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
                {holdings.length > 0 && (
                    <ul className="flex flex-col gap-1 text-sm">
                        {holdings.map((holding) => (
                            <HoldingLine
                                key={holding.asset}
                                holding={holding}
                                currencyCode={file.currency}
                            />
                        ))}
                    </ul>
                )}
                <InvestedAndValueFields
                    invested={today.investedMinor}
                    currentValue={plan.currentValue ?? today.valueMinor}
                    currencyCode={file.currency}
                    hint={__(
                        'Worked out from your holdings at the price above. If it doesn’t match Criptan, type the total value Criptan shows.',
                    )}
                    remembered={remembered}
                    onCurrentValueChange={(currentValue) =>
                        onPlanChange({ ...plan, currentValue })
                    }
                />
                <p className="flex items-start gap-2 text-xs text-muted-foreground">
                    <Info className="mt-px size-3.5 shrink-0" />
                    {__(
                        'Invested is the money you put in minus what you took out. Rewards from Savings and Earn count as gains, and moving crypto between your Criptan wallets changes nothing. Past days are valued at the latest price in the file by then.',
                    )}
                </p>
            </Panel>

            {unknown > 0 && (
                <BrokerWarning>
                    {unknown === 1
                        ? __(
                              "1 movement is of a type we don't know yet, so it's left out. If what you hold doesn't match Criptan, tell us.",
                          )
                        : __(
                              ":count movements are of a type we don't know yet, so they're left out. If what you hold doesn't match Criptan, tell us.",
                              { count: unknown },
                          )}
                </BrokerWarning>
            )}

            <BrokerStepFooter
                kind={broker.kind}
                onBack={onBack}
                onNext={onNext}
            />
        </div>
    );
}

/** What the upload step says under a Criptan file. */
export function CriptanFileNotice({ broker }: { broker: CriptanImport }) {
    const { movements, from, to } = criptanSummary(broker.file);
    const range = useMonthRange(from, to);

    return (
        <BrokerFileNoticeCard
            kind={broker.kind}
            badge="CR"
            title={__('This is a Criptan movements export')}
        >
            {__(
                ":count movements, :range. No column mapping needed: you'll choose the account next.",
                { count: movements, range },
            )}
        </BrokerFileNoticeCard>
    );
}

/** The strip above the preview: where the portfolio will stand. */
export function CriptanSummaryStrip({ broker }: { broker: CriptanImport }) {
    const today = criptanToday(broker);

    return (
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
            <PortfolioSummaryTiles
                invested={today.investedMinor}
                currentValue={broker.plan.currentValue ?? today.valueMinor}
                currencyCode={broker.file.currency}
            />
        </div>
    );
}

function unknownOperation(kind: never): never {
    throw new Error(`Unknown Criptan operation: ${String(kind)}`);
}

function operationLabel(
    operation: CriptanOperation,
    locale: string,
    maskAmount: (formatted: string) => string,
): string {
    const what =
        operation.asset === null
            ? ''
            : maskAmount(
                  quantityLabel(operation.quantity, operation.asset, locale),
              );

    switch (operation.kind) {
        case 'fiat_in':
            return __('Deposit');
        case 'fiat_out':
            return __('Withdrawal');
        case 'buy':
            return __('Buy · :what', { what });
        case 'sell':
            return __('Sell · :what', { what });
        case 'crypto_in':
            return __('Received · :what', { what });
        case 'crypto_out':
            return __('Sent · :what', { what });
        case 'reward':
            return __('Rewards · :what', { what });
        default:
            return unknownOperation(operation.kind);
    }
}

/**
 * The preview of a Criptan file. It brings no transactions, so there is
 * nothing to pick: the movements are listed for reference, rewards added up
 * by month, and importing writes the portfolio's daily balances.
 */
export function CriptanPreview({
    broker,
    ...props
}: {
    broker: CriptanImport;
    isImporting: boolean;
    onBack: () => void;
    onConfirm: () => void;
}) {
    const locale = useLocale();
    const { maskAmount } = useFormatAmount();
    const rows: CompactRow[] = criptanOperations(broker.file).map(
        (operation) => ({
            key: operation.key,
            date: operation.date,
            description: operationLabel(operation, locale, maskAmount),
            amountInCents: operation.amountMinor,
            currencyCode: broker.file.currency,
        }),
    );

    return (
        <PortfolioOperationsPreview
            rows={rows}
            summary={<CriptanSummaryStrip broker={broker} />}
            footnote={__(
                'For reference only: this file brings no transactions. Importing it writes what the portfolio was worth each day.',
            )}
            {...props}
        />
    );
}
