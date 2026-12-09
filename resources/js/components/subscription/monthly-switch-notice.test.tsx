import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { MonthlySwitchNotice } from './monthly-switch-notice';

describe('MonthlySwitchNotice', () => {
    it('says when the yearly plan moves to monthly and at what price', () => {
        render(
            <MonthlySwitchNotice
                monthlySwitch={{
                    switchesAt: '2027-02-14T10:00:00+00:00',
                    price: 8.99,
                }}
                currency="EUR"
                locale="en"
            />,
        );

        expect(
            screen.getByText('Your plan moves to monthly on Feb 14, 2027'),
        ).toBeInTheDocument();
        expect(
            screen.getByText(
                'Your yearly plan is not renewed. From Feb 14, 2027 you pay €8.99 a month, and you can cancel any month.',
            ),
        ).toBeInTheDocument();
    });

    it('leaves the price out when it is not known', () => {
        render(
            <MonthlySwitchNotice
                monthlySwitch={{
                    switchesAt: '2027-02-14T10:00:00+00:00',
                    price: null,
                }}
                currency="EUR"
                locale="en"
            />,
        );

        expect(
            screen.getByText(
                'Your yearly plan is not renewed. From Feb 14, 2027 you pay month by month, and you can cancel any month.',
            ),
        ).toBeInTheDocument();
    });
});
