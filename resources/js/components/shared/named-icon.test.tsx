import { NamedIcon } from '@/components/shared/named-icon';
import { CATEGORY_ICONS } from '@/types/category';
import { render, waitFor } from '@testing-library/react';
import { Tag } from 'lucide-react';
import { describe, expect, it } from 'vitest';
import defaultCategories from '../../../../rust/src/actions/default_categories.json';

/** Every value of an `icon` key, however deep. */
function iconsIn(value: unknown): string[] {
    if (typeof value !== 'object' || value === null) {
        return [];
    }
    return Object.entries(value).flatMap(([key, item]) =>
        key === 'icon' ? [item as string] : iconsIn(item),
    );
}

const DEFAULT_ICONS = [...new Set(iconsIn(defaultCategories))];

describe('NamedIcon', () => {
    it('reads the default categories', () => {
        expect(DEFAULT_ICONS.length).toBeGreaterThan(20);
    });

    it.each([...new Set([...CATEGORY_ICONS, ...DEFAULT_ICONS])])(
        'draws %s at once',
        (name) => {
            // No fallback, which would pass for the icon.
            const { container } = render(
                <NamedIcon name={name} fallback={null} />,
            );

            expect(container.querySelector('svg.lucide')).not.toBeNull();
        },
    );

    it('draws the invoices categories stored with a name lucide lacks', () => {
        const { container } = render(<NamedIcon name="FileInvoice" />);

        expect(
            container.querySelector('svg.lucide-receipt-text'),
        ).not.toBeNull();
    });

    it.each([
        ['an icon the form does not offer', 'Rocket', 'lucide-rocket'],
        ['a brand icon lucide removed', 'Github', 'lucide-github'],
    ])('loads %s, keeping its room meanwhile', async (_, name, drawn) => {
        const { container } = render(
            <NamedIcon name={name} className="size-4" />,
        );

        expect(container.querySelector('svg.size-4')).not.toBeNull();
        await waitFor(() =>
            expect(container.querySelector(`svg.${drawn}`)).not.toBeNull(),
        );
    });

    it('draws the fallback for a name that is no icon, or for none', async () => {
        const unknown = render(<NamedIcon name="Nope" fallback={Tag} />);
        await waitFor(() =>
            expect(
                unknown.container.querySelector('svg.lucide-tag'),
            ).not.toBeNull(),
        );

        const none = render(<NamedIcon name={null} fallback={null} />);
        expect(none.container.querySelector('svg')).toBeNull();
    });
});
