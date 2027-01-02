import type { OtherBank, SyncedBank, SyncRound } from '@/lib/app-open-sync';
import { setTranslations } from '@/utils/i18n';
import {
    act,
    cleanup,
    fireEvent,
    render,
    screen,
} from '@testing-library/react';
import type { ReactNode } from 'react';
import { beforeEach, expect, it, vi } from 'vitest';
import english from '../../../../lang/en.json';
import { AppOpenSyncChip } from './app-open-sync-chip';

const sync = vi.hoisted(() => ({
    state: { round: null, isViewed: false } as {
        round: SyncRound | null;
        isViewed: boolean;
    },
    followAppOpenSync: vi.fn(),
    markSyncViewed: vi.fn(),
    takeSyncAnnouncement: vi.fn(() => false),
}));
const device = vi.hoisted(() => ({ isMobile: false, isPrivate: false }));
const shared = vi.hoisted(() => ({
    bankingConnections: undefined as { id: string }[] | undefined,
}));

vi.mock('@/lib/app-open-sync', async (importOriginal) => ({
    ...(await importOriginal<object>()),
    ...sync,
    useAppOpenSync: () => sync.state,
}));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => device.isMobile }));
vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: device.isPrivate }),
}));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));
vi.mock('@/components/ui/adaptive-popover', () => ({
    AdaptivePopover: ({
        trigger,
        open,
        onOpenChange,
        children,
    }: {
        trigger: ReactNode;
        open: boolean;
        onOpenChange: (open: boolean) => void;
        children: ReactNode;
    }) => (
        <>
            <div onClick={() => onOpenChange(!open)}>{trigger}</div>
            {open && <section>{children}</section>}
        </>
    ),
}));
vi.mock('@inertiajs/react', () => ({
    usePage: () => ({
        props: { auth: { user: { id: 'user-1' } }, ...shared },
    }),
    Link: ({ href, children }: { href: string; children: ReactNode }) => (
        <a href={href}>{children}</a>
    ),
}));

function bank(overrides: Partial<SyncedBank> = {}): SyncedBank {
    return {
        id: overrides.name ?? 'Alpha',
        name: 'Alpha',
        logo: null,
        state: 'done',
        brings_transactions: true,
        user_action: 'reconnect',
        new_transactions: 0,
        accounts: [
            {
                id: `${overrides.name ?? 'Alpha'}-account`,
                name: 'Payroll',
                currency: 'EUR',
                balance_before: 100000,
                balance_after: 100000,
            },
        ],
        ...overrides,
    };
}

const SILENT = bank({ name: 'Beta', state: 'no_answer', accounts: [] });
const BROKEN = bank({ name: 'Gamma', state: 'needs_user', accounts: [] });

function show(
    banks: SyncedBank[],
    count = 0,
    {
        state = 'finished' as SyncRound['state'],
        isViewed = false,
        others = [] as OtherBank[],
    } = {},
) {
    sync.state = {
        isViewed,
        round: {
            state,
            id: 'round-1',
            started_at: new Date().toISOString(),
            finished_at: state === 'finished' ? new Date().toISOString() : null,
            banks,
            others,
            transactions: {
                count,
                newest: count
                    ? [
                          {
                              id: 't1',
                              account_id: 'a1',
                              description: 'Groceries',
                              amount: -6420,
                              currency: 'EUR',
                              date: '2026-12-26',
                          },
                      ]
                    : [],
                url: count ? '/transactions?account_ids=a1' : null,
            },
        },
    };

    return render(<AppOpenSyncChip />);
}

const chip = () => screen.getByTestId('app-open-sync-chip');

beforeEach(() => {
    device.isMobile = false;
    device.isPrivate = false;
    shared.bankingConnections = undefined;
    setTranslations(english);
    vi.clearAllMocks();
});

it('draws nothing without a round', () => {
    sync.state = { round: null, isViewed: false };
    const { container } = render(<AppOpenSyncChip />);

    expect(container).toBeEmptyDOMElement();
    expect(sync.followAppOpenSync).toHaveBeenCalledWith('user-1');
});

/** A broker or an exchange: balances only, and credentials to renew. */
function broker(overrides: Partial<SyncedBank> = {}): SyncedBank {
    return bank({
        name: 'Broker',
        brings_transactions: false,
        user_action: 'update_credentials',
        ...overrides,
    });
}

