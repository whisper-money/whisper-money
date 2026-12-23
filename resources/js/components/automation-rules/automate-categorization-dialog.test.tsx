import type { RuleStructure } from '@/lib/rule-builder-utils';
import type { ServerTransaction } from '@/types/transaction';
import { fireEvent, render, screen } from '@testing-library/react';
import type React from 'react';
import { describe, expect, it, vi } from 'vitest';

import { AutomateCategorizationDialog } from './automate-categorization-dialog';

const formProps = vi.hoisted(() => ({
    initialRuleStructure: null as RuleStructure | null,
}));

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({ props: { automationRules: [], labels: [] } }),
}));

vi.mock('@/components/automation-rules/automation-rule-form', () => ({
    AutomationRuleForm: (props: { initialRuleStructure: RuleStructure }) => {
        formProps.initialRuleStructure = props.initialRuleStructure;
        return null;
    },
}));

vi.mock('@/components/ui/dialog', () => ({
    Dialog: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogContent: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogDescription: ({ children }: { children: React.ReactNode }) => (
        <p>{children}</p>
    ),
    DialogHeader: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
    DialogTitle: ({ children }: { children: React.ReactNode }) => (
        <h2>{children}</h2>
    ),
}));

const transaction = {
    id: 'tx-bank',
    description: 'Mercadona weekly shop',
    source_description: 'COMPRA TARJ 4512 MERCADONA SA',
} as ServerTransaction;

function renderDialog(candidate: ServerTransaction) {
    render(
        <AutomateCategorizationDialog
            open
            candidate={{ transaction: candidate, category: null }}
            categories={[]}
            onOpenChange={vi.fn()}
        />,
    );
}

function createdRuleDescription(): unknown {
    fireEvent.click(screen.getByText('Create a new rule'));

    return formProps.initialRuleStructure?.groups[0].conditions[0].value;
}

describe('AutomateCategorizationDialog', () => {
    it('starts the rule from the original text of a renamed transaction', () => {
        renderDialog(transaction);

        expect(createdRuleDescription()).toBe('COMPRA TARJ 4512 MERCADONA SA');
        expect(
            screen.getByTestId('rule-matches-original-description'),
        ).toHaveTextContent('Mercadona weekly shop');
    });

    it('says nothing about the original when the transaction keeps it', () => {
        renderDialog({
            ...transaction,
            description: 'COMPRA TARJ 4512 MERCADONA SA',
        });

        expect(createdRuleDescription()).toBe('COMPRA TARJ 4512 MERCADONA SA');
        expect(
            screen.queryByTestId('rule-matches-original-description'),
        ).not.toBeInTheDocument();
    });

    it('falls back to the description until the backfill reaches the row', () => {
        renderDialog({ ...transaction, source_description: null });

        expect(createdRuleDescription()).toBe('Mercadona weekly shop');
        expect(
            screen.queryByTestId('rule-matches-original-description'),
        ).not.toBeInTheDocument();
    });
});
