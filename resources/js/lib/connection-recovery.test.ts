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

it('waits for a server that a proxy says is down', async () => {
    probe.mockResolvedValueOnce(new Response(null, { status: 502 }));
    probe.mockResolvedValue(new Response());
    installConnectionRecovery();

    setRequestFailed(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(getOfflineStatus().isOnline).toBe(false);

    await vi.advanceTimersByTimeAsync(5_000);
    expect(getOfflineStatus().isOnline).toBe(true);

    // The page still fails: not non-stop.
    setRequestFailed(true);
    await vi.advanceTimersByTimeAsync(4_000);
    expect(probe).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(probe).toHaveBeenCalledTimes(3);

    probe.mockReset();
    onOnline.mockClear();
});

it('leaves read-only once the server answers again after a failed request', async () => {
    probe.mockRejectedValueOnce(new TypeError('Failed to fetch'));
    probe.mockResolvedValueOnce(new Response());
    installConnectionRecovery();

    setRequestFailed(true);
    await vi.advanceTimersByTimeAsync(0);

    expect(probe).toHaveBeenCalledOnce();
    expect(getOfflineStatus().isOnline).toBe(false);

    await vi.advanceTimersByTimeAsync(5_000);

    expect(onOnline).toHaveBeenCalledOnce();
    expect(getOfflineStatus().isOnline).toBe(true);

    await vi.advanceTimersByTimeAsync(30_000);

    expect(probe).toHaveBeenCalledTimes(2);
});
