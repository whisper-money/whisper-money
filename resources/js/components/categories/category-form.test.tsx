import { CategoryForm } from '@/components/categories/category-form';
import { type CategoryIcon } from '@/types/category';
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

describe('CategoryForm', () => {
    it.each([
        ['FileInvoice', 'lucide-receipt-text'],
        ['House', 'lucide-house'],
        ['Car', 'lucide-car'],
    ])('keeps the stored icon %s', (icon, drawn) => {
        const { container } = render(
            <CategoryForm
                action={{ action: '/settings/categories/1', method: 'post' }}
                categories={[]}
                defaults={{
                    name: 'Invoices',
                    icon: icon as CategoryIcon,
                    color: 'stone',
                    type: 'expense',
                }}
                submitLabel="Update"
                processingLabel="Updating..."
                onOpenChange={() => {}}
            />,
        );

        const [trigger] = screen
            .getAllByRole('combobox')
            .filter((box) => box.textContent?.includes(icon));
        expect(trigger?.querySelector(`svg.${drawn}`)).toBeTruthy();
        expect(new FormData(container.querySelector('form')!).get('icon')).toBe(
            icon,
        );
    });
});
