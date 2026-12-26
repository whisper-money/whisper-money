import { http, router } from '@inertiajs/react';
import axios from 'axios';
import { toast } from 'sonner';
import {
    afterEach,
    beforeAll,
    beforeEach,
    describe,
    expect,
    it,
    vi,
} from 'vitest';
import { installOfflineWriteGuard } from './offline-write-guard';
import { setBrowserOnline } from './offline/offline-status';

const MESSAGE = "Offline: changes can't be saved";

const sentByFetch = vi.fn(async () => new Response('{}'));
const sentByAxios = vi.fn(async (config) => ({
    data: {},
    status: 200,
    statusText: 'OK',
    headers: {},
    config,
}));
const laterListener = vi.fn(() => false);

const toastTitles = () =>
    toast.getToasts().map((shown) => ('title' in shown ? shown.title : null));

describe('installOfflineWriteGuard', () => {
    beforeAll(() => {
        window.fetch = sentByFetch;
        axios.defaults.adapter = sentByAxios;
        installOfflineWriteGuard();
        // Stands for whoever tracks visits; it also keeps them from being sent.
        router.on('before', laterListener);
    });

    beforeEach(() => {
        vi.clearAllMocks();
        setBrowserOnline(false);
    });

    afterEach(async () => {
        setBrowserOnline(true);
        // Lets the guard stop muting before the next test.
        await new Promise((resolve) => setTimeout(resolve));
    });

    it('stops an Inertia write and lets its caller clean up', () => {
        const onNetworkError = vi.fn();
        const onFinish = vi.fn();

        router.patch('/accounts/1', {}, { onNetworkError, onFinish });

        expect(laterListener).not.toHaveBeenCalled();
        expect(onNetworkError).toHaveBeenCalledOnce();
        expect(onFinish).toHaveBeenCalledOnce();
        expect(toastTitles()).toEqual([MESSAGE]);
    });

    it('stops useHttp, axios and fetch writes with a single toast', async () => {
        await expect(
            http.processRequest({ method: 'post', url: '/notifications/read' }),
        ).rejects.toThrow(MESSAGE);
        await expect(axios.post('/transactions', {})).rejects.toThrow(MESSAGE);
        await expect(
            window.fetch('/balances', { method: 'POST' }),
        ).rejects.toThrow(MESSAGE);

        expect(sentByAxios).not.toHaveBeenCalled();
        expect(sentByFetch).not.toHaveBeenCalled();
        expect(toastTitles()).toEqual([MESSAGE]);
    });

    it("drops the caller's own error toast, and only that one", async () => {
        await axios
            .delete('/transactions/1')
            .catch(() => toast.error('Failed to delete'));

        expect(toastTitles()).toEqual([MESSAGE]);

        await new Promise((resolve) => setTimeout(resolve));
        toast.error('Something else');

        expect(toastTitles()).toContain('Something else');
    });

    it('takes down the loading toast the caller meant to replace', async () => {
        const id = toast.loading('Applying rules…');

        await axios
            .post('/transactions/re-evaluate')
            .catch(() => toast.error('Failed', { id }));

        expect(toastTitles()).toEqual([MESSAGE]);
    });

    it('leaves reads, other origins and signing out alone while offline', async () => {
        await axios.get('/api/transactions');
        await window.fetch('/api/transactions');
        await window.fetch('https://example.com/events', { method: 'POST' });
        router.get('/dashboard');
        router.post('/logout');

        expect(sentByAxios).toHaveBeenCalledOnce();
        expect(sentByFetch).toHaveBeenCalledTimes(2);
        expect(laterListener).toHaveBeenCalledTimes(2);
        expect(toastTitles()).toEqual([]);
    });

    it('stops a write the app makes on its own without a word', async () => {
        await expect(axios.patch('/settings/timezone', {})).rejects.toThrow();

        expect(sentByAxios).not.toHaveBeenCalled();
        expect(toastTitles()).toEqual([]);
    });

    it('sends everything while online', async () => {
        setBrowserOnline(true);

        await axios.post('/transactions', {});
        await window.fetch('/balances', { method: 'POST' });
        router.post('/accounts');

        expect(sentByAxios).toHaveBeenCalledOnce();
        expect(sentByFetch).toHaveBeenCalledOnce();
        expect(laterListener).toHaveBeenCalledOnce();
        expect(toastTitles()).toEqual([]);
    });
});
