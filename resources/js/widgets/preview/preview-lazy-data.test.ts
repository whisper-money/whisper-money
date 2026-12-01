import { describe, expect, it } from 'vitest';
import { previewLazyData } from './widget-preview';

describe('previewLazyData', () => {
    const host = previewLazyData({
        lazy_data: { year: { data: ['row'] } },
        failures: [
            {
                key: 'broken',
                status: 422,
                message: 'Bad group_by.',
                lazy: true,
            },
            { key: 'card', status: 500, message: 'Card failed.' },
        ],
    });

    it('answers every load with the call read with the manifest params, whatever params it gets', async () => {
        await expect(host.load('year', {})).resolves.toEqual({
            data: ['row'],
        });
        await expect(
            host.load('year', { from: '2020-01-01' }),
        ).resolves.toEqual({ data: ['row'] });
    });

    it('fails a load the API refused with its message', async () => {
        await expect(host.load('broken', {})).rejects.toThrow('Bad group_by.');
    });

    it('fails a call the manifest does not mark lazy', async () => {
        await expect(host.load('card', {})).rejects.toThrow(
            'The manifest declares no lazy data call named "card".',
        );
    });

    it('says when the lazy data was too large to hand over', async () => {
        await expect(
            previewLazyData({
                lazy_data: null,
                lazy_data_too_large: true,
                failures: [],
            }).load('year', {}),
        ).rejects.toThrow('too large to preview');
    });

    it('fails every load of an older payload that has no lazy data', async () => {
        await expect(
            previewLazyData({ failures: [] }).load('year', {}),
        ).rejects.toThrow();
    });
});
