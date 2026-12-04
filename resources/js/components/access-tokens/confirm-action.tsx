import { CurrentPasswordField } from '@/components/current-password-field';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { __ } from '@/utils/i18n';
import { useForm } from '@inertiajs/react';
import { type LucideIcon } from 'lucide-react';
import { useRef, useState, type FormEvent } from 'react';
import { toast } from 'sonner';

export function formatDate(value: string | null): string {
    return value ? new Date(value).toLocaleString() : __('Never');
}

/**
 * Options for the visit a confirmed action makes. A refused one (the
 * shared-account block, an expired token) comes back as an error bag; say why
 * instead of closing the dialog silently.
 */
export const confirmedActionVisitOptions = {
    preserveScroll: true,
    preserveState: true,
    onError: (errors: Record<string, string>) =>
        toast.error(Object.values(errors)[0] ?? __('Something went wrong.')),
};

interface TokenActionProps {
    icon: LucideIcon;
    label: string;
    title: string;
    description: string;
    destructive?: boolean;
}

/**
 * The button that opens a token action's dialog.
 */
function TokenActionTrigger({
    icon: Icon,
    label,
    destructive = false,
}: Omit<TokenActionProps, 'title' | 'description'>) {
    return (
        <AlertDialogTrigger asChild>
            <Button
                variant="outline"
                size="sm"
                className={destructive ? 'text-destructive' : undefined}
            >
                <Icon className="h-4 w-4" />
                {label}
            </Button>
        </AlertDialogTrigger>
    );
}

/**
 * The title and description at the top of a token action's dialog.
 */
function TokenActionHeader({
    title,
    description,
}: Pick<TokenActionProps, 'title' | 'description'>) {
    return (
        <AlertDialogHeader>
            <AlertDialogTitle>{title}</AlertDialogTitle>
            <AlertDialogDescription>{description}</AlertDialogDescription>
        </AlertDialogHeader>
    );
}

/**
 * A token or app action that asks for confirmation first, since revoking cuts
 * off whatever uses the current secret.
 */
export function ConfirmTokenAction({
    label,
    title,
    description,
    onConfirm,
    ...trigger
}: TokenActionProps & { onConfirm: () => void }) {
    return (
        <AlertDialog>
            <TokenActionTrigger label={label} {...trigger} />
            <AlertDialogContent>
                <TokenActionHeader title={title} description={description} />
                <AlertDialogFooter>
                    <AlertDialogCancel>{__('Cancel')}</AlertDialogCancel>
                    <AlertDialogAction onClick={onConfirm}>
                        {label}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

/**
 * A token action that requires password confirmation (rotating, which issues
 * a fresh secret): the dialog asks for the current password and posts it to
 * `url`. A wrong password keeps the dialog open with the error under the
 * field; any other refusal closes it with a toast, like `ConfirmTokenAction`.
 */
export function PasswordConfirmTokenAction({
    url,
    label,
    title,
    description,
    ...trigger
}: TokenActionProps & { url: string }) {
    const [open, setOpen] = useState(false);
    const form = useForm({ password: '' });
    const passwordInput = useRef<HTMLInputElement>(null);

    function changeOpen(next: boolean) {
        setOpen(next);

        if (!next) {
            form.reset();
            form.clearErrors();
        }
    }

    function submitPassword(event: FormEvent) {
        event.preventDefault();
        form.post(url, {
            ...confirmedActionVisitOptions,
            onSuccess: () => changeOpen(false),
            onError: (errors) => {
                form.reset('password');

                if (errors.password) {
                    passwordInput.current?.focus();
                } else {
                    changeOpen(false);
                    confirmedActionVisitOptions.onError(errors);
                }
            },
        });
    }

    return (
        <AlertDialog open={open} onOpenChange={changeOpen}>
            <TokenActionTrigger label={label} {...trigger} />
            <AlertDialogContent
                onOpenAutoFocus={(event) => {
                    event.preventDefault();
                    passwordInput.current?.focus();
                }}
            >
                <form onSubmit={submitPassword} className="grid gap-4">
                    <TokenActionHeader
                        title={title}
                        description={description}
                    />
                    <CurrentPasswordField
                        ref={passwordInput}
                        value={form.data.password}
                        onChange={(e) =>
                            form.setData('password', e.target.value)
                        }
                        error={form.errors.password}
                    />
                    <AlertDialogFooter>
                        <AlertDialogCancel type="button">
                            {__('Cancel')}
                        </AlertDialogCancel>
                        <Button type="submit" disabled={form.processing}>
                            {label}
                        </Button>
                    </AlertDialogFooter>
                </form>
            </AlertDialogContent>
        </AlertDialog>
    );
}
