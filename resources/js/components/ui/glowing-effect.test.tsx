import { GlowingEffect } from '@/components/ui/glowing-effect';
import { render, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

vi.mock('motion/react', () => {
    throw new Error('Failed to fetch dynamically imported module');
});

it('still turns, and rejects nothing, when its animation library cannot load', async () => {
    const rejected = vi.fn();
    process.on('unhandledRejection', rejected);
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
        left: 0,
        top: 0,
        width: 200,
        height: 100,
    } as DOMRect);
    const { container } = render(
        <GlowingEffect disabled={false} proximity={64} inactiveZone={0.01} />,
    );

    document.body.dispatchEvent(
        Object.assign(new Event('pointermove', { bubbles: true }), {
            x: 190,
            y: 50,
        }),
    );

    await waitFor(() =>
        expect(container.querySelector('[style*="--start: 90"]')).not.toBeNull(),
    );
    expect(rejected).not.toHaveBeenCalled();
    process.off('unhandledRejection', rejected);
});
