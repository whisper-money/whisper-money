import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { RecurringChargesButton } from './recurring-charges-button';

describe('RecurringChargesButton', () => {
    it('counts the charges left to review', () => {
        render(
            <RecurringChargesButton unreviewedCount={8} onClick={vi.fn()} />,
        );

        const button = screen.getByTestId('recurring-charges-button');

        expect(button.textContent).toContain('Recurring (charges)');
        expect(screen.getByTestId('recurring-charges-count').textContent).toBe(
            '8',
        );
        expect(button.getAttribute('aria-label')).toBe(
            'Recurring, 8 to review',
        );
    });

    it('has no count once every charge is reviewed, or while they load', () => {
        const { rerender } = render(
            <RecurringChargesButton unreviewedCount={0} onClick={vi.fn()} />,
        );

        expect(screen.queryByTestId('recurring-charges-count')).toBe(null);

        rerender(
            <RecurringChargesButton
                unreviewedCount={undefined}
                onClick={vi.fn()}
            />,
        );

        expect(screen.queryByTestId('recurring-charges-count')).toBe(null);
        expect(
            screen
                .getByTestId('recurring-charges-button')
                .getAttribute('aria-label'),
        ).toBe('Recurring (charges)');
    });

    it('is an icon button on a phone, still counting', () => {
        const onClick = vi.fn();

        render(
            <RecurringChargesButton
                unreviewedCount={2}
                onClick={onClick}
                compact
            />,
        );

        const button = screen.getByTestId('recurring-charges-button');

        expect(button.textContent).toBe('2');
        expect(button.className).toContain('size-11');

        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledOnce();
    });
});
