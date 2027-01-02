import { render, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';
import { describe, expect, it, vi } from 'vitest';
import { lazyOverlay } from './lazy-overlay';

vi.mock('sonner', () => ({ toast: { error: vi.fn() } }));

interface Props {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    title: string;
}

function Dialog({ open, title }: Props) {
    return (
        <div data-testid="dialog" data-open={open}>
            {title}
        </div>
    );
}

describe('lazyOverlay', () => {
    it('loads its code the first time it opens and then stays mounted', async () => {
        const load = vi.fn(async () => Dialog);
        const Overlay = lazyOverlay(load);
        const { rerender } = render(
            <Overlay open={false} title="Support" onOpenChange={vi.fn()} />,
        );

        expect(load).not.toHaveBeenCalled();
        expect(screen.queryByTestId('dialog')).toBeNull();

        rerender(<Overlay open title="Support" onOpenChange={vi.fn()} />);

        expect(await screen.findByTestId('dialog')).toHaveTextContent(
            'Support',
        );

        rerender(
            <Overlay open={false} title="Support" onOpenChange={vi.fn()} />,
        );

        expect(screen.getByTestId('dialog')).toHaveAttribute(
            'data-open',
            'false',
        );
        expect(load).toHaveBeenCalledTimes(1);
    });

    it('says so and closes when its code cannot load, and tries again the next time', async () => {
        vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false);
        const load = vi
            .fn(async () => Dialog)
            .mockRejectedValueOnce(
                new TypeError('Failed to fetch dynamically imported module'),
            );
        const Overlay = lazyOverlay(load);
        const props = { title: 'Support', onOpenChange: vi.fn() };
        const { rerender } = render(<Overlay open {...props} />);

        await waitFor(() =>
            expect(props.onOpenChange).toHaveBeenCalledWith(false),
        );
        expect(toast.error).toHaveBeenCalledOnce();

        rerender(<Overlay open={false} {...props} />);
        rerender(<Overlay open {...props} />);

        expect(await screen.findByTestId('dialog')).toBeVisible();
    });
});
