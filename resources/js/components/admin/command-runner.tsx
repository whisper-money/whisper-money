import { run } from '@/actions/App/Http/Controllers/AdminController';
import HeadingSmall from '@/components/heading-small';
import InputError from '@/components/input-error';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    Select,
    SelectContent,
    SelectGroup,
    SelectItem,
    SelectLabel,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { __ } from '@/utils/i18n';
import { Form } from '@inertiajs/react';
import { Check, Copy, Play } from 'lucide-react';
import { useState } from 'react';

export type CommandResult = {
    command: string;
    exit_code: number;
    output: string;
    duration_ms: number;
    ran_at: string;
};

/** Group label to its command lines, each mapped to whether it takes arguments. */
export type CommandGroups = Record<string, Record<string, boolean>>;

/** 44px hit targets on a phone, the usual 36px from `sm` up. */
const CONTROL_HEIGHT = 'h-11 sm:h-9';

function formatDuration(ms: number): string {
    return ms < 1000 ? `${ms}ms` : `${(ms / 1000).toFixed(1)}s`;
}

function CopyOutputButton({ output }: { output: string }) {
    const [copied, setCopied] = useState(false);

    const copy = () => {
        navigator.clipboard.writeText(output).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 2000);
        });
    };

    return (
        <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            onClick={copy}
            aria-label={__('Copy output')}
        >
            {copied ? (
                <Check className="size-3.5" />
            ) : (
                <Copy className="size-3.5" />
            )}
        </Button>
    );
}

export function CommandOutput({ result }: { result: CommandResult }) {
    return (
        <div className="mt-4 overflow-hidden rounded-md border">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b bg-muted px-3 py-2">
                <code className="w-full font-mono text-xs break-all text-muted-foreground sm:w-auto">
                    whisper-money {result.command}
                </code>
                <Badge
                    variant={result.exit_code === 0 ? 'success' : 'destructive'}
                >
                    {__('exit')} {result.exit_code}
                </Badge>
                <span className="text-xs text-muted-foreground">
                    {formatDuration(result.duration_ms)} ·{' '}
                    {new Date(result.ran_at).toLocaleTimeString([], {
                        hour: '2-digit',
                        minute: '2-digit',
                    })}
                </span>
                <div className="ml-auto">
                    <CopyOutputButton output={result.output} />
                </div>
            </div>
            {/* Verbatim: a failure keeps whatever the command managed to print. */}
            <pre className="max-h-44 overflow-auto p-3 font-mono text-xs leading-5 whitespace-pre">
                {result.output}
            </pre>
        </div>
    );
}

/** Every command line, mapped to whether it takes arguments. */
export function flattenCommands(
    commands: CommandGroups,
): Record<string, boolean> {
    return Object.assign({}, ...Object.values(commands));
}

/**
 * Picks one of the curated commands and runs it. The picked command is the
 * caller's, so the list of commands beside the runner can pick one too.
 */
export function CommandRunner({
    commands,
    command,
    onCommandChange,
    result,
}: {
    commands: CommandGroups;
    command: string;
    onCommandChange: (command: string) => void;
    result: CommandResult | null;
}) {
    const takesArguments = flattenCommands(commands);

    return (
        <section>
            <HeadingSmall
                title={__('Run a command')}
                description={__('Only the commands listed here can be run.')}
            />

            <Form
                {...run.form()}
                options={{ preserveScroll: true, preserveState: true }}
                className="mt-4"
                data-test="run-command-form"
            >
                {({ errors, processing }) => (
                    <>
                        <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
                            <div className="flex flex-col gap-2 sm:w-80">
                                <Label htmlFor="command">{__('Command')}</Label>
                                <Select
                                    name="command"
                                    value={command}
                                    onValueChange={onCommandChange}
                                    required
                                >
                                    <SelectTrigger
                                        id="command"
                                        className={CONTROL_HEIGHT}
                                    >
                                        <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {Object.entries(commands).map(
                                            ([group, lines]) => (
                                                <SelectGroup key={group}>
                                                    {/* Server-side group name;
                                                        not a translatable key. */}
                                                    <SelectLabel>
                                                        {group}
                                                    </SelectLabel>
                                                    {Object.keys(lines).map(
                                                        (line) => (
                                                            <SelectItem
                                                                key={line}
                                                                value={line}
                                                                className="font-mono"
                                                            >
                                                                {line}
                                                            </SelectItem>
                                                        ),
                                                    )}
                                                </SelectGroup>
                                            ),
                                        )}
                                    </SelectContent>
                                </Select>
                            </div>

                            <div className="flex flex-col gap-2 sm:max-w-md sm:flex-1">
                                <Label htmlFor="arguments">
                                    {__('Arguments')}{' '}
                                    <span className="font-normal text-muted-foreground">
                                        {__('(optional)')}
                                    </span>
                                </Label>
                                {/* Keyed by command: arguments typed for one
                                    command never ride along to the next. */}
                                <Input
                                    key={command}
                                    id="arguments"
                                    name="arguments"
                                    className={CONTROL_HEIGHT}
                                    placeholder={
                                        takesArguments[command]
                                            ? '--history-days=7'
                                            : __('This command takes none')
                                    }
                                    disabled={!takesArguments[command]}
                                />
                            </div>

                            <Button
                                type="submit"
                                disabled={processing}
                                className={`w-full sm:w-auto ${CONTROL_HEIGHT}`}
                            >
                                {processing ? <Spinner /> : <Play />}
                                {processing ? __('Running…') : __('Run')}
                            </Button>
                        </div>

                        <InputError
                            className="mt-2"
                            message={errors.command ?? errors.arguments}
                        />

                        {result && <CommandOutput result={result} />}
                    </>
                )}
            </Form>
        </section>
    );
}
