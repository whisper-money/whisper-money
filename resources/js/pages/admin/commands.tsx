import {
    commands as commandsIndex,
    index,
} from '@/actions/App/Http/Controllers/AdminController';
import {
    CommandRunner,
    flattenCommands,
    type CommandGroups,
    type CommandResult,
} from '@/components/admin/command-runner';
import HeadingSmall from '@/components/heading-small';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import AdminLayout from '@/layouts/admin/layout';
import AppLayout from '@/layouts/app-layout';
import { cn } from '@/lib/utils';
import { type BreadcrumbItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Head } from '@inertiajs/react';
import { useState } from 'react';

interface Props {
    commands: CommandGroups;
    result: CommandResult | null;
}

const breadcrumbs: BreadcrumbItem[] = [
    { title: 'Admin', href: index().url },
    { title: __('Commands'), href: commandsIndex().url },
];

/** Every allowed command, one card per group; a line picks it in the runner. */
function AvailableCommands({
    commands,
    selected,
    onSelect,
}: {
    commands: CommandGroups;
    selected: string;
    onSelect: (command: string) => void;
}) {
    return (
        <section className="space-y-4">
            <HeadingSmall
                title={__('Available commands')}
                description={__('Pick one to load it into the runner.')}
            />

            <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
                {Object.entries(commands).map(([group, lines]) => (
                    <Card key={group} size="sm" className="gap-3">
                        <CardHeader>
                            {/* Server-side group name; not a translatable key. */}
                            <CardTitle className="text-sm">{group}</CardTitle>
                        </CardHeader>
                        <CardContent className="px-2">
                            <ul className="flex flex-col">
                                {Object.keys(lines).map((line) => (
                                    <li key={line}>
                                        <button
                                            type="button"
                                            onClick={() => onSelect(line)}
                                            aria-pressed={line === selected}
                                            className={cn(
                                                'w-full rounded-md px-2 py-2.5 text-left font-mono text-xs break-all hover:bg-muted focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none sm:py-1.5',
                                                line === selected &&
                                                    'bg-muted font-medium',
                                            )}
                                        >
                                            {line}
                                        </button>
                                    </li>
                                ))}
                            </ul>
                        </CardContent>
                    </Card>
                ))}
            </div>
        </section>
    );
}

/**
 * The curated Artisan commands: run one and read its output here, since
 * `admin/run` redirects back with it.
 */
export default function AdminCommands({ commands, result }: Props) {
    const [command, setCommand] = useState(
        () => Object.keys(flattenCommands(commands))[0],
    );

    const select = (line: string) => {
        setCommand(line);
        document
            .getElementById('command')
            ?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    };

    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Commands')} />

            <AdminLayout
                title={__('Commands')}
                description={__(
                    'Artisan commands that finish in seconds, run from here.',
                )}
            >
                <CommandRunner
                    commands={commands}
                    command={command}
                    onCommandChange={setCommand}
                    result={result}
                />

                <AvailableCommands
                    commands={commands}
                    selected={command}
                    onSelect={select}
                />
            </AdminLayout>
        </AppLayout>
    );
}
