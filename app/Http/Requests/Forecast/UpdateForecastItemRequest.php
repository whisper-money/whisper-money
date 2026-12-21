<?php

namespace App\Http\Requests\Forecast;

use App\Enums\ForecastFrequency;
use App\Services\Forecast\Data\ExpandableItem;
use App\Services\Forecast\Data\ForecastItemEdit;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\OccurrenceExpander;
use Illuminate\Validation\Rule;
use Illuminate\Validation\Validator;

/**
 * A change to one occurrence of a line ("only this month") or to it and
 * every one after it ("from this month on"). `occurrence_date` is the date
 * the schedule gives the occurrence. The amount comes positive and keeps
 * the line's sign; a new repetition only applies from here on.
 */
class UpdateForecastItemRequest extends ForecastItemActionRequest
{
    /**
     * @return array<string, mixed>
     */
    public function rules(): array
    {
        return [
            'scope' => ['required', Rule::in(['occurrence', 'from_here'])],
            'occurrence_date' => ['required', 'date_format:Y-m-d'],
            'amount' => ['nullable', 'integer', 'min:1', 'max:'.self::MAX_AMOUNT],
            'frequency' => ['nullable', 'prohibited_unless:scope,from_here', Rule::enum(ForecastFrequency::class)],
            'day' => ['nullable', 'integer', 'between:1,31'],
        ];
    }

    public function after(): array
    {
        return [
            function (Validator $validator): void {
                if ($validator->errors()->isNotEmpty()) {
                    return;
                }

                $date = $this->occurrenceDate();

                if (! $this->isScheduled($date) || ! $this->editWindow()->allowsOccurrence($this->user(), $this->item(), $date)) {
                    $validator->errors()->add('occurrence_date', __('This month can no longer be changed.'));

                    return;
                }

                if ($this->day() !== null && ! $this->editWindow()->allowsNewDate($this->user(), ForecastCalendar::onDay($date, $this->day()))) {
                    $validator->errors()->add('day', __('Choose a day from today within the months you can plan.'));
                }
            },
        ];
    }

    /**
     * The change as the writer applies it (see ForecastItemWriter::change()).
     */
    public function edit(): ForecastItemEdit
    {
        return ForecastItemEdit::fromInput($this->item(), $this->editFields());
    }

    /**
     * The fields that describe the change, as validated.
     *
     * @return array<string, mixed>
     */
    public function editFields(): array
    {
        return $this->safe()->only(['scope', 'occurrence_date', 'amount', 'frequency', 'day']);
    }

    private function occurrenceDate(): string
    {
        return (string) $this->input('occurrence_date');
    }

    private function day(): ?int
    {
        return $this->filled('day') ? (int) $this->input('day') : null;
    }

    /**
     * Whether the schedule puts an occurrence on the date. Overrides are left
     * out, so the occurrence is found on its own date even once moved.
     */
    private function isScheduled(string $date): bool
    {
        return app(OccurrenceExpander::class)->expand([ExpandableItem::fromModel($this->item())->withoutOverrides()], $date, $date) !== [];
    }
}