const NEWS = bank({ new_transactions: 7 });
const WAITING = bank({ name: 'Beta', state: 'waiting' });

it.each([
    ['running', [NEWS, WAITING], 7, 'running', 'Updating1 of 2', '1 of 21/2'],
    ['news', [NEWS], 7, 'finished', '7 new', '7 new+7'],
    ['one', [NEWS], 1, 'finished', '1 new', '1 new+1'],
    ['nothing', [bank()], 0, 'finished', 'All up to date', 'Up to date'],
    [
        'news and a silent bank',
        [NEWS, SILENT],
        5,
        'finished',
        '5 new1 without an answer',
        '5 new+5',
    ],
    [
        'no news and a silent bank',
        [bank(), SILENT],
        0,
        'finished',
        'Nothing new1 without an answer',
        'Nothing new',
    ],
    [
        'a bank to reconnect',
        [bank(), BROKEN],
        0,
        'finished',
        'Nothing new1 to reconnect',
        'Nothing new',
    ],
    [
        'both',
        [bank(), SILENT, BROKEN],
        0,
        'finished',
        'Nothing new2 not updated',
        'Nothing new',
    ],
    [
        'balances and a silent bank',
        [broker(), SILENT],
        0,
        'finished',
        'Updated1 without an answer',
        'Updated',
    ],
    [
        'a silent broker alone',
        [broker({ state: 'no_answer', accounts: [] })],
        0,
        'finished',
        'Not updated1 without an answer',
        'Not updated',
    ],
    [
        'credentials to update',
        [bank(), broker({ state: 'needs_user' })],
        0,
        'finished',
        'Nothing new1 connection to review',
        'Nothing new',
    ],
] as const)('says %s', (_, banks, count, state, full, compact) => {
    const { unmount } = show([...banks], count, { state });
    expect(chip()).toHaveTextContent(full);
    unmount();

    device.isMobile = true;
    show([...banks], count, { state });
    expect(chip().textContent).toBe(compact);
});

it('turns quiet once viewed, and marks it on opening a result only', () => {
    const running = show([WAITING], 0, { state: 'running' });
    fireEvent.click(chip());
    expect(sync.markSyncViewed).not.toHaveBeenCalled();
    running.unmount();

    const result = show([NEWS], 7);
    fireEvent.click(chip());
    expect(sync.markSyncViewed).toHaveBeenCalled();
    result.unmount();

    show([NEWS], 7, { isViewed: true });
    expect(chip()).toHaveTextContent('Updated just now');
});

it('does not take for seen what a later round brings to the open panel', () => {
    const { rerender } = show([bank()], 0, { isViewed: true });
    fireEvent.click(chip());

    const round = sync.state.round!;
    sync.state = {
        isViewed: true,
        round: {
            ...round,
            finished_at: new Date(Date.now() + 60_000).toISOString(),
            transactions: { ...round.transactions, count: 3 },
        },
    };
    rerender(<AppOpenSyncChip />);

    expect(chip()).toHaveTextContent('3 new');
});

it('says how long ago it was, and never claims an update no bank gave', () => {
    vi.useFakeTimers();
    const { unmount } = show([bank()], 0, { isViewed: true });
    act(() => vi.advanceTimersByTime(5 * 60_000));
    expect(chip()).toHaveTextContent('Updated 5 minutes ago');
    unmount();
    vi.useRealTimers();

    show([SILENT], 0, { isViewed: true });
    expect(chip()).toHaveTextContent('1 without an answer');
    cleanup();

    device.isMobile = true;
    show([SILENT], 0, { isViewed: true });
    expect(chip().textContent).toBe('Nothing new');
});

it('never passes a partial round off as a complete one once viewed', () => {
    const icon = () => chip().querySelector('svg')!.outerHTML;
    device.isMobile = true;
    show([bank()], 0, { isViewed: true });
    const complete = icon();
    cleanup();

    show([bank(), BROKEN], 0, { isViewed: true });
    expect(icon()).not.toBe(complete);
    expect(chip()).toHaveAttribute(
        'aria-label',
        'Updated · Updated just now · 1 to reconnect. See details',
    );
});

