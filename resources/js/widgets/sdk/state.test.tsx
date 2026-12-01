import { act, renderHook } from '@testing-library/react';
import { type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { WidgetSdkProvider, type WidgetSdkValue } from './context';
import { beginWidgetGesture, endWidgetGesture } from './gesture';
import { useWidgetState, type WidgetStateHost } from './state';

function sdkWith(state: WidgetStateHost): WidgetSdkValue {
    return {
        data: {},
        accounts: {},
        categories: [],
        labels: [],
        state,
        env: {
            theme: 'light',
            width: '1/2',
            height: 'm',
            isCompact: false,
            privacyMode: false,
            currency: 'EUR',
            locale: 'en-US',
        },
    };
}

function renderState(key: string, state: WidgetStateHost) {
    return renderHook(() => useWidgetState(key), {
        wrapper: ({ children }: { children: ReactNode }) => (
            <WidgetSdkProvider value={sdkWith(state)}>
                {children}
            </WidgetSdkProvider>
        ),
    });
}

/** A click on the widget, as the runtime opens it. */
function click(run: () => void) {
    act(() => {
        beginWidgetGesture();
        try {
            run();
        } finally {
            endWidgetGesture();
        }
    });
}

describe('useWidgetState', () => {
    let warn: ReturnType<typeof vi.spyOn>;

    beforeEach(() => {
        warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    });

    afterEach(() => {
        endWidgetGesture();
        vi.restoreAllMocks();
    });

    it('reads the value the host hands over', () => {
        const { result } = renderState('skippedMonths', {
            values: { skippedMonths: ['2026-08'] },
        });

        expect(result.current[0]).toEqual(['2026-08']);
    });

    it('writes a value, or a function of the current one, from a click', () => {
        const write = vi.fn(() => true);
        const { result } = renderState('skippedMonths', {
            values: { skippedMonths: ['2026-08'] },
            write,
        });
        let took: boolean[] = [];

        click(() => {
            took = [
                result.current[1](['2026-09']),
                result.current[1]((months: unknown) => [
                    ...(months as string[]),
                    '2026-10',
                ]),
            ];
        });

        expect(took).toEqual([true, true]);
        expect(write).toHaveBeenCalledTimes(2);

        const [[firstKey, first], [, second]] = write.mock.calls as unknown as [
            string,
            (previous: unknown) => unknown,
        ][];
        expect(firstKey).toBe('skippedMonths');
        expect(first(['2026-08'])).toEqual(['2026-09']);
        expect(second(['2026-08'])).toEqual(['2026-08', '2026-10']);
    });

    it('refuses to write outside a click, like wm.open', () => {
        const write = vi.fn(() => true);
        const { result } = renderState('note', { values: { note: '' }, write });

        expect(result.current[1]('hi')).toBe(false);
        expect(write).not.toHaveBeenCalled();
        expect(warn).toHaveBeenCalledWith(
            expect.stringContaining('only saves inside a user action'),
        );
    });

    it('only reads where the host gives no write: edit mode, preview, shared accounts', () => {
        const { result } = renderState('note', { values: { note: 'kept' } });
        let took = true;

        click(() => {
            took = result.current[1]('hi');
        });

        expect(took).toBe(false);
        expect(result.current[0]).toBe('kept');
        expect(warn).toHaveBeenCalledWith(
            expect.stringContaining('saves nothing here'),
        );
    });

    it('refuses a key the manifest does not declare, without throwing', () => {
        const write = vi.fn(() => true);
        const { result } = renderState('missing', {
            values: { note: '' },
            write,
        });
        let took = true;

        expect(result.current[0]).toBeUndefined();
        click(() => {
            took = result.current[1]('hi');
        });

        expect(took).toBe(false);
        expect(write).not.toHaveBeenCalled();
    });

    it('never throws, even when the update does', () => {
        const { result } = renderState('note', {
            values: { note: '' },
            write: (_key, update) => {
                update('');

                return true;
            },
        });
        let took = true;

        click(() => {
            took = result.current[1](() => {
                throw new Error('boom');
            });
        });

        expect(took).toBe(false);
    });
});
