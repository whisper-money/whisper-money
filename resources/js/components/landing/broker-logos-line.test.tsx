import { setTranslations } from '@/utils/i18n';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { BrokerLogosLine } from './broker-logos-line';

describe('BrokerLogosLine', () => {
    afterEach(() => {
        cleanup();
        setTranslations({});
    });

    it('names the three brands, emphasised, in one sentence', () => {
        render(<BrokerLogosLine />);

        const line = screen.getByTestId('broker-logos-line');

        expect(line).toHaveTextContent(
            'Also Trade Republic, MyInvestor and Indexa Capital',
        );
        for (const brand of [
            'Trade Republic',
            'MyInvestor',
            'Indexa Capital',
        ]) {
            expect(screen.getByText(brand)).toHaveClass('font-medium');
        }
    });

    it('keeps the logos out of the accessibility tree', () => {
        render(<BrokerLogosLine />);

        const logos = screen
            .getByTestId('broker-logos-line')
            .querySelector('[aria-hidden="true"]');

        expect(logos?.querySelectorAll('img')).toHaveLength(2);
        expect(screen.queryAllByRole('img')).toHaveLength(0);
    });

    it('follows the translated word order', () => {
        setTranslations({
            'Also :tradeRepublic, :myInvestor and :indexaCapital':
                'También :tradeRepublic, :myInvestor e :indexaCapital',
        });

        render(<BrokerLogosLine />);

        expect(screen.getByTestId('broker-logos-line')).toHaveTextContent(
            'También Trade Republic, MyInvestor e Indexa Capital',
        );
        expect(screen.getByText('Indexa Capital')).toHaveClass('font-medium');
    });
});
