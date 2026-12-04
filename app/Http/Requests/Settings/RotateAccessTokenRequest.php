<?php

namespace App\Http\Requests\Settings;

use App\Http\Requests\Settings\Concerns\ConfirmsCurrentPassword;
use Illuminate\Contracts\Validation\ValidationRule;
use Illuminate\Foundation\Http\FormRequest;

/**
 * Rotating a personal access token (API or MCP) issues a fresh secret, so it
 * requires password confirmation, like creating one. Ownership and plan are
 * checked by the controller.
 */
class RotateAccessTokenRequest extends FormRequest
{
    use ConfirmsCurrentPassword;

    public function authorize(): bool
    {
        return true;
    }

    /**
     * Get the validation rules that apply to the request.
     *
     * @return array<string, ValidationRule|array<mixed>|string>
     */
    public function rules(): array
    {
        return $this->currentPasswordRules();
    }
}
