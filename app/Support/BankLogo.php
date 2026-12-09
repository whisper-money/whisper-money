<?php

namespace App\Support;

use Illuminate\Support\Facades\Storage;

/**
 * Decides whether a bank logo URL is one we keep.
 *
 * A logo is accepted when it is a file we serve under `/images/banks/logos/`,
 * a logo uploaded to this app's public disk under `banks/logos/`, or an https
 * URL on a host listed in `banking.logo_hosts` whose path starts with that
 * host's prefix. Logos taken from a connection and the `banks:check-logos`
 * command go through here so they agree on one list.
 */
class BankLogo
{
    private const LOCAL_PATH_PREFIX = '/images/banks/logos/';

    private const UPLOADED_PATH_PREFIX = 'banks/logos/';

    public static function isAccepted(?string $logo): bool
    {
        if ($logo === null || $logo === '') {
            return false;
        }

        if (str_starts_with($logo, '/')) {
            return self::isLocalPath($logo);
        }

        if (self::isUploadedLogo($logo)) {
            return true;
        }

        return self::isAllowedRemoteUrl($logo);
    }

    /**
     * The logo when it is accepted, otherwise null.
     */
    public static function acceptedOrNull(?string $logo): ?string
    {
        return self::isAccepted($logo) ? $logo : null;
    }

    private static function isLocalPath(string $logo): bool
    {
        return str_starts_with($logo, self::LOCAL_PATH_PREFIX)
            && ! str_contains($logo, '..')
            && ! str_contains($logo, '\\');
    }

    /**
     * A logo stored by `Settings\BankController` or `banks:set-logo`, whose URL
     * follows `APP_URL` on every install.
     */
    private static function isUploadedLogo(string $logo): bool
    {
        return str_starts_with($logo, Storage::disk('public')->url(self::UPLOADED_PATH_PREFIX))
            && ! str_contains(rawurldecode($logo), '..');
    }

    private static function isAllowedRemoteUrl(string $logo): bool
    {
        if (filter_var($logo, FILTER_VALIDATE_URL) === false) {
            return false;
        }

        $parts = parse_url($logo);

        if (! is_array($parts) || strtolower($parts['scheme'] ?? '') !== 'https') {
            return false;
        }

        if (isset($parts['user']) || isset($parts['pass']) || isset($parts['port'])) {
            return false;
        }

        /** @var array<string, string> $hosts */
        $hosts = config('banking.logo_hosts', []);
        $pathPrefix = $hosts[strtolower($parts['host'] ?? '')] ?? null;

        if ($pathPrefix === null) {
            return false;
        }

        $path = $parts['path'] ?? '/';

        return str_starts_with($path, $pathPrefix) && ! str_contains(rawurldecode($path), '..');
    }
}
