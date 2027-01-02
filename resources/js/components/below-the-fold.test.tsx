import { act, render, screen } from '@testing-library/react';
import { renderToString } from 'react-dom/server';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** Off, no transition gets its turn. */
const transitions = vi.hoisted(() => ({ run: true }));

vi.mock('react', async (importOriginal) => {
    const react = await importOriginal<typeof import('react')>();

    return {
        ...react,
        startTransition: (scope: () => void) =>
            transitions.run && react.startTransition(scope),
    };
});

let BelowTheFold: typeof import('./below-the-fold').BelowTheFold;
let AfterTheFigures: typeof import('./below-the-fold').AfterTheFigures;
let OpeningEnd: typeof import('./below-the-fold').OpeningEnd;

const seen: string[] = [];

/** Notes what is in the document each time the content is drawn. */
function Content({ name }: { name: string }) {
    seen.push(name);
    return <p>{name}</p>;
}

function placedAt(top: number) {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
        top,
    } as DOMRect);
}

beforeEach(async () => {
    vi.resetModules();
    ({ BelowTheFold, AfterTheFigures, OpeningEnd } =
        await import('./below-the-fold'));
    seen.length = 0;
    transitions.run = true;
});

afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

describe('BelowTheFold', () => {
    it('draws what is on the first screen, and then the rest', async () => {
        placedAt(5000);
        render(
            <>
                <BelowTheFold minHeight={200}>
                    <Content name="below" />
                </BelowTheFold>
                <Content name="above" />
            </>,
        );

        expect(await screen.findByText('below')).toBeVisible();
        expect(seen[0]).toBe('above');
        expect(seen).toContain('below');
    });

    it('makes what is inside the first screen wait as well', () => {
        transitions.run = false;
        vi.spyOn(
            HTMLElement.prototype,
            'getBoundingClientRect',
        ).mockImplementation(function (this: HTMLElement) {
            return {
                top: this.style.minHeight === '100px' ? 0 : 5000,
            } as DOMRect;
        });
        render(
            <>
                <BelowTheFold minHeight={100}>
                    <Content name="on screen" />
                    <BelowTheFold minHeight={200}>
                        <Content name="nested" />
                    </BelowTheFold>
                </BelowTheFold>
                <OpeningEnd />
            </>,
        );

        expect(seen).toEqual(['on screen']);
    });

    it('draws at once after the app has opened, on any page', async () => {
        placedAt(5000);
        render(<OpeningEnd />);
        await new Promise((done) => setTimeout(done, 50));

        const { container } = render(
            <BelowTheFold minHeight={200}>
                <Content name="later" />
            </BelowTheFold>,
        );

        expect(container.innerHTML).toBe('<p>later</p>');
        expect(seen).toEqual(['later']);
    });

    it('draws at once what a scroll brings near', () => {
        transitions.run = false;
        placedAt(5000);
        render(
            <BelowTheFold minHeight={200}>
                <Content name="below" />
            </BelowTheFold>,
        );

        act(() => void window.dispatchEvent(new Event('scroll')));
        expect(seen).toEqual([]);

        placedAt(window.innerHeight + 100);
        act(() => void window.dispatchEvent(new Event('scroll')));
        expect(screen.getByText('below')).toBeVisible();
    });

    it('draws a chart after the figures around it', async () => {
        vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(
            80,
        );
        render(
            <>
                <p>$100</p>
                <AfterTheFigures>
                    <Content name="chart" />
                </AfterTheFigures>
            </>,
        );

        expect(screen.getByText('$100')).toBeVisible();
        expect(seen).toEqual([]);
        expect(await screen.findByText('chart')).toBeVisible();
    });

    it('draws at once when the page opens scrolled', () => {
        placedAt(5000);
        vi.stubGlobal('scrollY', 400);
        const { container } = render(
            <BelowTheFold minHeight={200}>whole</BelowTheFold>,
        );

        expect(container.querySelector('[aria-hidden]')).toBeNull();
    });

    it('draws at once when a reload will put the page back further down', () => {
        placedAt(5000);
        vi.spyOn(window.history, 'state', 'get').mockReturnValue({
            documentScrollPosition: { top: 400, left: 0 },
        });
        const { container } = render(
            <BelowTheFold minHeight={200}>whole</BelowTheFold>,
        );

        expect(container.querySelector('[aria-hidden]')).toBeNull();
    });

    it('is whole in the markup of the server', () => {
        vi.stubGlobal('window', undefined);

        expect(
            renderToString(<BelowTheFold minHeight={200}>whole</BelowTheFold>),
        ).toBe('whole');
    });
});
