<?php

namespace App\Services\Parity\Score;

/**
 * The domain an inventory item belongs to, from the file it is declared in:
 * its namespace under app/ two levels deep (`Services/Banking`, `Mail/Drip`),
 * three under app/Http (`Http/Controllers/Settings`); the package of a vendor
 * file (`vendor/laravel/fortify`); otherwise the top directory (`routes`).
 */
final class InventoryDomain
{
    /**
     * @param  string  $source  `path:line`, relative to the repository root
     */
    public static function of(string $source): string
    {
        $directories = array_slice(explode('/', preg_replace('/:\d+$/', '', $source) ?? $source), 0, -1);

        return match ($directories[0] ?? '') {
            '' => '(root)',
            'app' => implode('/', array_slice($directories, 1, ($directories[1] ?? '') === 'Http' ? 3 : 2)) ?: 'app',
            'vendor' => implode('/', array_slice($directories, 0, 3)),
            default => $directories[0],
        };
    }
}
