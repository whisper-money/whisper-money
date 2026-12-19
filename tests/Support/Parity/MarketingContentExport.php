<?php

namespace Tests\Support\Parity;

use App\Support\Marketing\MarketingContent;

/**
 * `MarketingContent` as the data the Rust port reads: the copy of the public
 * marketing pages lives in PHP, so Rust carries an export of it, committed at
 * `PATH` and written by `rust/resources/marketing/export.php`. A parity test
 * fails when the two stop agreeing.
 */
final class MarketingContentExport
{
    public const PATH = 'rust/resources/marketing/content.json';

    /**
     * @return array<string, mixed>
     */
    public static function export(): array
    {
        $perLocale = fn (callable $read): array => array_combine(
            MarketingContent::LOCALES,
            array_map($read, MarketingContent::LOCALES),
        );

        return [
            'locales' => MarketingContent::LOCALES,
            'base_paths' => MarketingContent::BASE_PATHS,
            'integration_paths' => MarketingContent::INTEGRATION_PATHS,
            'countries' => MarketingContent::COUNTRIES,
            'worldwide' => MarketingContent::WORLDWIDE,
            'worldwide_names' => MarketingContent::WORLDWIDE_NAMES,
            'api_providers' => MarketingContent::API_PROVIDERS,
            'labels' => $perLocale(MarketingContent::labels(...)),
            'comparison_pages' => MarketingContent::comparisonPages(),
            'landing' => $perLocale(MarketingContent::landing(...)),
            'integrations' => $perLocale(MarketingContent::integrations(...)),
        ];
    }

    public static function json(): string
    {
        return json_encode(self::export(), JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n";
    }
}
