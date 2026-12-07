<?php

namespace App\Http\Requests;

use Carbon\CarbonImmutable;
use Illuminate\Foundation\Http\FormRequest;
use Illuminate\Validation\Validator;

/**
 * "Send now" or "schedule" from the confirmation dialog. The admin types the
 * date and time in Madrid time, whatever their browser's zone, and must type
 * the confirmation word before anything goes out.
 */
class SendNewsletterRequest extends FormRequest
{
    /** The zone the admin schedules in; the newsletter stores UTC. */
    public const TIMEZONE = 'Europe/Madrid';

    /** What the `datetime-local` input submits. */
    private const DATETIME_FORMAT = 'Y-m-d\TH:i';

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
        return [
            'when' => ['required', 'in:now,later'],
            'scheduled_at' => ['required_if:when,later', 'nullable', 'date_format:'.self::DATETIME_FORMAT],
            'confirmation' => ['required', 'string'],
        ];
    }

    /**
     * The word the admin must type, in the language the dialog shows it in.
     */
    public static function confirmationWord(): string
    {
        return __('SEND');
    }

    /**
     * @return array<int, callable(Validator): void>
     */
    public function after(): array
    {
        return [
            function (Validator $validator): void {
                if ($validator->errors()->isNotEmpty()) {
                    return;
                }

                if (mb_strtoupper(trim((string) $this->input('confirmation'))) !== self::confirmationWord()) {
                    $validator->errors()->add('confirmation', __('Type :word to confirm.', ['word' => self::confirmationWord()]));
                }

                if (! $this->sendsNow()) {
                    $this->validateScheduledAt($validator);
                }
            },
        ];
    }

    /**
     * Future, and a time Madrid clocks actually show: the hour skipped when
     * summer time starts would otherwise be moved an hour on, silently.
     */
    private function validateScheduledAt(Validator $validator): void
    {
        $at = $this->scheduledAt();

        if ($at->format(self::DATETIME_FORMAT) !== $this->input('scheduled_at')) {
            $validator->errors()->add('scheduled_at', __('That time does not exist in :zone: the clocks go forward then.', ['zone' => self::TIMEZONE]));

            return;
        }

        if (! $at->isFuture()) {
            $validator->errors()->add('scheduled_at', __('Pick a time in the future.'));
        }
    }

    public function sendsNow(): bool
    {
        return $this->input('when') === 'now';
    }

    /**
     * The time the admin typed, read as Madrid time.
     */
    public function scheduledAt(): CarbonImmutable
    {
        // `|` zeroes the fields the format leaves out (the seconds), which
        // would otherwise be taken from the current time.
        return CarbonImmutable::createFromFormat(self::DATETIME_FORMAT.'|', (string) $this->input('scheduled_at'), self::TIMEZONE);
    }
}
