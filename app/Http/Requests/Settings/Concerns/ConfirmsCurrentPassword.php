<?php

namespace App\Http\Requests\Settings\Concerns;

/**
 * For settings changes that require password confirmation: changing the login
 * e-mail, or creating and rotating long-lived access tokens. A signed-in
 * session alone is not enough for these; the user re-enters their password.
 */
trait ConfirmsCurrentPassword
{
    /**
     * @return array{password: list<string>}
     */
    protected function currentPasswordRules(): array
    {
        return ['password' => ['required', 'string', 'current_password']];
    }
}
