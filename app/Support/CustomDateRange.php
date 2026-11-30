<?php

namespace App\Support;

use Carbon\CarbonImmutable;
use Illuminate\Http\Request;

/**
 * A free date range a page is looking at, read from its `?from=` and `?to=`
 * query (`2026-09-01`, `2026-11-30`). Like {@see PeriodSelection}, a range
 * that is missing, malformed, backwards or longer than MAX_YEARS is dropped,
 * not rejected: the page then opens on the period in progress instead.
 */
readonly class CustomDateRange
{
    /**
     * The longest range there is. The trend under it keeps only its last 24
     * months anyway; this keeps a typo like 0026 from scanning two millennia.
     */
    private const MAX_YEARS = 10;

    public function __construct(
        public string $from,
        public string $to,
    ) {}

    public static function fromRequest(Request $request): ?self
    {
        $from = self::validDate($request->query('from'));
        $to = self::validDate($request->query('to'));

        if ($from === null || $to === null || $from->gt($to) || $from->addYears(self::MAX_YEARS)->lt($to)) {
            return null;
        }

        return new self($from->toDateString(), $to->toDateString());
    }

    private static function validDate(mixed $value): ?CarbonImmutable
    {
        if (! is_string($value) || preg_match('/^\d{4}-\d{2}-\d{2}$/', $value) !== 1) {
            return null;
        }

        $date = CarbonImmutable::createFromFormat('!Y-m-d', $value);

        // createFromFormat rolls 2026-02-31 over into March: only a date that
        // reads back the same is real.
        return $date instanceof CarbonImmutable && $date->toDateString() === $value ? $date : null;
    }
}
