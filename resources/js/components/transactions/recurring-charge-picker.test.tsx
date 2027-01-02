import { type RecurringChargeCandidates } from '@/types/forecast';
import { type ServerTransaction } from '@/types/transaction';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
} from '@testing-library/react';
import { useState } from 'react';
import { toast } from 'sonner';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { RecurringChargePicker } from './recurring-charge-picker';

const router = vi.hoisted(() => ({ visit: vi.fn() }));
const mobile = vi.hoisted(() => ({ value: false }));

vi.mock('@inertiajs/react', () => ({ router }));
vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => mobile.value }));
vi.mock('@/components/ui/amount-display', () => ({
    AmountDisplay: ({ amountInCents }: { amountInCents: number }) => (
        <span>{amountInCents}</span>
    ),
}));
vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en' }));
vi.mock('sonner', () => ({ toast: { error: vi.fn(), success: vi.fn() } }));

const transaction = {
    id: 'tx-new',
    description: 'Renamed by me',
    amount: -2999,
    currency_code: 'EUR',
    transaction_date: '2027-01-02',
} as ServerTransaction;

const charge = {
    frequency: 'monthly',
    currencyCode: 'EUR',
    lastChargedOn: '2026-12-03',
} as const;

const candidates: RecurringChargeCandidates = {
    unavailable: null,
    concept: {
        transactionId: 'tx-new',
        sourceText: 'Google YouTube',
        count: 1,
        charge: null,
    },
    match: {
        ...charge,
        key: 'youtube',
        name: 'YOUTUBEPREMIUM',
        amount: 2999,
        reason: 'same_amount',
    },
    others: [
        { ...charge, key: 'gym', name: 'Gimnasio Ánimo', amount: 3990 },
        { ...charge, key: 'internet', name: 'Internet', amount: 3500 },
    ],
};

const viewCharge = vi.fn();

function Harness({ viewable }: { viewable: boolean }) {
    const [open, setOpen] = useState(false);

    return (
        <>
            <button
                data-transaction-menu="tx-new"
                onClick={() => setOpen(true)}
            >
                menu
            </button>
            <RecurringChargePicker
                transaction={transaction}
                open={open}
                onClose={() => setOpen(false)}
                viewCharge={viewable ? viewCharge : undefined}
            />
        </>
    );
}

function openPicker(
    answer: RecurringChargeCandidates = candidates,
    { viewable = true, history = {} as object } = {},
) {
    const fetchMock = vi.fn((url: string) =>
        Promise.resolve(
            new Response(
                JSON.stringify(
                    url === '/transactions/tx-new/recurring-charges'
                        ? answer
                        : history,
                ),
            ),
        ),
    );
    vi.stubGlobal('fetch', fetchMock);
    render(<Harness viewable={viewable} />);
    fireEvent.click(screen.getByText('menu'));
}

const byTest = (name: string) =>
    document.querySelector<HTMLElement>(`[data-test="${name}"]`);

const lastVisit = () => router.visit.mock.calls.at(-1)!;

type ToastButton = { label: string; onClick: () => void } | undefined;
const lastToast = () =>
    vi.mocked(toast.success).mock.calls.at(-1) as unknown as [
        string,
        { action: ToastButton; cancel: ToastButton },
    ];

beforeEach(() => {
    mobile.value = false;
    router.visit.mockReset();
    viewCharge.mockReset();
    vi.mocked(toast.success).mockReset();
    vi.mocked(toast.error).mockReset();
});

