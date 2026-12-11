import {
    unknownBroker,
    type BrokerImport,
} from '@/lib/broker-imports/broker-import';
import { brokerMemoryInUse } from '@/lib/broker-imports/broker-memory';
import { type Account } from '@/types/account';
import { __ } from '@/utils/i18n';
import {
    CriptanFileNotice,
    CriptanPreview,
    CriptanSummaryStrip,
    ImportStepBrokerCriptan,
} from './import-step-broker-criptan';
import {
    ImportStepBrokerMyInvestorCash,
    ImportStepBrokerMyInvestorSecurities,
    MyInvestorCashFileNotice,
    MyInvestorCashSummaryStrip,
    MyInvestorSecuritiesFileNotice,
    MyInvestorSecuritiesPreview,
    MyInvestorSecuritiesSummaryStrip,
} from './import-step-broker-myinvestor';
import {
    ImportStepBrokerMyInvestorFund,
    MyInvestorFundFileNotice,
    MyInvestorFundPreview,
    MyInvestorFundSummaryStrip,
} from './import-step-broker-myinvestor-fund';
import {
    ImportStepBrokerTradeRepublic,
    TradeRepublicFileNotice,
    TradeRepublicPortfolioPreview,
    TradeRepublicSummaryStrip,
} from './import-step-broker-trade-republic';

/*
 * The broker's own pieces of the import drawer. The drawer hands over the
 * recognised file and these pick what that broker shows; a new broker adds a
 * case to each.
 */

interface ImportStepBrokerProps {
    broker: BrokerImport;
    accounts: Account[];
    onBrokerChange: (broker: BrokerImport) => void;
    onNext: () => void;
    onBack: () => void;
}

/** The step that replaces the column mapping for a broker file. */
export function ImportStepBroker({
    broker,
    onBrokerChange,
    ...props
}: ImportStepBrokerProps) {
    switch (broker.kind) {
        case 'trade_republic':
            return (
                <ImportStepBrokerTradeRepublic
                    broker={broker}
                    onPlanChange={(plan) => onBrokerChange({ ...broker, plan })}
                    {...props}
                />
            );
        case 'myinvestor_cash':
            return (
                <ImportStepBrokerMyInvestorCash
                    broker={broker}
                    onPlanChange={(plan) => onBrokerChange({ ...broker, plan })}
                    {...props}
                />
            );
        case 'myinvestor_securities':
            return (
                <ImportStepBrokerMyInvestorSecurities
                    broker={broker}
                    onPlanChange={(plan) => onBrokerChange({ ...broker, plan })}
                    {...props}
                />
            );
        case 'criptan':
            return (
                <ImportStepBrokerCriptan
                    broker={broker}
                    onPlanChange={(plan) => onBrokerChange({ ...broker, plan })}
                    {...props}
                />
            );
        case 'myinvestor_fund':
            return (
                <ImportStepBrokerMyInvestorFund
                    broker={broker}
                    onPlanChange={(plan) => onBrokerChange({ ...broker, plan })}
                    {...props}
                />
            );
        default:
            return unknownBroker(broker);
    }
}

/** What the upload step says under a recognised file. */
export function BrokerFileNotice({ broker }: { broker: BrokerImport }) {
    switch (broker.kind) {
        case 'trade_republic':
            return <TradeRepublicFileNotice broker={broker} />;
        case 'myinvestor_cash':
            return <MyInvestorCashFileNotice broker={broker} />;
        case 'myinvestor_securities':
            return <MyInvestorSecuritiesFileNotice broker={broker} />;
        case 'criptan':
            return <CriptanFileNotice broker={broker} />;
        case 'myinvestor_fund':
            return <MyInvestorFundFileNotice broker={broker} />;
        default:
            return unknownBroker(broker);
    }
}

/** The strip the preview opens with for a broker file. */
export function BrokerImportSummary({ broker }: { broker: BrokerImport }) {
    switch (broker.kind) {
        case 'trade_republic':
            return <TradeRepublicSummaryStrip broker={broker} />;
        case 'myinvestor_cash':
            return <MyInvestorCashSummaryStrip broker={broker} />;
        case 'myinvestor_securities':
            return <MyInvestorSecuritiesSummaryStrip broker={broker} />;
        case 'criptan':
            return <CriptanSummaryStrip broker={broker} />;
        case 'myinvestor_fund':
            return <MyInvestorFundSummaryStrip broker={broker} />;
        default:
            return unknownBroker(broker);
    }
}

interface BrokerPortfolioPreviewProps {
    broker: BrokerImport;
    isImporting: boolean;
    onBack: () => void;
    onConfirm: () => void;
}

/**
 * The preview of an import that only writes a portfolio's daily balances,
 * for a broker file `brokerImportsPortfolioOnly` says so of. Null for a file
 * that never imports that way.
 */
export function BrokerPortfolioPreview({
    broker,
    ...props
}: BrokerPortfolioPreviewProps) {
    switch (broker.kind) {
        case 'trade_republic':
            return <TradeRepublicPortfolioPreview broker={broker} {...props} />;
        case 'myinvestor_securities':
            return <MyInvestorSecuritiesPreview broker={broker} {...props} />;
        case 'criptan':
            return <CriptanPreview broker={broker} {...props} />;
        case 'myinvestor_fund':
            return <MyInvestorFundPreview broker={broker} {...props} />;
        case 'myinvestor_cash':
            return null;
        default:
            return unknownBroker(broker);
    }
}

/** The broker step's heading: it says so when the accounts are last time's. */
export function brokerStepInfo(broker: BrokerImport): {
    title: string;
    description: string;
} {
    const { title, description } = firstImportStepInfo(broker);

    return brokerMemoryInUse(broker)
        ? {
              title,
              description: __(
                  'We recognised the file and the accounts from last time',
              ),
          }
        : { title, description };
}

function firstImportStepInfo(broker: BrokerImport): {
    title: string;
    description: string;
} {
    switch (broker.kind) {
        case 'trade_republic':
            return {
                title: __('Trade Republic accounts'),
                description: __(
                    'The file carries cash and securities: we keep them in two accounts',
                ),
            };
        case 'myinvestor_cash':
            return {
                title: __('MyInvestor current account'),
                description: __(
                    'We keep its transactions and each day’s balance in one account',
                ),
            };
        case 'myinvestor_securities':
            return {
                title: __('MyInvestor portfolio'),
                description: __(
                    'We keep what was invested day by day in an investment account',
                ),
            };
        case 'criptan':
            return {
                title: __('Criptan portfolio'),
                description: __(
                    'We keep what was invested and what your crypto was worth, day by day, in an investment account',
                ),
            };
        case 'myinvestor_fund':
            return {
                title: __('MyInvestor fund'),
                description: __(
                    'We keep what was invested day by day and what the fund is worth today, in its own investment account',
                ),
            };
        default:
            return unknownBroker(broker);
    }
}
