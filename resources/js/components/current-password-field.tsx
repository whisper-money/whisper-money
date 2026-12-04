import InputError from '@/components/input-error';
import { Label } from '@/components/ui/label';
import { PasswordInput } from '@/components/ui/password-input';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { useId, type ComponentProps } from 'react';

/**
 * The user's current password, asked for to confirm a sensitive change (a
 * new e-mail, a new or rotated access token). Sent as `password`, the field
 * the server validates with `current_password`. Works controlled (`value` and
 * `onChange`) or inside an uncontrolled `<Form>`.
 */
export function CurrentPasswordField({
    id,
    error,
    hint,
    className,
    ...props
}: Omit<ComponentProps<typeof PasswordInput>, 'name'> & {
    error?: string;
    hint?: string;
}) {
    const generatedId = useId();
    const inputId = id ?? generatedId;

    return (
        <div className={cn('grid gap-2', className)}>
            <Label htmlFor={inputId}>{__('Current password')}</Label>
            <PasswordInput
                id={inputId}
                name="password"
                autoComplete="current-password"
                required
                aria-invalid={error ? true : undefined}
                {...props}
            />
            {hint && <p className="text-sm text-muted-foreground">{hint}</p>}
            <InputError message={error} />
        </div>
    );
}