describe('RecurringChargePicker', () => {
    it('proposes the charge it looks like, links it and gives the focus back', async () => {
        openPicker();

        await screen.findByText('Looks like this one');
        expect(screen.getByText('Same amount and day')).toBeTruthy();
        expect(screen.getByText('Other charges')).toBeTruthy();
        expect(byTest('recurring-link-consequence')?.textContent).toContain(
            'arrive as “Google YouTube”',
        );

        fireEvent.click(byTest('recurring-link-submit')!);
        expect(lastVisit()[1]).toMatchObject({
            method: 'post',
            data: { key: 'youtube', transaction_id: 'tx-new' },
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
        });
        act(() => lastVisit()[1].onSuccess());

        await waitFor(() => expect(byTest('recurring-link-picker')).toBe(null));
        await waitFor(() =>
            expect(document.activeElement).toBe(screen.getByText('menu')),
        );

        const [message, { cancel }] = lastToast();
        expect(message).toBe(
            '“Google YouTube” is now part of “YOUTUBEPREMIUM”.',
        );
        cancel!.onClick();
        expect(viewCharge).toHaveBeenCalledWith('youtube');
    });

    it('undoes the link, and offers no panel where there is none', async () => {
        openPicker(candidates, {
            viewable: false,
            history: { transactions: [{ id: 'tx-new', linkId: 'link-1' }] },
        });
        fireEvent.click(await screen.findByRole('radio', { name: /Gimnasio/ }));
        fireEvent.click(byTest('recurring-link-submit')!);
        expect(lastVisit()[1].data.key).toBe('gym');
        act(() => lastVisit()[1].onSuccess());

        const [, { action, cancel }] = lastToast();
        expect(cancel).toBe(undefined);
        await act(async () => action!.onClick());

        await waitFor(() =>
            expect(lastVisit()[0]).toBe(
                '/forecast/recurring-charges/links/link-1',
            ),
        );
    });

    it('says which charge it is in, and undoing puts it back there', async () => {
        const answer: RecurringChargeCandidates = {
            unavailable: null,
            concept: {
                // The one picked is too old to be linked by.
                transactionId: 'tx-recent',
                sourceText: 'Google YouTube',
                count: 4,
                charge: { key: 'music', name: 'Music', linkId: 'link-music' },
            },
            match: null,
            others: candidates.others,
        };
        openPicker(answer, {
            history: { transactions: [{ id: 'tx-recent', linkId: 'link-1' }] },
        });

        await screen.findByText(/It is in the recurring charge “Music” now/);
        fireEvent.click(screen.getByRole('radio', { name: /Internet/ }));
        expect(byTest('recurring-link-consequence')?.textContent).toContain(
            'all 4 transactions',
        );
        fireEvent.click(byTest('recurring-link-submit')!);
        act(() => lastVisit()[1].onSuccess());
        await act(async () => lastToast()[1].action!.onClick());

        await waitFor(() =>
            expect(lastVisit()[0]).toBe(
                '/forecast/recurring-charges/links/link-1?restore=link-music',
            ),
        );
        act(() => lastVisit()[1].onSuccess());
        const [message, { action, cancel }] = lastToast();
        expect(message).toBe('“Google YouTube” is now part of “Music”.');
        // It may have left the list, with nothing to open.
        expect(cancel).toBe(undefined);

        // Undoing that one moves it again.
        act(() => action!.onClick());
        expect(lastVisit()[1].data.key).toBe('internet');
    });

    it('searches by name without accents, and links nothing off screen', async () => {
        openPicker();
        await screen.findByText('Looks like this one');
        const search = screen.getByRole('searchbox');

        fireEvent.change(search, { target: { value: 'animo' } });
        expect(screen.getAllByRole('radio')).toHaveLength(1);
        expect(byTest('recurring-link-submit')).toHaveProperty(
            'disabled',
            true,
        );

        fireEvent.change(search, { target: { value: 'nothing' } });
        expect(
            screen.getByText('No recurring charge matches your search.'),
        ).toBeTruthy();
    });

    it("shows the server's reason when it is refused", async () => {
        openPicker();
        await screen.findByText('Looks like this one');
        fireEvent.click(byTest('recurring-link-submit')!);
        act(() => lastVisit()[1].onError({ transaction_id: 'No schedule.' }));

        expect(screen.getByRole('alert').textContent).toBe('No schedule.');
        expect(toast.error).not.toHaveBeenCalled();
        // What it promised is gone, and so is asking again, until another is picked.
        expect(byTest('recurring-link-consequence')).toBe(null);
        const submit = byTest('recurring-link-submit');
        expect(submit).toHaveProperty('disabled', true);
        fireEvent.click(screen.getByRole('radio', { name: /Internet/ }));
        expect(screen.queryByRole('alert')).toBe(null);
        expect(submit).toHaveProperty('disabled', false);
    });

    it.each([
        [null, /this one has none yet/],
        ['no_concept', /has no words to recognize it by/],
        ['account_left_out', /accounts of your forecast/],
        ['out_of_history', /payments of the last two years/],
        ['other_space', /is in another space/],
    ] as const)(
        'explains why there is nothing to pick (%s), with nothing else to use',
        async (unavailable, reason) => {
            openPicker({
                unavailable,
                concept: unavailable === null ? candidates.concept : null,
                match: null,
                others: [],
            });

            expect(await screen.findByText(reason)).toBeTruthy();
            expect(screen.queryByRole('searchbox')).toBe(null);
            expect(byTest('recurring-link-submit')).toBe(null);
        },
    );

    it('closes on back on the phone', async () => {
        mobile.value = true;
        openPicker();
        await screen.findByText('Looks like this one');

        window.dispatchEvent(new PopStateEvent('popstate'));

        await waitFor(() =>
            expect(byTest('recurring-link-picker')?.dataset.state).not.toBe(
                'open',
            ),
        );
    });
});
