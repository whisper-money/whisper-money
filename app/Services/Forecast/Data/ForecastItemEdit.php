<?php

namespace App\Services\Forecast\Data;

use App\Enums\ForecastFrequency;
use App\Models\ForecastItem;
use App\Services\Forecast\ForecastCalendar;
use App\Services\Forecast\ForecastItemWriter;

/**
 * A change to a line the user already has: to one occurrence ("only this
 * month") or to it and every one after it ("from this month on"). `amount`
 * is signed like the line, null when it stays; a new repetition only
 * applies from here on; `day` moves the occurrence (or the schedule) to
 * another day of its month.
 */
final readonly class ForecastItemEdit
{
    public function __construct(
        public bool $fromHere,
        public string $occurrenceDate,
        public ?int $amount = null,
        public ?ForecastFrequency $frequency = null,
        public ?int $day = null,
    ) {}

    /**
     * The edit the line sheet describes, from its validated fields: a
     * positive `amount` that keeps the sign the line has on the occurrence.
     *
     * @param  array<string, mixed>  $input  The fields of UpdateForecastItemRequest.
     */
    public static function fromInput(ForecastItem $item, array $input): self
    {
        $occurrenceDate = (string) $input['occurrence_date'];
        $amount = isset($input['amount']) ? (int) $input['amount'] : null;
        $isIncome = (ForecastItemWriter::amountOn($item, $occurrenceDate) ?? 0) > 0;

        return new self(
            fromHere: $input['scope'] === 'from_here',
            occurrenceDate: $occurrenceDate,
            amount: $amount === null || $isIncome ? $amount : -$amount,
            frequency: isset($input['frequency']) ? ForecastFrequency::from((string) $input['frequency']) : null,
            day: isset($input['day']) ? (int) $input['day'] : null,
        );
    }

    /**
     * The day picked for this occurrence alone, as the date it moves to.
     */
    public function movedTo(): ?string
    {
        return $this->day === null ? null : ForecastCalendar::onDay($this->occurrenceDate, $this->day);
    }
}
