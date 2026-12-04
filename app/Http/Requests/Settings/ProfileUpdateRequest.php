<?php

namespace App\Http\Requests\Settings;

use App\Enums\Locale;
use App\Http\Requests\Settings\Concerns\ConfirmsCurrentPassword;
use App\Models\User;
use App\Services\CurrencyOptions;
use App\Services\FormatLocaleOptions;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Rule;

class ProfileUpdateRequest extends FormRequest
{
    use ConfirmsCurrentPassword;

    /**
     * Get the validation rules that apply to the request.
     *
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        $currencyOptions = app(CurrencyOptions::class);

        return [
            'name' => ['required', 'string', 'max:255'],

            'email' => [
                'required',
                'string',
                'lowercase',
                'email',
                'max:255',
                Rule::unique(User::class)->ignore($this->user()->id),
            ],
            'currency_code' => ['required', 'string', 'max:3', Rule::in($currencyOptions->primaryCodes())],
            'locale' => ['nullable', 'string', Rule::enum(Locale::class)],
            // A closed list, because an unknown tag is not a cosmetic problem:
            // every `Intl` constructor throws `RangeError` on a malformed one
            // and takes the whole screen with it.
            'format_locale' => ['nullable', 'string', Rule::in(app(FormatLocaleOptions::class)->codes())],
            ...($this->changesEmail() ? $this->currentPasswordRules() : []),
        ];
    }

    /**
     * Whether the submitted e-mail differs from the current one. Changing the
     * login e-mail requires password confirmation; saving the rest of the
     * profile with the same e-mail does not.
     */
    protected function changesEmail(): bool
    {
        return $this->input('email') !== $this->user()->email;
    }

    /**
     * The profile attributes to save: everything validated except the
     * password, which only confirms the change.
     *
     * @return array<string, mixed>
     */
    public function profileAttributes(): array
    {
        return $this->safe()->except('password');
    }
}
