import { Button } from '@/components/ui/button';
import {
    Tooltip,
    TooltipContent,
    TooltipProvider,
    TooltipTrigger,
} from '@/components/ui/tooltip';
import { useImportLinkLanding } from '@/hooks/use-import-link-landing';
import { useReadOnly } from '@/hooks/use-read-only';
import { useTransactionDialogData } from '@/hooks/use-transaction-dialog-data';
import { lazyOverlay } from '@/lib/lazy-overlay';
import {
    announceStoppedWrite,
    offlineWriteMessage,
} from '@/lib/offline-write-guard';
import { refreshPageAfterWrite } from '@/lib/refresh-page';
import { __ } from '@/utils/i18n';
import { Upload } from 'lucide-react';
import { useEffect, useState } from 'react';

const ImportTransactionsDrawer = lazyOverlay(() =>
    import('./import-transactions-drawer').then(
        (module) => module.ImportTransactionsDrawer,
    ),
);

export function ImportTransactionsButton() {
    const [drawerOpen, setDrawerOpen] = useState(false);
    const { data: importData, loading, load } = useTransactionDialogData();
    const isReadOnly = useReadOnly();
    const linkedAccountId = useImportLinkLanding('importer');

    const handleOpenDrawer = async () => {
        if (isReadOnly) {
            announceStoppedWrite();

            return;
        }

        if (await load()) {
            setDrawerOpen(true);
        }
    };

    // An emailed import link lands here once the onboarding is over: the
    // importer opens by itself, on the account the link was asked for.
    useEffect(() => {
        if (linkedAccountId) {
            void handleOpenDrawer();
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps -- once, for the landing
    }, [linkedAccountId]);

    return (
        <>
            <TooltipProvider>
                <Tooltip>
                    <TooltipTrigger asChild>
                        <Button
                            variant="ghost"
                            // Icon only at every width: adding a transaction is
                            // the header's labelled action now, and two labels
                            // next to each other read as a pair of equals when
                            // importing is the rarer of the two.
                            className={`h-9 w-9 px-0 has-[>svg]:px-0 ${loading || isReadOnly ? 'cursor-not-allowed opacity-50' : ''}`}
                            onClick={handleOpenDrawer}
                            disabled={loading}
                            aria-disabled={isReadOnly}
                            aria-label={__('Import transactions')}
                        >
                            <Upload className="h-5 w-5" />
                        </Button>
                    </TooltipTrigger>
                    <TooltipContent>
                        {isReadOnly
                            ? offlineWriteMessage()
                            : __('Import transactions from CSV/Excel')}
                    </TooltipContent>
                </Tooltip>
            </TooltipProvider>

            {importData && (
                <ImportTransactionsDrawer
                    open={drawerOpen}
                    onOpenChange={setDrawerOpen}
                    initialAccountId={linkedAccountId}
                    // The page underneath was rendered before the import, so
                    // it only learns about the new rows by re-rendering.
                    onImportComplete={refreshPageAfterWrite}
                    accounts={importData.accounts}
                    categories={importData.categories}
                    banks={importData.banks}
                    automationRules={importData.automationRules}
                />
            )}
        </>
    );
}