it('reads the result out, not the steps', () => {
    const { unmount } = show([WAITING], 0, { state: 'running' });
    expect(screen.getByRole('status')).toBeEmptyDOMElement();
    unmount();

    sync.takeSyncAnnouncement.mockReturnValueOnce(true);
    show([NEWS], 7);
    expect(screen.getByRole('status')).toHaveTextContent('7 new');
});

it('lists what each bank brought, with a change only when both balances are known', () => {
    const account = { ...bank().accounts[0], balance_after: 87240 };
    show(
        [
            bank({ new_transactions: 5, accounts: [account] }),
            bank({
                name: 'Two',
                accounts: [
                    { ...account, id: 'x', name: 'First', balance_after: null },
                    {
                        ...account,
                        id: 'y',
                        name: 'Second',
                        balance_before: null,
                        balance_after: 5000,
                    },
                ],
            }),
            SILENT,
            BROKEN,
        ],
        5,
    );
    fireEvent.click(chip());
    const panel = document.querySelector('section')!;

    expect(panel).toHaveTextContent('5 new transactions');
    expect(panel).toHaveTextContent('Payroll · 5 new');
    expect(panel).toHaveTextContent('€872.40-€127.60');
    expect(panel).toHaveTextContent('First€1,000.00Second€50.00');
    expect(panel).toHaveTextContent('No answer. We will try again later.');
    expect(panel).toHaveTextContent('The latest 1Groceries-€64.20');
    expect(
        screen.getByRole('link', { name: 'View transactions' }),
    ).toHaveAttribute('href', '/transactions?account_ids=a1');
    expect(screen.getByRole('link', { name: 'Reconnect' })).toHaveAttribute(
        'href',
        '/settings/connections',
    );
});

it('shows a running round and one without news', () => {
    const running = show([bank(), WAITING], 0, { state: 'running' });
    fireEvent.click(chip());
    expect(document.querySelector('section')).toHaveTextContent(
        /Updating your banks.*meanwhile.*Asking for transactions/,
    );
    running.unmount();

    show([bank()]);
    fireEvent.click(chip());
    expect(document.querySelector('section')).toHaveTextContent(
        /All up to date.*no new transactions.*No changes/,
    );
    expect(screen.queryByRole('link')).toBeNull();
});

function other(name: string, minutesAgo: number, count = 1): OtherBank {
    return {
        id: name,
        name,
        logo: null,
        updated_at: new Date(Date.now() - minutesAgo * 60_000).toISOString(),
        accounts: Array.from({ length: count }, (_, n) => ({
            id: `${name}-${n}`,
            name: `${name} account ${n + 1}`,
            currency: 'EUR',
            balance_before: null,
            balance_after: 5000,
        })),
    };
}

it('draws a quiet chip without a round, from the latest sync', () => {
    const others = [other('Limited', 300), other('Recent', 12, 2)];
    const desktop = show([], 0, { state: 'none', isViewed: true, others });
    expect(chip()).toHaveTextContent('Updated 12 minutes ago');
    expect(screen.getByRole('status')).toBeEmptyDOMElement();

    fireEvent.click(chip());
    const panel = document.querySelector('section')!;
    expect(panel).toHaveTextContent(/^Updated 12 minutes agoLLimited/);
    expect(panel).toHaveTextContent(
        'Limited account 1 · Updated 5 hours ago€50.00',
    );
    expect(panel).toHaveTextContent(
        'RecentUpdated 12 minutes agoRecent account 1€50.00Recent account 2€50.00',
    );
    expect(panel).not.toHaveTextContent('No changes');
    expect(chip()).toHaveTextContent('Updated 12 minutes ago');
    desktop.unmount();

    device.isMobile = true;
    show([], 0, { state: 'none', isViewed: true, others });
    expect(chip().textContent).toBe('Up to date');
});

it('forgets a connection the user has removed meanwhile', () => {
    const others = [other('Kept', 5), other('Removed', 5)];
    shared.bankingConnections = [{ id: 'Kept' }];
    const { unmount } = show([], 0, { state: 'none', isViewed: true, others });
    fireEvent.click(chip());
    expect(document.querySelector('section')).toHaveTextContent('Kept');
    expect(document.querySelector('section')).not.toHaveTextContent('Removed');
    unmount();

    shared.bankingConnections = [];
    show([], 0, { state: 'none', isViewed: true, others });
    expect(screen.queryByTestId('app-open-sync-chip')).toBeNull();
});

