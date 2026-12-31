import { type Challenges } from '@/types';
import { act, render, screen } from '@testing-library/react';
import { type ReactNode } from 'react';
import { toast } from 'sonner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/*
 * The prompt that asks a reader to categorize the month.
 *
 * The one thing worth pinning down here is when it is published. Sonner hands a
 * new toast straight to whoever is subscribed and keeps no backlog, and its
 * `<Toaster/>` subscribes from an effect — so raising a toast from a sibling
 * that happens to sit earlier in the shell loses it outright, with the
 * once-per-session latch already thrown. That is not a hypothetical: it is
 * exactly how this shipped the first time, and it is invisible without a test,
 * because nothing throws and nothing logs.
 *
 * So the component is mounted here in the order that used to break it — before
 * the toaster, the way `app.tsx` lays the shell out — and the toast still has to
 * arrive.
 */

interface ReloadOptions {
    only: string[];
    onSuccess: (page: { props: object }) => void;
    onCancelToken: (token: { cancel: () => void }) => void;
}

const inertia = vi.hoisted(() => ({
    listeners: new Map<string, Set<(event: unknown) => void>>(),
    reload: vi.fn(),
}));

vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: (event: unknown) => void) => {
            const listeners = inertia.listeners.get(name) ?? new Set();
            inertia.listeners.set(name, listeners.add(listener));

            return () => listeners.delete(listener);
        },
        reload: inertia.reload,
    },
    Link: ({ children }: { children: ReactNode }) => <a>{children}</a>,
}));

vi.mock('axios', () => ({
    default: { post: vi.fn(() => Promise.resolve({ data: {} })) },
}));

function challenges(uncategorized: Challenges['uncategorized']): Challenges {
    return { visit_streak: 3, medals: [], unlocked: null, uncategorized };
}

/**
 * The shell, in `app.tsx`'s own order: the toast component first, the toaster
 * after it. Re-imported per test because the once-per-session latch is module
 * state.
 */
async function mountShell(props: Challenges | null) {
    const { UncategorizedToast } = await import('./uncategorized-toast');
    const { AppToaster } = await import('@/components/app-toaster');

    return render(
        <>
            <UncategorizedToast initialChallenges={props} />
            <AppToaster />
        </>,
    );
}

beforeEach(() => {
    vi.resetModules();
    inertia.listeners.clear();
    inertia.reload.mockReset();
});

describe('UncategorizedToast', () => {
    it('reaches the toaster even though it is mounted before it', async () => {
        await mountShell(
            challenges({
                count: 4,
                medal: {
                    key: 'categorized.4',
                    track: 'categorized',
                    rarity: 'epic',
                    icon: 'tags',
                    name: 'Fully categorized',
                    figure: { type: 'months', value: 24, currency: null },
                    progress: { now: 12, goal: 24, unlocking: false },
                },
            }),
        );

        expect(
            await screen.findByText('4 uncategorized transactions'),
        ).toBeInTheDocument();
        // The bar reads the medal the work feeds, written with its unit so the
        // number is not a bare "12 of 24" floating over a pile of transactions.
        expect(await screen.findByText('12 of 24 months')).toBeInTheDocument();
        expect(screen.getByText('Categorize')).toBeInTheDocument();
        expect(screen.getByText('Not now')).toBeInTheDocument();
    });

    it('says nothing when there is nothing to categorize', async () => {
        await mountShell(challenges(null));

        // Give the publish the same tick it would have had.
        await Promise.resolve();

        expect(screen.queryByText('Categorize')).toBeNull();
    });
});

