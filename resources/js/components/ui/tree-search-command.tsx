import { Command } from '@/components/ui/command';
import { useFirstMatchHighlight } from '@/hooks/use-first-match-highlight';
import { type ReactNode } from 'react';

/**
 * A `Command` whose list the caller filters with `searchTree`, so cmdk's own
 * filter is off unless `shouldFilter` says otherwise. While searching it highlights `firstMatch`, the value of the first row that matches by its
 * own name, rather than the parent listed above it for context.
 */
export function TreeSearchCommand({
    query,
    firstMatch,
    shouldFilter = false,
    children,
}: {
    query: string;
    firstMatch: string | undefined;
    shouldFilter?: boolean;
    children: ReactNode;
}) {
    const highlight = useFirstMatchHighlight(query, firstMatch);

    return (
        <Command shouldFilter={shouldFilter} {...highlight}>
            {children}
        </Command>
    );
}
