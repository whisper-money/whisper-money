import {
    show,
    updateArchived,
} from '@/actions/App/Http/Controllers/AccountController';
import { BankLogo } from '@/components/bank-logo';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import {
    Collapsible,
    CollapsibleContent,
    CollapsibleTrigger,
} from '@/components/ui/collapsible';
import { type Account, formatAccountType } from '@/types/account';
import { __ } from '@/utils/i18n';
import { Link, router } from '@inertiajs/react';
import { ArchiveRestore, ChevronDown, ChevronRight } from 'lucide-react';
import { useState } from 'react';

export type ArchivedAccount = Pick<
    Account,
    'id' | 'name' | 'type' | 'currency_code' | 'archived_at' | 'bank'
>;

/**
 * Archived accounts stay out of the accounts list, its order and its totals;
 * this collapsed section at the bottom is where they can be opened or brought
 * back. Unarchiving needs no warning, archiving explains itself in
 * ArchiveAccountDialog first.
 */
export function ArchivedAccountsSection({
    accounts,
}: {
    accounts: ArchivedAccount[];
}) {
    const [open, setOpen] = useState(false);
    const [restoringId, setRestoringId] = useState<string | null>(null);

    if (accounts.length === 0) {
        return null;
    }

    function unarchive(account: ArchivedAccount) {
        setRestoringId(account.id);
        router.patch(
            updateArchived.url(account.id),
            { archived: false },
            {
                preserveScroll: true,
                onFinish: () => setRestoringId(null),
            },
        );
    }

    return (
        <Collapsible
            open={open}
            onOpenChange={setOpen}
            className="flex flex-col gap-4"
        >
            <CollapsibleTrigger className="flex cursor-pointer items-center gap-2 self-start text-lg font-medium text-muted-foreground">
                {open ? (
                    <ChevronDown className="size-4" aria-hidden />
                ) : (
                    <ChevronRight className="size-4" aria-hidden />
                )}
                {__('Archived accounts (:count)', { count: accounts.length })}
            </CollapsibleTrigger>
            <CollapsibleContent>
                <Card className="gap-0 divide-y py-0">
                    {accounts.map((account) => (
                        <div
                            key={account.id}
                            className="flex items-center gap-3 px-4 py-3"
                        >
                            <BankLogo
                                src={account.bank?.logo}
                                name={account.bank?.name ?? account.name}
                                className="size-8 shrink-0"
                                fallback="icon"
                            />
                            <div className="flex min-w-0 flex-1 flex-col">
                                <Link
                                    href={show.url(account.id)}
                                    className="truncate font-medium hover:underline"
                                >
                                    {account.name}
                                </Link>
                                <span className="truncate text-sm text-muted-foreground">
                                    {[
                                        account.bank?.name,
                                        formatAccountType(account.type),
                                        account.currency_code,
                                    ]
                                        .filter(Boolean)
                                        .join(' · ')}
                                </span>
                            </div>
                            <Button
                                variant="outline"
                                size="sm"
                                disabled={restoringId === account.id}
                                onClick={() => unarchive(account)}
                                aria-label={__('Unarchive :name', {
                                    name: account.name,
                                })}
                            >
                                <ArchiveRestore
                                    className="size-4"
                                    aria-hidden
                                />
                                {__('Unarchive')}
                            </Button>
                        </div>
                    ))}
                </Card>
            </CollapsibleContent>
        </Collapsible>
    );
}
