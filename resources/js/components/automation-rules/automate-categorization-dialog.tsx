import { AutomationRuleForm } from '@/components/automation-rules/automation-rule-form';
import { AutomationRulePicker } from '@/components/automation-rules/automation-rule-picker';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    addDescriptionMatchToRuleStructure,
    createDescriptionCondition,
    parseJsonLogic,
    type RuleStructure,
} from '@/lib/rule-builder-utils';
import type { AutomationRule } from '@/types/automation-rule';
import type { Category } from '@/types/category';
import type { Label } from '@/types/label';
import type { ServerTransaction } from '@/types/transaction';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { FilePlus2, ListPlus } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';

export interface AutomateCategorizationCandidate {
    transaction: ServerTransaction;
    /** Null when the transaction is not categorized yet: the user picks one in the form. */
    category: Category | null;
}

interface AutomateCategorizationDialogProps {
    open: boolean;
    candidate: AutomateCategorizationCandidate | null;
    categories: Category[];
    onOpenChange: (open: boolean) => void;
    onSaved?: () => void;
}

type Step = 'choose' | 'create' | 'select-rule' | 'edit';

function descriptionRuleStructure(description: string): RuleStructure {
    return {
        groups: [
            {
                id: crypto.randomUUID(),
                operator: 'or',
                conditions: [createDescriptionCondition(description)],
            },
        ],
        groupOperator: 'or',
    };
}

export function AutomateCategorizationDialog({
    open,
    candidate,
    categories,
    onOpenChange,
    onSaved,
}: AutomateCategorizationDialogProps) {
    const { automationRules: rawRules, labels } = usePage<{
        automationRules: AutomationRule[];
        labels: Label[];
    }>().props;
    const rules = useMemo(
        () =>
            rawRules.map((rule) => ({
                ...rule,
                rules_json:
                    typeof rule.rules_json === 'string'
                        ? JSON.parse(rule.rules_json)
                        : rule.rules_json,
            })),
        [rawRules],
    );
    const [step, setStep] = useState<Step>('choose');
    const [selectedRule, setSelectedRule] = useState<AutomationRule | null>(
        null,
    );

    useEffect(() => {
        if (open) {
            setStep('choose');
            setSelectedRule(null);
        }
    }, [open, candidate]);

    if (!candidate) {
        return null;
    }

    // Rules match the text the bank or the file sent, not the name the user
    // gave the row, so the rule starts from that text.
    const renamedTo = candidate.transaction.description;
    const description = candidate.transaction.source_description || renamedTo;
    const isRenamed = description !== renamedTo;
    const createInitialStructure = descriptionRuleStructure(description);
    const editInitialStructure = selectedRule
        ? addDescriptionMatchToRuleStructure(
              parseJsonLogic(selectedRule.rules_json),
              description,
          )
        : undefined;

    const handleSaved = () => {
        onOpenChange(false);
        onSaved?.();
    };

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="overflow-x-hidden sm:max-w-[680px]">
                <DialogHeader>
                    <DialogTitle>
                        {step === 'create'
                            ? __('Create Automation Rule')
                            : step === 'edit'
                              ? __('Edit Automation Rule')
                              : __('Create rule')}
                    </DialogTitle>
                    <DialogDescription>
                        {__(
                            'Create or update a rule so future transactions with this description are categorized automatically.',
                        )}
                    </DialogDescription>
                </DialogHeader>

                <div className="rounded border-l-primary/60 bg-muted/40 px-4 py-3 text-sm">
                    <div className="text-xs font-medium tracking-wide text-muted-foreground uppercase">
                        {__('Transaction')}
                    </div>
                    {candidate.category && (
                        <div className="mt-1 font-medium text-foreground">
                            {candidate.category.name}
                        </div>
                    )}
                    <div className="mt-1 line-clamp-2 text-muted-foreground">
                        {description}
                    </div>
                    {isRenamed && (
                        <p
                            className="mt-2 text-xs break-words text-muted-foreground"
                            data-testid="rule-matches-original-description"
                        >
                            {__(
                                'Rules match the original text from your bank or file, not the name you gave it (“:name”).',
                                { name: renamedTo },
                            )}
                        </p>
                    )}
                </div>

                {step === 'choose' && (
                    <div className="grid gap-3">
                        <h4 className="text-sm font-medium opacity-75">
                            {__('What do you want to do?')}
                        </h4>
                        <Button
                            type="button"
                            variant="outline"
                            className="h-auto items-start justify-start gap-3 p-4 text-left whitespace-normal"
                            onClick={() => setStep('create')}
                        >
                            <FilePlus2 className="mt-0.5 h-5 w-5" />
                            <span className="min-w-0 flex-1 whitespace-normal">
                                <span className="block font-medium whitespace-normal">
                                    {__('Create a new rule')}
                                </span>
                                <span className="mt-1 block text-sm leading-5 break-words whitespace-normal text-muted-foreground">
                                    {candidate.category
                                        ? __(
                                              'Start with this category and transaction description.',
                                          )
                                        : __(
                                              'Start with this transaction description.',
                                          )}
                                </span>
                            </span>
                        </Button>
                        <Button
                            type="button"
                            variant="outline"
                            className="h-auto items-start justify-start gap-3 p-4 text-left whitespace-normal"
                            onClick={() => setStep('select-rule')}
                            disabled={rules.length === 0}
                        >
                            <ListPlus className="mt-0.5 h-5 w-5" />
                            <span className="min-w-0 flex-1 whitespace-normal">
                                <span className="block font-medium whitespace-normal">
                                    {__('Modify an existing rule')}
                                </span>
                                <span className="mt-1 block text-sm leading-5 break-words whitespace-normal text-muted-foreground">
                                    {rules.length === 0
                                        ? __('No automation rules available.')
                                        : __('Add this description to a rule.')}
                                </span>
                            </span>
                        </Button>
                    </div>
                )}

                {step === 'select-rule' && (
                    <AutomationRulePicker
                        rules={rules}
                        onBack={() => setStep('choose')}
                        onSelect={(rule) => {
                            setSelectedRule(rule);
                            setStep('edit');
                        }}
                    />
                )}

                {step === 'create' && (
                    <AutomationRuleForm
                        mode="create"
                        categories={categories}
                        labels={labels}
                        initialTitle={candidate.category?.name}
                        initialRuleStructure={createInitialStructure}
                        initialCategoryId={
                            candidate.category
                                ? String(candidate.category.id)
                                : undefined
                        }
                        onCancel={() => setStep('choose')}
                        onSuccess={handleSaved}
                    />
                )}

                {step === 'edit' && selectedRule && editInitialStructure && (
                    <AutomationRuleForm
                        key={`${selectedRule.id}-${description}`}
                        mode="edit"
                        rule={selectedRule}
                        categories={categories}
                        labels={labels}
                        initialRuleStructure={editInitialStructure}
                        onCancel={() => setStep('select-rule')}
                        onSuccess={handleSaved}
                    />
                )}
            </DialogContent>
        </Dialog>
    );
}
