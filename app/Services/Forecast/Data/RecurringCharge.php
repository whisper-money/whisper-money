<?php

namespace App\Services\Forecast\Data;

use App\Enums\ForecastFrequency;

/**
 * One charge that repeats, as the "Recurring transactions" card lists it.
 * `amount` is the median of its last three charges, positive, in the
 * account's minor units; `monthly` and `yearly` are what it costs a month
 * and a year at its frequency. `categoryId` is the parent category its
 * charges carry most often. `nextChargeOn` is when the next one is due:
 * the occurrence after the one `lastChargedOn` paid, which can already be
 * past when a charge is late or stopped. `key` names it across runs: its
 * account and detector identity (see ForecastCandidate::identity()), hashed.
 */
final readonly class RecurringCharge
{
    /**
     * @param  list<string>  $transactionIds  The charges it was detected from, oldest first.
     */
    public function __construct(
        public string $key,
        public string $name,
        public string $accountId,
        public string $currencyCode,
        public ?string $categoryId,
        public ForecastFrequency $frequency,
        public int $amount,
        public int $monthly,
        public int $yearly,
        public string $lastChargedOn,
        public string $nextChargeOn,
        public array $transactionIds,
    ) {}

    /**
     * @param  array{key: string, name: string, accountId: string, currencyCode: string, categoryId: ?string, frequency: string, amount: int, monthly: int, yearly: int, lastChargedOn: string, nextChargeOn: string, transactionIds: list<string>}  $charge
     */
    public static function fromArray(array $charge): self
    {
        return new self(...[...$charge, 'frequency' => ForecastFrequency::from($charge['frequency'])]);
    }

    /**
     * @return array{key: string, name: string, accountId: string, currencyCode: string, categoryId: ?string, frequency: string, amount: int, monthly: int, yearly: int, lastChargedOn: string, nextChargeOn: string, transactionIds: list<string>}
     */
    public function toArray(): array
    {
        return [
            'key' => $this->key,
            'name' => $this->name,
            'accountId' => $this->accountId,
            'currencyCode' => $this->currencyCode,
            'categoryId' => $this->categoryId,
            'frequency' => $this->frequency->value,
            'amount' => $this->amount,
            'monthly' => $this->monthly,
            'yearly' => $this->yearly,
            'lastChargedOn' => $this->lastChargedOn,
            'nextChargeOn' => $this->nextChargeOn,
            'transactionIds' => $this->transactionIds,
        ];
    }

    public static function keyOf(string $accountId, string $identity): string
    {
        return sha1($accountId.'|'.$identity);
    }
}
