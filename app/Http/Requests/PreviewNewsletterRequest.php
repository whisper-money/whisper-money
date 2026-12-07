<?php

namespace App\Http\Requests;

/**
 * The editor's unsaved content, rendered for the live preview. Every text
 * field may still be empty: a half-written draft previews as it stands.
 */
class PreviewNewsletterRequest extends SaveNewsletterRequest
{
    /**
     * @return array<string, array<int, mixed>>
     */
    public function rules(): array
    {
        return self::fieldRules(required: false);
    }
}