it('lists the connections a round did not ask without counting them', () => {
    const others = [other('Broker', 15), other('Exchange', 15)];
    const running = show([bank(), WAITING], 0, { state: 'running', others });
    expect(chip()).toHaveTextContent('Updating1 of 2');
    running.unmount();

    show([bank()], 0, { others });
    expect(chip()).toHaveTextContent('All up to date');
    fireEvent.click(chip());
    const panel = document.querySelector('section')!;
    expect(panel).toHaveTextContent('Your banks have no new transactions.');
    expect(panel).toHaveTextContent(
        'Broker account 1 · Updated 15 minutes ago',
    );
    expect(panel).toHaveTextContent(
        'Exchange account 1 · Updated 15 minutes ago',
    );
});

it('reads like a result without a round when a scheduled sync brought news', () => {
    const [account] = other('Bank', 12).accounts;
    const others = [
        {
            ...other('Bank', 12),
            new_transactions: 7,
            accounts: [{ ...account, balance_before: 6000 }],
        },
        {
            ...other('Broker', 40),
            new_transactions: 0,
            accounts: [{ ...account, name: 'Portfolio', balance_before: 5000 }],
        },
    ];
    const loud = show([], 7, { state: 'none', others });
    expect(chip()).toHaveTextContent('7 new');
    fireEvent.click(chip());
    expect(sync.markSyncViewed).toHaveBeenCalled();
    const panel = document.querySelector('section')!;
    expect(panel).toHaveTextContent(/^7 new transactionsThe latest 1Groceries/);
    expect(panel).toHaveTextContent(
        'Bank account 1 · 7 new · Updated 12 minutes ago€50.00-€10.00',
    );
    expect(panel).toHaveTextContent(
        'Portfolio · Updated 40 minutes ago€50.00No changes',
    );
    expect(
        screen.getByRole('link', { name: 'View transactions' }),
    ).toBeInTheDocument();
    loud.unmount();

    const seen = show([], 7, { state: 'none', isViewed: true, others });
    expect(chip()).toHaveTextContent('Updated 12 minutes ago');
    fireEvent.click(chip());
    expect(chip()).toHaveTextContent('Updated 12 minutes ago');
    expect(document.querySelector('section')).toHaveTextContent(
        /^Updated 12 minutes agoThe latest 1Groceries/,
    );
    seen.unmount();

    device.isMobile = true;
    show([], 7, { state: 'none', others });
    expect(chip().textContent).toBe('7 new+7');
});

it('masks every amount in privacy mode', () => {
    device.isPrivate = true;
    const account = { ...bank().accounts[0], balance_after: 87240 };
    show([bank({ new_transactions: 1, accounts: [account] })], 1);
    fireEvent.click(chip());

    const text = document.querySelector('section')!.textContent;
    expect(text).not.toMatch(/872|127|64/);
});

it.each([
    [
        'a running broker',
        [broker({ state: 'waiting' })],
        'running',
        /Updating your accounts.*Asking for the balance/,
    ],
    [
        'balances only',
        [broker()],
        'finished',
        /All up to date1 balance updated\./,
    ],
    [
        'no balance at all',
        [broker({ accounts: [] })],
        'finished',
        /All up to dateThere are no new balances\./,
    ],
    [
        'a bank and a broker',
        [bank(), broker()],
        'finished',
        /All up to date2 balances updated\./,
    ],
    [
        'a silent broker',
        [broker({ state: 'no_answer', accounts: [] })],
        'finished',
        /Your accounts could not be updated1 connection did not answer\./,
    ],
    [
        'a broker and a silent bank',
        [broker(), SILENT],
        'finished',
        /Updated1 balance updated\. 1 connection did not answer\./,
    ],
] as const)('words the panel for %s', (_, banks, state, text) => {
    show([...banks], 0, { state });
    fireEvent.click(chip());

    expect(document.querySelector('section')).toHaveTextContent(text);
});

it('asks for new credentials where there is no bank to reconnect', () => {
    show([bank(), BROKEN, broker({ state: 'needs_user' })]);
    fireEvent.click(chip());
    const panel = document.querySelector('section')!;

    expect(panel).toHaveTextContent('2 connections to review.');
    expect(panel).toHaveTextContent('It needs to be reconnected. Reconnect');
    expect(panel).toHaveTextContent(
        'It needs new credentials. Update credentials',
    );
});
