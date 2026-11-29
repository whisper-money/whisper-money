import { BankLogo } from '@/components/bank-logo';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { Fragment } from 'react';

const BRANDS = {
    tradeRepublic: 'Trade Republic',
    myInvestor: 'MyInvestor',
    indexaCapital: 'Indexa Capital',
} as const;

type BrandKey = keyof typeof BRANDS;

// The ring takes the FeatureCard background so overlapping logos read as cut out.
// Earlier logos sit on top, so the TR monogram is never covered.
const LOGO_CLASS =
    'relative size-6 shrink-0 rounded-full ring-2 ring-[#FDFDFC] dark:ring-[#161615]';

/**
 * Splits the translated sentence on its brand placeholders so each brand
 * can be emphasised while the sentence stays one translatable string.
 */
function sentenceParts(sentence: string): (string | BrandKey)[] {
    return sentence
        .split(/:(tradeRepublic|myInvestor|indexaCapital)\b/)
        .filter((part) => part !== '');
}

function isBrandKey(part: string): part is BrandKey {
    return Object.hasOwn(BRANDS, part);
}

/**
 * The line at the foot of the landing's "Import in Seconds" card that names
 * the brokers and robo-advisors Whisper Money also brings in.
 */
export function BrokerLogosLine() {
    const sentence = __('Also :tradeRepublic, :myInvestor and :indexaCapital');

    return (
        <div
            data-testid="broker-logos-line"
            className="flex items-center gap-3 border-t border-[#e3e3e0] px-6 py-4 dark:border-[#3E3E3A]"
        >
            <div className="flex shrink-0 -space-x-1.5" aria-hidden="true">
                <span
                    className={cn(
                        LOGO_CLASS,
                        'z-30 flex items-center justify-center bg-[#1b1b18] text-[10px] font-bold text-white dark:bg-[#EDEDEC] dark:text-[#1b1b18]',
                    )}
                >
                    TR
                </span>
                <BankLogo
                    src="/images/banks/logos/myinvestor.png"
                    className={cn(LOGO_CLASS, 'z-20 bg-white')}
                    fallback="empty"
                />
                <BankLogo
                    src="/images/banks/logos/indexa-capital.jpg"
                    className={cn(LOGO_CLASS, 'z-10 bg-white')}
                    fallback="empty"
                />
            </div>
            <p className="text-[13px] text-pretty text-[#706f6c] dark:text-[#A1A09A]">
                {sentenceParts(sentence).map((part, index) =>
                    isBrandKey(part) ? (
                        <span
                            key={index}
                            className="font-medium text-[#1b1b18] dark:text-[#EDEDEC]"
                        >
                            {BRANDS[part]}
                        </span>
                    ) : (
                        <Fragment key={index}>{part}</Fragment>
                    ),
                )}
            </p>
        </div>
    );
}
