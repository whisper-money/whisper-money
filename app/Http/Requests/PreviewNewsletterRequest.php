<?php

namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

/**
 * The editor's unsaved content, rendered for the live preview. Every text
 * field may still be empty: a half-written draft previews as it stands.
 */
class PreviewNewsletterRequest extends FormRequest
{
    /**
     * The route is already behind the `admin` middleware.
     */
    public function authorize(): bool
    {
        return true;
    }

    /**
     * @return array<string, array<int, mixed>>
     */
    public function rules(): array
    {
        return SaveNewsletterRequest::fieldRules(required: false);
    }
}
