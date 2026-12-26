import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { installConnectionRecovery } from './connection-recovery';
import {
    getOfflineStatus,
    setBrowserOnline,
    setRequestFailed,
} from './offline/offline-status';

const probe = vi.fn();
const onOnline = vi.fn(() => setBrowserOnline(true));

beforeEach(() => {
    vi.useFakeTimers();
    window.fetch = probe;
    window.addEventListener('online', onOnline);
});

afterEach(() => {
    window.removeEventListener('online', onOnline);
    vi.useRealTimers();
});

it('leaves read-only once the server answers again after a failed request', async () => {
    probe.mockRejectedValueOnce(new TypeError('Failed to fetch'));
    probe.mockResolvedValueOnce(new Response());
    installConnectionRecovery();

    setRequestFailed(true);
    await vi.advanceTimersByTimeAsync(5_000);

    expect(probe).toHaveBeenCalledOnce();
    expect(getOfflineStatus().isOnline).toBe(false);

    await vi.advanceTimersByTimeAsync(5_000);

    expect(onOnline).toHaveBeenCalledOnce();
    expect(getOfflineStatus().isOnline).toBe(true);

    await vi.advanceTimersByTimeAsync(30_000);

    expect(probe).toHaveBeenCalledTimes(2);
});