describe('UncategorizedToast once it is up', () => {
    const pending = (count: number) => challenges({ count, medal: null });

    function emit(name: 'success' | 'navigate', props: object, type = 'visit') {
        act(() => {
            inertia.listeners
                .get(name)
                ?.forEach((listener) =>
                    listener({ detail: { page: { props }, type } }),
                );
        });
    }

    /** In steps: sonner sets some of its timers from the render before. */
    async function wait() {
        for (let step = 0; step < 5; step++) {
            await act(() => vi.advanceTimersByTimeAsync(300));
        }
    }

    /** The server's answer to the last reload, in the order Inertia reports it. */
    async function answer(props: object) {
        const options = inertia.reload.mock.lastCall?.[0] as ReloadOptions;

        emit('success', props);
        act(() => options.onSuccess({ props }));
        await wait();
    }

    async function mountWithToast(count = 2) {
        await mountShell(pending(count));
        await wait();
        expect(
            screen.getByText(`${count} uncategorized transactions`),
        ).toBeInTheDocument();

        // The modules the freshly imported toast listens through.
        return import('@/lib/manual-categorization');
    }

    const cancel = vi.fn();

    beforeEach(() => {
        vi.useFakeTimers();
        cancel.mockReset();
        inertia.reload.mockImplementation((options: ReloadOptions) =>
            options.onCancelToken({ cancel }),
        );
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it('goes away for the session once the server has nothing pending', async () => {
        const { recordManualCategorization } = await mountWithToast();

        recordManualCategorization();
        await wait();
        await answer({ challenges: challenges(null) });

        expect(screen.queryByText('Categorize')).toBeNull();

        emit('navigate', { challenges: pending(3) });
        await wait();

        expect(screen.queryByText('Categorize')).toBeNull();
        expect(inertia.reload).toHaveBeenCalledTimes(1);
    });

    it('asks once for a run of edits and shows what is left', async () => {
        const { announceCategorized, recordManualCategorization } =
            await mountWithToast(5);

        recordManualCategorization();
        recordManualCategorization();
        announceCategorized();
        await wait();

        expect(inertia.reload).toHaveBeenCalledTimes(1);
        expect(inertia.reload.mock.lastCall?.[0].only).toEqual(['challenges']);

        await answer({ challenges: pending(2) });

        expect(
            screen.getByText('2 uncategorized transactions'),
        ).toBeInTheDocument();
    });

    it.each([
        ['says nothing is pending', challenges(null)],
        ['has another count', pending(5)],
    ])('checks with the server when a page %s', async (_, stale) => {
        await mountWithToast();

        // As a page from the offline cache, or prefetched before an edit.
        emit('success', { challenges: stale });
        await wait();

        expect(
            screen.getByText('2 uncategorized transactions'),
        ).toBeInTheDocument();
        expect(inertia.reload).toHaveBeenCalledTimes(1);

        await answer({ challenges: pending(1) });

        expect(
            screen.getByText('1 uncategorized transactions'),
        ).toBeInTheDocument();
        expect(inertia.reload).toHaveBeenCalledTimes(1);
    });

    it('stays when a response brings no challenges', async () => {
        const { recordManualCategorization } = await mountWithToast();

        emit('success', {});
        emit('success', { challenges: null });
        await wait();

        expect(inertia.reload).not.toHaveBeenCalled();

        recordManualCategorization();
        await wait();
        await answer({ challenges: null });

        expect(screen.getByText('Categorize')).toBeInTheDocument();
    });

    it('asks again when the page changes before the answer', async () => {
        const { recordManualCategorization } = await mountWithToast();

        recordManualCategorization();
        await wait();
        // The answer is lost with the page, and the next one, prefetched
        // before the edit, agrees with the toast.
        emit('navigate', { challenges: pending(2) });
        emit('success', { challenges: pending(2) });
        await wait();

        expect(cancel).toHaveBeenCalledTimes(1);
        expect(inertia.reload).toHaveBeenCalledTimes(2);

        await answer({ challenges: challenges(null) });

        expect(screen.queryByText('Categorize')).toBeNull();
    });

    it('asks nothing once it has been put away', async () => {
        const { recordManualCategorization } = await mountWithToast();

        act(() => screen.getByText('Not now').click());
        recordManualCategorization();
        await wait();

        expect(inertia.reload).not.toHaveBeenCalled();
        expect(screen.queryByText('Categorize')).toBeNull();
    });
});

describe('UncategorizedToast and modals', () => {
    beforeEach(() => vi.useFakeTimers());

    afterEach(() => {
        toast.dismiss();
        vi.useRealTimers();
    });

    async function wait() {
        for (let step = 0; step < 5; step++) {
            await act(() => vi.advanceTimersByTimeAsync(300));
        }
    }

    /** The shell with a dialog, and a second one nested in it. */
    async function mountWithDialogs() {
        const { UncategorizedToast } = await import('./uncategorized-toast');
        const { AppToaster } = await import('@/components/app-toaster');
        const { Dialog, DialogContent, DialogTitle } =
            await import('@/components/ui/dialog');
        const initial = challenges({ count: 3, medal: null });

        const shell = (open: 'none' | 'outer' | 'nested') => (
            <>
                <Dialog open={open !== 'none'} onOpenChange={() => {}}>
                    <DialogContent aria-describedby={undefined}>
                        <DialogTitle>Edit</DialogTitle>
                        <Dialog
                            open={open === 'nested'}
                            onOpenChange={() => {}}
                        >
                            <DialogContent aria-describedby={undefined}>
                                <DialogTitle>Nested</DialogTitle>
                            </DialogContent>
                        </Dialog>
                    </DialogContent>
                </Dialog>
                <UncategorizedToast initialChallenges={initial} />
                <AppToaster />
            </>
        );

        return shell;
    }

    /** Its whole slot: an empty one would still take focus. */
    const slot = () =>
        screen
            .queryByText('3 uncategorized transactions')
            ?.closest('[data-sonner-toast]') ?? null;

    it('hides until the last modal closes, and other toasts do not', async () => {
        const axios = (await import('axios')).default;
        const shell = await mountWithDialogs();
        const { rerender } = render(shell('none'));
        await wait();
        expect(slot()).toBeVisible();

        rerender(shell('outer'));
        await wait();
        expect(slot()).not.toBeVisible();

        act(() => void toast.success('Saved'));
        await wait();
        expect(screen.getByText('Saved')).toBeVisible();

        rerender(shell('nested'));
        await wait();
        rerender(shell('outer'));
        await wait();
        expect(slot()).not.toBeVisible();

        rerender(shell('none'));
        // Not over the dialog while it animates out.
        await act(() => vi.advanceTimersByTimeAsync(300));
        expect(slot()).not.toBeVisible();
        await wait();
        expect(slot()).toBeVisible();
        expect(axios.post).not.toHaveBeenCalled();
    });

    it('stays hidden when the server answers while the modal animates out', async () => {
        const shell = await mountWithDialogs();
        const { recordManualCategorization } =
            await import('@/lib/manual-categorization');
        const { rerender } = render(shell('none'));
        await wait();
        rerender(shell('outer'));
        recordManualCategorization();
        await wait();

        rerender(shell('none'));
        const options = inertia.reload.mock.lastCall?.[0] as ReloadOptions;
        act(() =>
            options.onSuccess({
                props: { challenges: challenges({ count: 3, medal: null }) },
            }),
        );
        await act(() => vi.advanceTimersByTimeAsync(300));
        expect(slot()).not.toBeVisible();

        await wait();
        expect(slot()).toBeVisible();
    });

    it('does not come back with the count from before the save', async () => {
        const shell = await mountWithDialogs();
        const { recordManualCategorization } =
            await import('@/lib/manual-categorization');
        const { rerender } = render(shell('none'));
        await wait();
        rerender(shell('outer'));
        await wait();

        // As the edit dialog does: it closes as it reports the category.
        recordManualCategorization();
        rerender(shell('none'));
        await wait();
        expect(slot()).not.toBeVisible();

        const options = inertia.reload.mock.lastCall?.[0] as ReloadOptions;
        act(() =>
            options.onSuccess({
                props: { challenges: challenges({ count: 3, medal: null }) },
            }),
        );
        await wait();
        expect(slot()).toBeVisible();
    });

    it('waits for the modal to close when raised under one', async () => {
        const shell = await mountWithDialogs();
        const { rerender } = render(shell('outer'));
        await wait();
        expect(slot()).not.toBeVisible();

        rerender(shell('none'));
        await wait();
        expect(slot()).toBeVisible();
    });
});
