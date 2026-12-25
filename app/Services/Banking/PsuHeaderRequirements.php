<?php

namespace App\Services\Banking;

use App\Contracts\BankingProviderInterface;
use App\Models\BankingConnection;
use Illuminate\Support\Facades\Cache;
use Throwable;

/**
 * Which PSU headers a connection's bank requires before it treats a fetch as
 * made while the user is online, from the `required_psu_headers` that
 * EnableBanking lists for each bank in `GET /aspsps`.
 */
class PsuHeaderRequirements
{
    private const int CACHE_HOURS = 24;

    public function __construct(private BankingProviderInterface $provider) {}

    /**
     * The bank's required headers, or null when they cannot be known: the bank
     * is not in the catalogue, or the catalogue could not be fetched. Null
     * means "do not attempt an online fetch", never "send nothing".
     *
     * @return list<string>|null
     */
    public function for(BankingConnection $connection): ?array
    {
        if (! $connection->aspsp_name || ! $connection->aspsp_country) {
            return null;
        }

        try {
            $byBank = Cache::remember(
                "enablebanking:required-psu-headers:{$connection->aspsp_country}",
                now()->addHours(self::CACHE_HOURS),
                fn (): array => $this->requiredHeadersByBank($connection->aspsp_country),
            );
        } catch (Throwable $e) {
            report($e);

            return null;
        }

        return $byBank[$connection->aspsp_name] ?? null;
    }

    /**
     * A bank can be listed once per authorisation method, so its entries are
     * merged rather than letting the last one win.
     *
     * @return array<string, list<string>>
     */
    private function requiredHeadersByBank(string $country): array
    {
        return collect($this->provider->getInstitutions($country))
            ->groupBy('name')
            ->map(fn ($entries): array => $entries->pluck('required_psu_headers')->flatten()->filter()->unique()->values()->all())
            ->all();
    }
}
