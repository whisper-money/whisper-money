import { NamedIcon } from '@/components/shared/named-icon';
import { render, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

vi.mock('@/components/shared/any-lucide-icon', () => {
    throw new Error('Failed to fetch dynamically imported module');
});

it('draws the fallback when the whole icon set cannot load', async () => {
    const { container } = render(<NamedIcon name="Rocket" />);

    await waitFor(() =>
        expect(
            container.querySelector('.lucide-circle-question-mark'),
        ).not.toBeNull(),
    );
});
