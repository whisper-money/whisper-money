<?php

namespace App\Services\Parity\Inventory\Collectors;

use ReflectionClass;

/**
 * Base for classes the app builds and hands to a dispatcher (jobs, events,
 * notifications, mailables): what they carry is their constructor, and how
 * they are delivered is the queue/broadcast contracts they implement.
 */
abstract class ConstructedClassCollector extends ClassCollector
{
    private const array CONTRACT_NAMESPACES = [
        'Illuminate\\Contracts\\Queue\\',
        'Illuminate\\Contracts\\Broadcasting\\',
    ];

    protected function signature(ReflectionClass $class): array
    {
        return [
            'constructor' => $this->signatures->constructor($class),
            'contracts' => $this->signatures->contracts($class, self::CONTRACT_NAMESPACES),
        ];
    }
}
