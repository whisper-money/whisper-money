import { index as forecastIndex } from '@/actions/App/Http/Controllers/ForecastController';
import { useForecastEditor } from '@/components/forecast/forecast-editor';
import { Button } from '@/components/ui/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuGroup,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { listOf, trendLabel } from '@/lib/forecast/format';
import { cn } from '@/lib/utils';
import { formatAccountType } from '@/types/account';
import {
    type ForecastAccountTab,
    type ForecastHorizon,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import {
    CheckIcon,
    ChevronDownIcon,
    CreditCardIcon,
    SlidersHorizontalIcon,
} from 'lucide-react';

const GROUP_LABEL =
    'px-2.5 pt-2.5 pb-1 text-[11px] font-semibold tracking-[0.06em] text-muted-foreground uppercase';

interface ForecastAccountTabsProps {
    accounts: ForecastAccountTab[];
    /** The account shown, or `mine` for "Available money" and `all` for "All accounts". */
    selectedId: string;
    horizon: ForecastHorizon;
    /** Sizes the trigger where it sits, as the phone's row with the horizon. */
    className?: string;
}

/**
 * The account filter, on a computer and on a phone: a menu with "Available
 * money" (the day-to-day money, without the projection-only accounts) and
 * "All accounts", then the accounts the forecast covers (the ones it warns
 * about, then the projection-only ones), each with its type, trend and
 * warning, and the way to choose the accounts. Picking one shows it, as the
 * URL says.
 */
export function ForecastAccountTabs({
    accounts,
    selectedId,
    horizon,
    className,
}: ForecastAccountTabsProps) {
    const editor = useForecastEditor();
    const { formatAmount } = useFormatAmount();
    const selected = accounts.find((account) => account.id === selectedId);
    const alertCount = accounts.filter((account) => account.hasAlert).length;
    const spending = accounts.filter((account) => !account.projectionOnly);
    const projectionOnly = accounts.filter((account) => account.projectionOnly);
    const spendingNames = spending.map((account) => account.name).join(', ');
    const triggerLabel =
        selected?.name ??
        (selectedId === 'mine' ? __('Available money') : __('All accounts'));
    const show = (account: string) =>
        router.visit(forecastIndex({ query: { account, horizon } }).url, {
            preserveScroll: true,
        });
    const hint = (account: ForecastAccountTab): string =>
        [
            formatAccountType(account.type),
            trendLabel(
                account.trend,
                (amount) =>
                    formatAmount(amount, account.currencyCode, {
                        fractionDigits: 0,
                    }),
                true,
            ),
            account.projectionOnly ? __('projection only') : null,
        ]
            .filter((part) => part !== null)
            .join(' · ');
    const option = (account: ForecastAccountTab) => (
        <AccountOption
            key={account.id}
            name={account.name}
            hint={hint(account)}
            selected={account.id === selectedId}
            hasAlert={account.hasAlert}
            onSelect={() => show(account.id)}
            dataTest={`forecast-tab-${account.id}`}
        />
    );

    return (
        <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
                <Button
                    variant="outline"
                    className={cn(
                        'h-10 min-w-[260px] justify-start gap-2.5 self-start rounded-md px-3',
                        className,
                    )}
                    data-test="forecast-account-filter"
                >
                    <CreditCardIcon className="text-muted-foreground" />
                    <span className="min-w-0 flex-1 truncate text-left">
                        <span className="font-medium">{triggerLabel}</span>
                        {selectedId === 'mine' && spendingNames !== '' && (
                            <span className="hidden font-normal text-muted-foreground sm:inline">
                                {` · ${spendingNames}`}
                            </span>
                        )}
                    </span>
                    {selected?.hasAlert && <AlertDot />}
                    {!selected && alertCount > 0 && (
                        <span
                            className="rounded-full bg-warning/10 px-2 py-0.5 text-xs font-medium whitespace-nowrap text-warning dark:bg-warning/20"
                            data-test="forecast-account-filter-alerts"
                        >
                            {alertCount === 1
                                ? __('1 warning')
                                : __(':count warnings', {
                                      count: alertCount,
                                  })}
                        </span>
                    )}
                    <ChevronDownIcon className="text-muted-foreground" />
                </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
                align="start"
                sideOffset={6}
                className="flex max-h-(--radix-dropdown-menu-content-available-height) w-[340px] max-w-[calc(100vw-2rem)] flex-col overflow-hidden rounded-[10px] p-1 shadow-[0_12px_32px_rgba(0,0,0,0.12)]"
                data-test="forecast-account-menu"
            >
                <div className="flex min-h-0 flex-col overflow-y-auto">
                    {(selectedId === 'mine' ||
                        (spending.length > 0 && projectionOnly.length > 0)) && (
                        <AccountOption
                            name={__('Available money')}
                            hint={spendingNames}
                            selected={selectedId === 'mine'}
                            hasAlert={false}
                            onSelect={() => show('mine')}
                            dataTest="forecast-tab-mine"
                        />
                    )}
                    <AccountOption
                        name={__('All accounts')}
                        hint={allAccountsHint(accounts.length, alertCount)}
                        selected={selectedId === 'all'}
                        hasAlert={false}
                        onSelect={() => show('all')}
                        dataTest="forecast-tab-all"
                    />
                    {spending.length > 0 && (
                        <DropdownMenuGroup>
                            <DropdownMenuLabel className={GROUP_LABEL}>
                                {__('Your accounts')}
                            </DropdownMenuLabel>
                            {spending.map(option)}
                        </DropdownMenuGroup>
                    )}
                    {projectionOnly.length > 0 && (
                        <DropdownMenuGroup>
                            <DropdownMenuLabel className={GROUP_LABEL}>
                                {__('Projection only')}
                            </DropdownMenuLabel>
                            {projectionOnly.map(option)}
                        </DropdownMenuGroup>
                    )}
                </div>
                {editor && (
                    <>
                        <DropdownMenuSeparator className="mx-0 shrink-0" />
                        <DropdownMenuItem
                            className="min-h-10 shrink-0 gap-2.5 rounded-sm px-2.5 py-1.5 text-muted-foreground focus:text-muted-foreground"
                            onSelect={() => editor.open({ kind: 'accounts' })}
                            data-test="forecast-choose-accounts"
                        >
                            <SlidersHorizontalIcon />
                            {__('Choose which accounts go into the forecast')}
                        </DropdownMenuItem>
                    </>
                )}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

/** "5 accounts · 1 with a warning", or just the count when none warns. */
function allAccountsHint(accountCount: number, alertCount: number): string {
    const accountsPart =
        accountCount === 1
            ? __('1 account')
            : __(':count accounts', { count: accountCount });

    if (alertCount === 0) {
        return accountsPart;
    }

    const alertsPart =
        alertCount === 1
            ? __('1 with a warning')
            : __(':count with a warning', { count: alertCount });

    return `${accountsPart} · ${alertsPart}`;
}

function AlertDot() {
    return (
        <span
            role="img"
            aria-label={__('has a warning')}
            className="size-2 shrink-0 rounded-full bg-warning"
        />
    );
}

function AccountOption({
    name,
    hint,
    selected,
    hasAlert,
    onSelect,
    dataTest,
}: {
    name: string;
    hint: string;
    selected: boolean;
    hasAlert: boolean;
    onSelect: () => void;
    dataTest: string;
}) {
    return (
        <DropdownMenuItem
            className={cn(
                'min-h-10 gap-2.5 rounded-sm px-2.5 py-1.5 text-foreground focus:bg-muted',
                selected && 'bg-muted',
            )}
            role="menuitemradio"
            aria-checked={selected}
            onSelect={selected ? undefined : onSelect}
            data-test={dataTest}
        >
            <span className="flex size-4 shrink-0">
                {selected && (
                    <CheckIcon
                        className="text-foreground"
                        strokeWidth={2.25}
                        aria-hidden
                    />
                )}
            </span>
            <span className="flex min-w-0 flex-1 flex-col gap-px">
                <span className={cn('truncate', selected && 'font-semibold')}>
                    {name}
                </span>
                <span className="text-xs text-muted-foreground">{hint}</span>
            </span>
            {hasAlert && (
                <span className="flex shrink-0 items-center gap-1.5 text-xs text-warning">
                    <AlertDot />
                    {__('Alert')}
                </span>
            )}
        </DropdownMenuItem>
    );
}

/**
 * Under the filter on "Available money": which accounts it leaves out and why,
 * "401(k) and Crypto are projection-only and not counted as money you can
 * spend". Nothing when none is left out.
 */
export function ProjectionOnlyNote({
    accounts,
    className,
}: {
    accounts: ForecastAccountTab[];
    className?: string;
}) {
    const locale = useLocale();
    const names = accounts
        .filter((account) => account.projectionOnly)
        .map((account) => account.name);

    if (names.length === 0) {
        return null;
    }

    return (
        <p
            className={cn('text-xs text-muted-foreground', className)}
            data-test="forecast-projection-only-note"
        >
            {names.length === 1
                ? __(
                      ':accounts is projection-only and not counted as money you can spend.',
                      { accounts: names[0] },
                  )
                : __(
                      ':accounts are projection-only and not counted as money you can spend.',
                      { accounts: listOf(names, locale) },
                  )}
        </p>
    );
}
