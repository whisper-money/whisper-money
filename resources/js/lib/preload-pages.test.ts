import { describe, expect, it, vi } from 'vitest';
import { preloadPages } from './preload-pages';

describe('preloadPages', () => {
    it('loads every page, past one that fails', async () => {
        const first = vi.fn().mockResolvedValue({});
        const broken = vi.fn().mockRejectedValue(new Error('no window'));
        const last = vi.fn().mockResolvedValue({});

        await preloadPages({ first, broken, last });

        expect(first).toHaveBeenCalledOnce();
        expect(broken).toHaveBeenCalledOnce();
        expect(last).toHaveBeenCalledOnce();
    });
});
