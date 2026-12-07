import { update } from '@/routes/password';
import { __ } from '@/utils/i18n';
import { Form, Head } from '@inertiajs/react';

import InputError from '@/components/input-error';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { PasswordInput } from '@/components/ui/password-input';
import { Spinner } from '@/components/ui/spinner';
import AuthLayout from '@/layouts/auth-layout';

interface ResetPasswordProps {
    token: string;
    /** Null when the reset link was opened without its `?email=` query. */
    email: string | null;
}

export default function ResetPassword({ token, email }: ResetPasswordProps) {
    const hasEmail = Boolean(email);

    return (
        <AuthLayout
            title={__('Reset password')}
            description={__('Please enter your new password below')}
        >
            <Head title={__('Reset password')} />

            <Form
                {...update.form()}
                transform={(data) => ({ ...data, token })}
                resetOnSuccess={['password', 'password_confirmation']}
            >
                {({ processing, errors }) => (
                    <div className="grid gap-6">
                        <div className="grid gap-2">
                            <Label htmlFor="email">{__('Email')}</Label>
                            <Input
                                id="email"
                                type="email"
                                name="email"
                                autoComplete="email"
                                className="mt-1 block w-full"
                                value={email || undefined}
                                readOnly={hasEmail}
                                required={!hasEmail}
                                autoFocus={!hasEmail}
                                placeholder={
                                    hasEmail
                                        ? undefined
                                        : __('email@example.com')
                                }
                            />

                            <InputError
                                message={errors.email}
                                className="mt-2"
                            />
                        </div>

                        <div className="grid gap-2">
                            <Label htmlFor="password">{__('Password')}</Label>
                            <PasswordInput
                                id="password"
                                name="password"
                                autoComplete="new-password"
                                className="mt-1 block w-full"
                                autoFocus={hasEmail}
                                placeholder={__('Password')}
                            />

                            <InputError message={errors.password} />
                        </div>

                        <div className="grid gap-2">
                            <Label htmlFor="password_confirmation">
                                {__('Confirm password')}
                            </Label>
                            <PasswordInput
                                id="password_confirmation"
                                name="password_confirmation"
                                autoComplete="new-password"
                                className="mt-1 block w-full"
                                placeholder={__('Confirm password')}
                            />

                            <InputError
                                message={errors.password_confirmation}
                                className="mt-2"
                            />
                        </div>

                        <Button
                            type="submit"
                            className="mt-4 w-full"
                            disabled={processing}
                            data-test="reset-password-button"
                        >
                            {processing && <Spinner />}
                            {__('Reset password')}
                        </Button>
                    </div>
                )}
            </Form>
        </AuthLayout>
    );
}
