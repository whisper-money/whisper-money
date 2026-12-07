<?php

namespace App\Http\Requests;

use App\Models\Newsletter;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Rule;

/**
 * A newsletter draft as the admin editor saves it: both language versions
 * and the sender, picked from the closed list in `mail.newsletter_senders`.
 */
class SaveNewsletterRequest extends FormRequest
{
    /** Bodies are Markdown typed by hand; this is far beyond any real one. */
    private const BODY_MAX = 100_000;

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
        return self::fieldRules(required: true);
    }

    /**
     * The rules for every field, required for a save and all optional for
     * the preview, which renders whatever is typed so far.
     *
     * @return array<string, array<int, mixed>>
     */
    public static function fieldRules(bool $required): array
    {
        $presence = $required ? 'required' : 'nullable';

        return [
            'subject_es' => [$presence, 'string', 'max:255'],
            'subject_en' => [$presence, 'string', 'max:255'],
            'preheader_es' => ['nullable', 'string', 'max:255'],
            'preheader_en' => ['nullable', 'string', 'max:255'],
            'body_es' => [$presence, 'string', 'max:'.self::BODY_MAX],
            'body_en' => [$presence, 'string', 'max:'.self::BODY_MAX],
            'sender' => ['required', 'string', Rule::in(Newsletter::senderKeys())],
        ];
    }
}
