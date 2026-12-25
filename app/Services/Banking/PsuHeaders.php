<?php

namespace App\Services\Banking;

use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Support\Str;

/**
 * The end user's own request headers, in the `Psu-*` form EnableBanking reads
 * as "the user is online right now".
 *
 * A data request that carries them is an online fetch, which the bank does not
 * count against the four-a-day allowance it gives unattended access. One that
 * carries none is a background fetch. EnableBanking's docs are explicit that a
 * fetch the application starts on its own schedule must send none, so these
 * are only ever captured from a request the user made.
 *
 * Captured on the web request and carried to the queued sync, so they also
 * remember when they were taken: a sync that runs long after the user left is
 * no longer a fetch made while they were present.
 */
final readonly class PsuHeaders
{
    /**
     * How long after the user's request a sync may still claim they are present.
     */
    private const int FRESH_FOR_MINUTES = 10;

    /**
     * Request header to the `Psu-*` header EnableBanking expects for it. The
     * spelling of `Psu-Accept-language` is the provider's own.
     *
     * @var array<string, string>
     */
    private const array FORWARDED = [
        'User-Agent' => 'Psu-User-Agent',
        'Referer' => 'Psu-Referer',
        'Accept' => 'Psu-Accept',
        'Accept-Charset' => 'Psu-Accept-Charset',
        'Accept-Encoding' => 'Psu-Accept-Encoding',
        'Accept-Language' => 'Psu-Accept-language',
    ];

    /**
     * Long enough for any real browser's value, short enough that a crafted one
     * cannot bloat the queued job.
     */
    private const int MAX_VALUE_LENGTH = 512;

    /**
     * @param  array<string, string>  $headers
     */
    public function __construct(
        public array $headers,
        private CarbonImmutable $capturedAt,
    ) {}

    public static function fromRequest(Request $request): self
    {
        $headers = ['Psu-Ip-Address' => (string) $request->ip()];

        foreach (self::FORWARDED as $requestHeader => $psuHeader) {
            $headers[$psuHeader] = (string) $request->header($requestHeader, '');
        }

        // Our own query strings carry searches and filters: not the bank's business.
        $headers['Psu-Referer'] = Str::before($headers['Psu-Referer'], '?');

        $headers = array_map(fn (string $value): string => mb_substr($value, 0, self::MAX_VALUE_LENGTH), $headers);

        return new self(array_filter($headers, fn (string $value): bool => $value !== ''), CarbonImmutable::now());
    }

    public function isFresh(): bool
    {
        return $this->capturedAt->isAfter(now()->subMinutes(self::FRESH_FOR_MINUTES));
    }

    /**
     * Whether every header a bank requires is here. EnableBanking takes either
     * all of a bank's required PSU headers or none of them, and answers a
     * partial set with 422 PSU_HEADER_NOT_PROVIDED.
     *
     * @param  list<string>  $required
     */
    public function covers(array $required): bool
    {
        $present = array_map(strtolower(...), array_keys($this->headers));

        foreach ($required as $header) {
            if (! in_array(strtolower($header), $present, true)) {
                return false;
            }
        }

        return true;
    }
}
