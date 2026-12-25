import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { MonthlySwitchNotice } from './monthly-switch-notice';

const mocks = vi.hoisted(() => ({
    routerDelete: vi.fn(),
    captureEvent: vi.fn(),
    toastSuccess: vi.fn(),
    errors: {} as Record<string, string>,
}));

vi.mock('@/lib/posthog', () => ({ captureEvent: mocks.captureEvent }));
vi.mock('sonner', () => ({ toast: { success: mocks.toastSuccess } }));
vi.mock('@inertiajs/react', () => ({
    router: { delete: mocks.routerDelete },
    usePage: () => ({ props: { errors: mocks.errors } }),
}));

function renderNotice(price: number | null = 8.99) {
    render(
        <MonthlySwitchNotice
            monthlySwitch={{
                switchesAt: new Date(2027, 1, 14, 12).toISOString(),
                price,
            }}
            currency="EUR"
            locale="en"
        />,
    );
}

describe('MonthlySwitchNotice', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.errors = {};
    });

    it('says when the yearly plan moves to monthly and at what price', () => {
        renderNotice();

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
        renderNotice(null);

        expect(
            screen.getByText(
                'Your yearly plan is not renewed. From Feb 14, 2027 you pay month by month, and you can cancel any month.',
            ),
        ).toBeInTheDocument();
    });

    it('keeps the yearly plan, and reports it once the server undid the switch', () => {
        mocks.routerDelete.mockImplementation(
            (_url: string, options: { onSuccess?: (page: unknown) => void }) =>
                options.onSuccess?.({
                    props: { flash: { success: 'Your plan stays yearly.' } },
                }),
        );
        renderNotice();

        fireEvent.click(screen.getByTestId('keep-yearly'));

        expect(mocks.routerDelete).toHaveBeenCalledWith(
            '/settings/billing/monthly-switch',
            expect.anything(),
        );
        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'subscription_monthly_switch_undone',
            { source: 'billing' },
        );
        expect(mocks.toastSuccess).toHaveBeenCalledWith(
            'Your plan stays yearly.',
        );
    });

    it('does not report an undo the server refused', () => {
        mocks.routerDelete.mockImplementation(
            (_url: string, options: { onSuccess?: (page: unknown) => void }) =>
                options.onSuccess?.({
                    props: { errors: { monthlySwitch: 'Nope' }, flash: {} },
                }),
        );
        mocks.errors = { monthlySwitch: 'We could not update your plan.' };
        renderNotice();

        fireEvent.click(screen.getByTestId('keep-yearly'));

        expect(mocks.captureEvent).not.toHaveBeenCalled();
        expect(
            screen.getByText('We could not update your plan.'),
        ).toBeInTheDocument();
    });
});
