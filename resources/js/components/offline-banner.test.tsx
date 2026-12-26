import {
    setBrowserOnline,
    showingCachedPage,
    showingFreshPage,
} from '@/lib/offline/offline-status';
import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { OfflineBanner } from './offline-banner';

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({ props: { locale: 'en-US' } }),
}));

const MINUTE = 60_000;

const banner = () => screen.queryByTestId('offline-banner');

describe('OfflineBanner', () => {
    beforeEach(() => vi.useFakeTimers());

    afterEach(() => {
        act(() => {
            setBrowserOnline(true);
            showingFreshPage();
        });
        vi.useRealTimers();
    });

    it('shows nothing when online and fresh', () => {
        render(<OfflineBanner />);

        expect(banner()).toBeNull();
    });

    it('says how old the data is while offline, and keeps it current', () => {
        showingCachedPage('/dashboard', Date.now() - 5 * MINUTE);
        setBrowserOnline(false);
        render(<OfflineBanner />);

        expect(banner()).toHaveTextContent('Offline · data from 5 minutes ago');

        act(() => vi.advanceTimersByTime(2 * MINUTE));

        expect(banner()).toHaveTextContent('Offline · data from 7 minutes ago');

        act(() => vi.advanceTimersByTime(120 * MINUTE));

        expect(banner()).toHaveTextContent('Offline · data from 2 hours ago');
    });

    it('only says offline when the data on screen is fresh', () => {
        render(<OfflineBanner />);
        act(() => setBrowserOnline(false));

        expect(banner()?.textContent).toBe('Offline');

        act(() => setBrowserOnline(true));

        expect(banner()).toBeNull();
    });

    it('stays quiet while a cached page refreshes, unless it takes long', () => {
        showingCachedPage('/dashboard', Date.now() - 5 * MINUTE);
        render(<OfflineBanner />);

        act(() => vi.advanceTimersByTime(1_000));
        expect(banner()).toBeNull();

        act(() => vi.advanceTimersByTime(1_000));
        expect(banner()).toHaveTextContent(
            'Updating · data from 5 minutes ago',
        );

        act(() => showingFreshPage());
        expect(banner()).toBeNull();
    });
});
