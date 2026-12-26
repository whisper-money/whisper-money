import {
    setBrowserOnline,
    setRequestFailed,
    showingCachedPage,
    showingFreshPage,
} from '@/lib/offline/offline-status';
import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { OfflineBanner } from './offline-banner';

const MINUTE = 60_000;

const banner = () => screen.queryByTestId('offline-banner');
const updating = () => screen.queryByTestId('updating-notice');

describe('OfflineBanner', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false);
    });

    afterEach(() => {
        act(() => {
            setBrowserOnline(true);
            showingFreshPage();
        });
        vi.useRealTimers();
        vi.restoreAllMocks();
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

        expect(banner()).toBeVisible();
        expect(banner()).not.toHaveTextContent('data from');

        act(() => setBrowserOnline(true));

        expect(banner()).toBeNull();
    });

    it('stays quiet while a cached page refreshes, unless it takes long', () => {
        showingCachedPage('/dashboard', Date.now() - 5 * MINUTE);
        render(<OfflineBanner />);

        act(() => vi.advanceTimersByTime(1_000));
        expect(updating()).toBeNull();

        act(() => vi.advanceTimersByTime(1_000));
        expect(updating()).toHaveTextContent(
            'Updating · data from 5 minutes ago',
        );

        act(() => showingFreshPage());
        expect(updating()).toBeNull();
    });

    it('does not flash when one request fails with the connection up', () => {
        vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(true);
        render(<OfflineBanner />);

        act(() => setRequestFailed(true));
        act(() => vi.advanceTimersByTime(500));
        expect(banner()).toBeNull();

        act(() => vi.advanceTimersByTime(500));
        expect(banner()).toBeVisible();
    });
});
